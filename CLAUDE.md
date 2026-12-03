# fzt-browser

Browser renderer for fzt. Compiles the Rust fzt to WebAssembly and bundles the JavaScript/CSS shim that talks to it. Consumed by `my-homepage` and `fzt-showcase`.

## Contents

- `src/lib.rs` — the Rust fzt (the fzt repository's `rust/`, with no terminal) compiled to
  WebAssembly (`cargo build --release --target wasm32-unknown-unknown`, `fzt_browser.wasm`,
  released as `fzt.wasm`). It exports one entry, `fzt_call`: a JSON request (`{fn, args}`) in, a
  JSON answer out, which `fzt-terminal.js`'s loader (`fztFromExports`) turns into the `fzt`
  global the Go build set, the same functions taking and answering the same values, objects
  in the same key order, errors as `Error`s. The module takes its clock from the page
  (`env.fzt_now_ms`, `Date.now`). It was Go (Go's WASM and `wasm_exec.js`) until ATT-70.
The JavaScript, CSS and fonts live in `release/assets/rust-wasm32-unknown-unknown/` (the release part's own folder), which the release suite copies into every release beside the WASM:

- `fzt-terminal.js` — Core browser terminal: ANSI parser, grid renderer (styled HTML spans), font metrics, keyboard forwarding, resize observer. Factory: `createFztTerminal(container, options)`.
- `fzt-web.js` — Higher-level wrapper with Catppuccin Mocha defaults (palette, Perfect DOS VGA 437 font, Nerd Font icons). Factory: `createFztWeb(container, options)`.
- `fzt-dom-renderer.js` — Alternative DOM renderer using structured data API (`getVisibleRows`, `getPromptState`, `getUIState`) instead of ANSI parsing. Renders native DOM elements with CSS classes.
- `fzt-terminal.css` — CRT terminal styles: scanline overlay, vignette, cursor blink, custom properties (`--fzt-*`).
- `PerfectDOSVGA437.ttf`, `SymbolsNerdFontMono-Regular.ttf` — the text and icon fonts `fzt-web.js` names; `fzt-terminal.css` declares them by these relative paths, so a page serving the release assets from one folder gets them.
- No `wasm_exec.js` any more: the Rust module needs no runtime. A page that still loads one (my-homepage's and fzt-desktop's `index.html`) loads a script nothing uses.

## WASM API

The module, through `fzt-terminal.js`'s loader, exposes a global `fzt` object:

- `fzt.loadYAML(yaml)` — parse YAML items
- `fzt.setFrontend({name, version})` — register frontend identity
- `fzt.addCommands([{name, description, action}])` — register frontend commands for `:` palette
- `fzt.setLabel(text)` — set the top-left border label
- `fzt.setStatus(msg, style)` — write to the title bar status area. `style` maps to `core.State.TitleStyle` (0=default cyan, 1=green success, 2=red error, 3=neutral slate). Requires an active session; returns a frame for immediate render.
- `fzt.clearStatus()` — remove the title override, restoring the default title.
- `fzt.init(cols, rows)` — create session, returns `{ansi, cursorX, cursorY}`
- `fzt.handleKey(key, ctrl, shift)` — process keyboard event, returns frame + action. With `ctrl`, `c` becomes Ctrl+C, which fzt treats as quit from any depth (the host gets `cancel`, as for Escape at the top; FZT2-7), and `u` becomes Ctrl+U, which erases the search line (FT-13); every other Ctrl+letter is a silent no-op, the rest of the Ctrl bindings retired by my-homepage#24.
- `fzt.clickRow(row)` — process mouse click on visual row
- `fzt.resize(cols, rows)` — resize terminal
- `fzt.getVisibleRows()` / `fzt.getPromptState()` / `fzt.getUIState()` — structured data API for the DOM renderer

`EnvTags: ["wasm", "browser"]` is set on the session config so browser-inappropriate commands (e.g. the terminal-only `update`) are filtered out of the palette.

## Dependencies

- `fzt` — the Rust fzt (the fzt repository's `rust/`, a git dependency at a tag) with no
  terminal: engine, YAML loading and the renderer. Nothing from fzt-terminal or fzt-frontend.
- `serde_json` — the JSON the one export takes and answers, keys kept in order.

## CI

Forgejo is the home for checks, dependency updates and releases. The repo keeps no
workflows of its own: its CI is pipeline-templates' `rust` and `release` suites, set by
its topics in infra-bootstrap's list (PIPT-12): `ci-rust`, `ci-release`, `release-rust`
and `rust-build-wasm`.

- **Pull requests:** rustfmt, clippy and the tests on the host (the `rlib` beside the
  `cdylib` lets them call the bridge natively), and the release's check build for
  `wasm32-unknown-unknown`.
- **Merges:** each merge that changes the code or the release assets releases the next
  `v0.1.N`: `fzt.wasm` (Cargo.toml's `file`) and the six files in
  `release/assets/rust-wasm32-unknown-unknown/`.

Run `pull-request check` before a push. The release assets are `fzt.wasm`, `fzt-terminal.js`,
`fzt-terminal.css`, `fzt-web.js`, `fzt-dom-renderer.js`, `PerfectDOSVGA437.ttf`, and
`SymbolsNerdFontMono-Regular.ttf`.

Each release also publishes the npm package `@romaine-life/fzt-browser` to Forgejo's
registry at the release's version: `package.json` lists `dist`, which holds the release
assets. Repositories that use it (landing-page, my-homepage, fzt-desktop) list it in their
own `package.json`, and each release proposes it to them as a take-up PR (pipeline-templates
`suites/README.md`, npm packages on Forgejo; PIPT-32).

## History

Extracted from `romaine-life/fzt-terminal` on 2026-04-16 as part of the fzt repo split. Was `fzt-terminal/web/` + `fzt-terminal/cmd/wasm/`. The grammar goal: each fzt repo names exactly one thing.
