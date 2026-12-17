# 0001: Phase 0 GPUI component stack

Status: **in progress**. Evidence is being gathered for work package P0.3, and the decision is not final.
Date: 2026-12-17. Author: Paul Snow.

## Context

The [architecture plan](../ARCHITECTURE.md) requires one resolved GPUI dependency graph, a pinned toolchain and a recorded list of component gaps before Phase 1 begins.

## Current candidate

| Item | Value |
| --- | --- |
| Rust toolchain | 1.100.1 (`rust-toolchain.toml`) |
| Component layer | `gpui-kit` =1.0.0, features `gpui-pre`, `component`, `assets`, `x11` |
| Resolved rendering core | upstream `gpui` 0.3.0 (through `gpui-base`/`gpui-component` 1.0.0) |
| Test support | `gpui-kit/test-support` behind the desktop crate's `ui-tests` feature |
| Host verified | macOS 27.2.1, arm64 |

The `gpui-pre` feature name does not match the name of the crate it resolves to. Use `cargo tree -i gpui` to confirm the core version.

## Evidence so far

- The prototype window builds and launches on macOS. A launch before the stress toggle and Down binding were added showed the sidebar, search box, 10,000-row table with sortable headers, the empty detail panel, and the Help and Light/dark buttons. A background query over 10,000 synthetic rows reported 11 ms in a debug build, which is not a release-build N03 measurement. The real window has not yet shown a selected item's SVG cover, the help dialog, panel resizing, keyboard input or the stress mode.
- Eleven GPUI interaction tests pass. They cover Unicode search, input retained across a theme change, category filters with empty and recovery states, selection identity across sort and filter, latest-query-wins, the ⌘F/Ctrl+F and F1 shortcuts, help-dialog focus restoration, Down from search into the results with arrow navigation, the 100,000-row stress toggle, IME composition through Kit's `TestInput`, clipboard shortcuts, and a small window at 2× display scale. They run in under 0.3 s. The last three are harness evidence; they don't involve the OS IME, system clipboard or a real display.
- CI run 50126523353 (2026-12-18) passed: macOS (Apple Silicon) clippy with `-D warnings`, 4 domain tests and 11 GPUI tests. On `windows-latest` and `ubuntu-latest`, `cargo check --workspace --all-targets --locked` compiled the full graph without warnings. On Linux, the workflow installs the xkbcommon, Wayland, Vulkan, fontconfig, freetype, XCB and OpenSSL development packages first. Whether every one of them is needed has not been tested.
- Prototype query baseline from a release build on an Apple M4 Pro, timing the in-memory `query()`: 10,000 items p95 1.2 ms, 100,000 items p95 12.7 ms. That's well within N03's 150 ms, but N03 applies to the SQLite/FTS5 path in Phase 2.

## Findings that affect later work

1. **`KeyBinding::new` rejects `secondary-`.** In gpui 0.3.0, `KeyBinding::new` only parses fixed modifiers and panics on `secondary-f`. Use `KeyBinding::load(..., cx)`, which resolves `secondary-` to Cmd on macOS and Ctrl elsewhere.
2. **Shortcuts need a focused element inside their key context.** Clicking a Kit `Button` does not take focus. With nothing focused, a binding scoped to the view's key context never fires. The shell view therefore owns a `FocusHandle`, tracks it on its root element and focuses it at startup.
3. **Kit dialogs restore focus on close.** Kit returns focus to the previously focused element when a dialog closes, so the application does not need its own focus-restoration code.
4. **`actions!` expects a crate named `gpui`.** The crate root declares `extern crate gpui_kit as gpui;`, following Kit's own examples.
5. **Overriding a component's key in its own context works.** The Kit `Input` binds Down to `MoveDown` in its `Input` context. A `CatalogueApp > Input` binding registered after `gpui_kit::init` takes precedence, which allows Down from search to move into the results.
6. **The Kit table handles its own keyboard selection.** It binds the arrow, Home/End and Page keys, but only while it has focus. The application only needs to move focus into it.
7. **An overriding binding must respect IME composition.** Down from search is taken over for navigation, so the handler checks `InputState::is_composing()` and calls `cx.propagate()` while text is marked. Otherwise the key would be taken away from the input method.
8. **Element-ID test lookups read the last rendered frame.** `window.find(...)` reads the last frame, so call `render_frame` before asserting on state changed by an earlier step.
9. **GitHub Actions cannot check out SHA-256 repositories.** On a SHA-256 GitHub repository, `actions/checkout@v4` fails in every job with `couldn't find remote ref <64-hex id>`, so this repository uses SHA-1 object IDs.

## Still required before this record can be accepted

- Real-window checks of shortcuts, a real IME, the system clipboard, text size and VoiceOver (P0.2).
- A list of licence obligations for the resolved graph (P0.3).
