//! fzt in a browser: the Rust fzt compiled to WebAssembly, behind the same
//! `fzt` global the Go build set (loadYAML, init, handleKey, clickRow,
//! resize, setLabel, setIdentity, addCommands, setFrontend, hidePalette,
//! setStatus, clearStatus, enterPromptMode, getVisibleRows, getPromptState,
//! getUIState), with the same arguments, answers and errors.
//!
//! The module exports one entry, [`fzt_call`]: a JSON request (the function's
//! name and its arguments as JavaScript values) in, a JSON answer out.
//! `fzt-terminal.js`'s loader (`fztFromExports`, in
//! `release/assets/rust-wasm32-unknown-unknown/`) turns it into the `fzt` global.
//!
//! Lifecycle, as before: the page calls loadYAML, then optionally
//! setFrontend, addCommands and hidePalette, then init to make the session.
//! Those before init are held until init uses them.

// A native build of the cdylib (the tests) has the MSVC linker say what it made.
#![allow(linker_messages)]

use std::cell::RefCell;

use fzt::input::Key;
use fzt::session::{Session, SessionFrame, action_url, process_action};
use fzt::state::{CommandItem, Config, Item};
use serde_json::{Map, Value, json};

/// The fzt version the `:` palette's version row names: the release tag of
/// the fzt this was built from.
const ENGINE_VERSION: &str = fzt::host::ENGINE_VERSION;

#[derive(Default)]
struct App {
    items: Vec<Item>,
    session: Option<Session>,
    commands: Vec<CommandItem>,
    frontend: (String, String),
    hide_palette: bool,
    label: String,
    identity: String,
}

thread_local! {
    static APP: RefCell<App> = RefCell::new(App::default());
}

/// An error the page gets back as a JavaScript Error, as the Go build
/// returned `new Error(msg)`.
fn error(msg: &str) -> Value {
    json!({ "$error": msg })
}

/// A value as Go's syscall/js Value.String reads it: a string as itself,
/// anything else named by its type.
fn js_string(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        None => "<undefined>".into(),
        Some(Value::Null) => "<null>".into(),
        Some(Value::Bool(b)) => format!("<boolean: {b}>"),
        Some(Value::Number(n)) => format!("<number: {n}>"),
        Some(Value::Object(o)) if o.contains_key(UNDEFINED) => "<undefined>".into(),
        Some(Value::Array(_) | Value::Object(_)) => "<object>".into(),
    }
}

/// How the loader passes an argument that is `undefined`, which JSON has no
/// word for: `{"$undefined": true}`.
const UNDEFINED: &str = "$undefined";

/// A number as Go's Value.Int reads it: truncated toward zero.
fn js_int(v: Option<&Value>) -> Option<isize> {
    v.and_then(Value::as_f64).map(|f| f as isize)
}

fn frame_json(f: &SessionFrame) -> Value {
    json!({ "ansi": f.ansi, "cursorX": f.cursor_x, "cursorY": f.cursor_y })
}

/// A browser key as the engine takes it (Go: translateKey); None for a key
/// fzt doesn't bind, which the page gets null for.
fn translate_key(key: &str, ctrl: bool, shift: bool) -> Option<(Key, char)> {
    let named = match key {
        "ArrowUp" => Some(Key::Up),
        "ArrowDown" => Some(Key::Down),
        "ArrowLeft" => Some(Key::Left),
        "ArrowRight" => Some(Key::Right),
        "Enter" => Some(Key::Enter),
        "Escape" => Some(Key::Escape),
        "Backspace" => Some(Key::Backspace),
        "Delete" => Some(Key::Delete),
        "Tab" if shift => Some(Key::Backtab),
        "Tab" => Some(Key::Tab),
        "Home" => Some(Key::Home),
        "End" => Some(Key::End),
        _ => None,
    };
    if let Some(k) = named {
        return Some((k, '\0'));
    }
    // A single byte: Go took key[0], so a key name longer than one byte (a
    // character outside ASCII, "Shift") is one fzt doesn't bind.
    if key.len() == 1 {
        let r = key.as_bytes()[0] as char;
        if ctrl {
            // Ctrl+C quits from any depth (FZT2-7), Ctrl+U erases the search
            // line (FT-13); any other Ctrl+letter does nothing.
            return match r {
                'c' | 'C' => Some((Key::CtrlC, '\0')),
                'u' | 'U' => Some((Key::CtrlU, '\0')),
                _ => None,
            };
        }
        return Some((Key::Rune, r));
    }
    None
}

/// A key or click's answer: the frame, the action, and with a pick its link.
fn action_json(f: &SessionFrame, action: &str, url: Option<String>) -> Value {
    let mut obj = Map::new();
    obj.insert("ansi".into(), json!(f.ansi));
    obj.insert("cursorX".into(), json!(f.cursor_x));
    obj.insert("cursorY".into(), json!(f.cursor_y));
    obj.insert("action".into(), json!(action));
    if let Some(u) = url {
        obj.insert("url".into(), json!(u));
    }
    Value::Object(obj)
}

fn ints(v: &Option<Vec<usize>>) -> Value {
    match v {
        Some(v) => json!(v),
        None => Value::Null,
    }
}

impl App {
    fn call(&mut self, name: &str, args: &[Value]) -> Value {
        match name {
            "loadYAML" => {
                if args.is_empty() {
                    return error("loadYAML requires a YAML string argument");
                }
                match fzt::yaml::load_yaml_from_str(&js_string(args.first())) {
                    Ok(items) => {
                        self.items = items;
                        Value::Null
                    }
                    Err(e) => error(&e),
                }
            }
            "setLabel" => {
                if args.is_empty() {
                    return error("setLabel requires a label string");
                }
                let label = js_string(args.first());
                if let Some(s) = self.session.as_mut() {
                    s.set_label(&label);
                    return frame_json(&s.render());
                }
                self.label = label;
                Value::Null
            }
            "setIdentity" => {
                if args.is_empty() {
                    return error("setIdentity requires an identity string");
                }
                let identity = js_string(args.first());
                match self.session.as_mut() {
                    Some(s) => s.state_mut().identity_label = identity,
                    None => self.identity = identity,
                }
                Value::Null
            }
            "addCommands" => {
                if args.is_empty() {
                    return error("addCommands requires an array of command objects");
                }
                let list = match &args[0] {
                    Value::Array(a) => a.clone(),
                    _ => Vec::new(),
                };
                self.commands = list
                    .iter()
                    .map(|c| CommandItem {
                        name: js_string(c.get("name")),
                        description: js_string(c.get("description")),
                        action: js_string(c.get("action")),
                        children: Vec::new(),
                    })
                    .collect();
                Value::Null
            }
            "setFrontend" => {
                if args.is_empty() {
                    return error("setFrontend requires an object with name and version");
                }
                self.frontend = (
                    js_string(args[0].get("name")),
                    js_string(args[0].get("version")),
                );
                Value::Null
            }
            "hidePalette" => {
                self.hide_palette = true;
                Value::Null
            }
            "setStatus" => {
                if args.is_empty() {
                    return error("setStatus requires a message string");
                }
                let msg = js_string(args.first());
                let style = if args.len() >= 2 {
                    js_int(args.get(1)).unwrap_or(0) as i32
                } else {
                    0
                };
                let Some(s) = self.session.as_mut() else {
                    return Value::Null;
                };
                s.state_mut().set_title(&msg, style);
                frame_json(&s.render())
            }
            "clearStatus" => {
                let Some(s) = self.session.as_mut() else {
                    return Value::Null;
                };
                s.state_mut().clear_title();
                frame_json(&s.render())
            }
            "enterPromptMode" => {
                let Some(s) = self.session.as_mut() else {
                    return Value::Null;
                };
                if args.len() < 2 {
                    return error("enterPromptMode requires (mode, action[, icon, placeholder])");
                }
                let icon = match args.get(2) {
                    Some(Value::String(i)) => i.chars().next(),
                    _ => None,
                };
                let placeholder = match args.get(3) {
                    Some(Value::String(p)) => p.clone(),
                    _ => String::new(),
                };
                let (mode, action) = (js_string(args.first()), js_string(args.get(1)));
                s.state_mut()
                    .enter_prompt_mode(&mode, &action, icon, &placeholder);
                frame_json(&s.render())
            }
            "init" => {
                if args.len() < 2 {
                    return error("init requires (cols, rows)");
                }
                let cols = js_int(args.first()).unwrap_or(0);
                let rows = js_int(args.get(1)).unwrap_or(0);
                if self.items.is_empty() {
                    return error("no items loaded — call loadYAML first");
                }
                let mut items = vec![Item {
                    fields: vec!["Name".into(), "Description".into()],
                    depth: -1,
                    ..Default::default()
                }];
                items.extend(self.items.iter().cloned());
                let mut cfg = Config {
                    border: true,
                    tiered: true,
                    depth_penalty: 5,
                    header_lines: 1,
                    env_tags: vec!["wasm".into(), "browser".into()],
                    ..Default::default()
                };
                if !self.frontend.0.is_empty() {
                    cfg.frontend_name = self.frontend.0.clone();
                    cfg.frontend_version = self.frontend.1.clone();
                }
                if !self.commands.is_empty() {
                    cfg.frontend_commands = self.commands.clone();
                }
                if self.hide_palette {
                    cfg.hide_palette = true;
                }
                let mut s = Session::new(items, cfg, cols, rows, ENGINE_VERSION);
                if !self.label.is_empty() {
                    s.set_label(&std::mem::take(&mut self.label));
                }
                if !self.identity.is_empty() {
                    s.state_mut().identity_label = std::mem::take(&mut self.identity);
                }
                let f = s.render();
                self.session = Some(s);
                frame_json(&f)
            }
            "clickRow" => {
                let Some(s) = self.session.as_mut() else {
                    return error("session not initialized");
                };
                if args.is_empty() {
                    return error("clickRow requires (row)");
                }
                let row = js_int(args.first()).unwrap_or(0);
                let (f, r) = s.click_row(row);
                let url = r.action.starts_with("select:").then(|| action_url(&r));
                action_json(&f, &r.action, url)
            }
            "handleKey" => {
                let Some(s) = self.session.as_mut() else {
                    return error("session not initialized");
                };
                if args.len() < 3 {
                    return error("handleKey requires (key, ctrl, shift)");
                }
                let key = js_string(args.first());
                let ctrl = args[1].as_bool().unwrap_or(false);
                let shift = args[2].as_bool().unwrap_or(false);
                let Some((k, ch)) = translate_key(&key, ctrl, shift) else {
                    return Value::Null;
                };
                let (mut f, r) = s.handle_key(k, ch, shift);
                // The `:` palette's own commands run here and answer "", and
                // what they changed is drawn again, as the Go bridge did.
                let action = process_action(s.state_mut(), &r.action);
                if action.is_empty() {
                    f = s.render();
                }
                let url = action.starts_with("select:").then(|| action_url(&r));
                action_json(&f, &action, url)
            }
            "resize" => {
                let Some(s) = self.session.as_mut() else {
                    return error("session not initialized");
                };
                if args.len() < 2 {
                    return error("resize requires (cols, rows)");
                }
                let (cols, rows) = (
                    js_int(args.first()).unwrap_or(0),
                    js_int(args.get(1)).unwrap_or(0),
                );
                frame_json(&s.resize(cols, rows))
            }
            "getVisibleRows" => {
                let Some(s) = self.session.as_ref() else {
                    return error("session not initialized");
                };
                Value::Array(
                    s.visible_rows()
                        .iter()
                        .map(|r| {
                            json!({
                                "name": r.name,
                                "description": r.description,
                                "depth": r.depth,
                                "isFolder": r.is_folder,
                                "isSelected": r.is_selected,
                                "isTopMatch": r.is_top_match,
                                "nameMatchIndices": ints(&r.name_match_indices),
                                "descMatchIndices": ints(&r.desc_match_indices),
                            })
                        })
                        .collect(),
                )
            }
            "getPromptState" => {
                let Some(s) = self.session.as_ref() else {
                    return error("session not initialized");
                };
                let p = s.prompt_state();
                json!({
                    "mode": p.mode,
                    "icon": p.icon,
                    "scopePath": p.scope_path.unwrap_or_default(),
                    "query": p.query,
                    "cursor": p.cursor,
                    "ghost": p.ghost,
                    "hint": p.hint,
                })
            }
            "getUIState" => {
                let Some(s) = self.session.as_ref() else {
                    return error("session not initialized");
                };
                let u = s.ui_state();
                json!({
                    "title": u.title,
                    "titlePos": u.title_pos,
                    "label": u.label,
                    "border": u.border,
                    "treeOffset": u.tree_offset,
                    "totalVisible": u.total_visible,
                })
            }
            other => error(&format!("fzt has no {other}")),
        }
    }
}

/// Answers one call, as JSON text: `{"fn": name, "args": [...]}` in.
pub fn call_json(request: &str) -> String {
    let req: Value = serde_json::from_str(request).unwrap_or(Value::Null);
    let name = req
        .get("fn")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let args = match req.get("args") {
        Some(Value::Array(a)) => a.clone(),
        _ => Vec::new(),
    };
    let answer = APP.with(|app| app.borrow_mut().call(&name, &args));
    answer.to_string()
}

/// Memory for the page to write a request into.
#[unsafe(no_mangle)]
pub extern "C" fn fzt_alloc(len: usize) -> *mut u8 {
    Box::into_raw(vec![0u8; len.max(1)].into_boxed_slice()) as *mut u8
}

/// Gives back memory from [`fzt_alloc`] or an answer of [`fzt_call`].
///
/// # Safety
/// `ptr` and `cap` are what one of those returned, given back once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fzt_free(ptr: *mut u8, cap: usize) {
    unsafe { drop(Vec::from_raw_parts(ptr, 0, cap.max(1))) };
}

/// Answers the request of `len` bytes at `ptr` (which it frees). The answer
/// is UTF-8 JSON at the returned pointer, [`fzt_answer_len`] bytes long; the
/// page gives it back with [`fzt_free`].
///
/// # Safety
/// `ptr` and `len` are a buffer from [`fzt_alloc`] holding UTF-8.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fzt_call(ptr: *mut u8, len: usize) -> *mut u8 {
    let request = unsafe { Vec::from_raw_parts(ptr, len.max(1), len.max(1)) };
    let request = &request[..len];
    let text = String::from_utf8_lossy(request).into_owned();
    let answer = call_json(&text).into_bytes().into_boxed_slice();
    LAST_LEN.with(|l| l.set(answer.len()));
    Box::into_raw(answer) as *mut u8
}

thread_local! {
    static LAST_LEN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The length of the last answer [`fzt_call`] returned (its capacity too).
#[unsafe(no_mangle)]
pub extern "C" fn fzt_answer_len() -> usize {
    LAST_LEN.with(|l| l.get())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(name: &str, args: Value) -> Value {
        serde_json::from_str(&call_json(&json!({ "fn": name, "args": args }).to_string())).unwrap()
    }

    #[test]
    fn a_session_answers_as_the_go_bridge_did() {
        assert_eq!(
            call("init", json!([40, 10]))["$error"],
            "no items loaded — call loadYAML first"
        );
        assert_eq!(
            call("handleKey", json!(["a", false, false]))["$error"],
            "session not initialized"
        );
        assert_eq!(
            call(
                "loadYAML",
                json!(["- {name: docs, url: \"https://x\"}\n- {name: mail}\n"])
            ),
            Value::Null
        );
        assert_eq!(call("setLabel", json!(["nelson"])), Value::Null);
        let f = call("init", json!([40, 10]));
        assert!(f["ansi"].as_str().unwrap().contains("nelson"));
        assert_eq!(
            call("handleKey", json!(["Shift", false, true])),
            Value::Null
        );
        assert_eq!(call("handleKey", json!(["é", false, false])), Value::Null);
        assert_eq!(call("handleKey", json!(["w", true, false])), Value::Null);
        let r = call("handleKey", json!(["Enter", false, false]));
        assert_eq!(r["action"], "select:docs");
        assert_eq!(r["url"], "https://x");
        let rows = call("getVisibleRows", json!([]));
        assert_eq!(rows[0]["name"], "docs");
        assert_eq!(rows[0]["nameMatchIndices"], Value::Null);
        assert_eq!(call("getPromptState", json!([]))["scopePath"], json!([]));
        assert_eq!(call("getUIState", json!([]))["label"], "nelson");
        assert_eq!(js_string(None), "<undefined>");
        assert_eq!(js_string(Some(&json!(5))), "<number: 5>");
    }
}
