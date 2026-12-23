# 0001: Phase 0 GPUI component stack

Status: **accepted** by the owner on 2026-12-19, after the manual checks listed at the end.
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

- **Real window, scripted (2026-12-18).** `python3 tests/real-window/check.py` drives the debug build through Kit's driver (`--features driver`, `GPUI_KIT_DRIVER=stdin`) and checks 74 steps in the real macOS window (78 with screenshots):
  - ⌘F focuses search;
  - typing 千 filters 10,000 rows to 1,250;
  - Down moves into the results, and the next Down changes the detail panel;
  - F1 opens help and Esc closes it, keeping the search text;
  - the 100,000-row stress toggle goes there and back, and scrolling to the end of the 100,000 rows keeps rendering (checked in a screenshot);
  - the add-item dialog opens with focus in Title, and Enter on an empty form shows the alert-role error;
  - Tab moves to Barcode, and Enter adds the item, selects it and shows it;
  - ⌘V pastes text put on the macOS pasteboard, and ⌘C puts text back there (the script saves and restores the user's clipboard);
  - Larger text reaches 160% and the window stays usable.

  The driver runs the real platform window and Metal renderer, in the background. It dispatches input through GPUI itself (`Window::dispatch_event` and `dispatch_keystroke`, with GPUI's simulated IME), not through macOS events, and it reads the accessibility facts each element writes. So it does not exercise macOS keyboard delivery, the OS input method or VoiceOver. The clipboard is real: the app reads and writes the macOS pasteboard under the driver too. A short manual ⌘F/F1/Down pass in a visible, focused window remains. Screenshots at 2× rendered correctly in light mode. A visual check found the detail line showing a year of "0" for an item without one, which is now fixed under test. It also found the stress-toggle label truncated in the 200 px sidebar.
- **The real-window check also runs in CI.** It passed on GitHub's hosted Apple Silicon runner in run 50160933659 (2026-12-18, 45 steps at that commit). It stays non-blocking until a few more runs show it is not flaky.
- **Platform accessibility adapter.** `gpui_platform_macos` 0.3.0 depends on `accesskit_macos` 0.26.3 and attaches a `SubclassingAdapter` to each window (`window.rs:2616`). The tree the elements write is therefore exposed to macOS; what VoiceOver makes of it is the manual check.
- **In-app text size.** The PRD's text scaling is Flutter's in-app `text_scale_factor` (1.0–1.6). Smaller/Larger text buttons set Kit's theme `font_size`, which Kit's root applies as the window's rem size, so every rem-based size follows. A 160% real-window screenshot found three layout faults, now fixed under test: Kit's table rows are a fixed 32 px and clipped descenders, the cover image collapsed, and the buttons overflowed the 200 px sidebar. Hosted CI's smaller screen then showed the Larger button pushed out of the window from 140%; the sidebar's filter list now scrolls above a pinned footer, under a small-window test. Known limits at 160%: the fixed-width columns cut long titles mid-glyph and clip the Year column's sort icon, and the stress-toggle label is truncated; columns should size from the rem size when the real table is built.
- **macOS accessibility tree, observed (2026-12-18).** A first probe from a terminal (AXUIElement dump and System Events) returned no usable tree, and a Finder control failed the same way, so that tool path was unreliable. A computer-use client then read the tree of a visible debug build: labelled buttons ("All media", the type filters, "Smaller text", "Larger text", "Add item", "Help", "Clear search"), a text field labelled "Search collection", and the table exposed as `AXTable` > `AXRow` > `AXCell`. Whether VoiceOver speaks it well is still the manual check.
- 17 GPUI interaction tests pass, including 4 for the accessible add-item form and 2 for text size. Their role and label assertions read the same accessibility facts the elements write to the AccessKit node.

## Licence inventory (P0.3, 2026-12-18)

The release graph is what `cargo deny list` reports for `aarch64-apple-darwin`, `x86_64-pc-windows-msvc` and `x86_64-unknown-linux-gnu` without dev-dependencies. It has 610 third-party crates, all from crates.io, and every one declares an SPDX licence. `deny.toml` enforces the policy, and CI runs `cargo deny check` (licences, RustSec advisories, bans and sources). The project itself is Apache-2.0.

| Licence (a crate can offer several) | Crates | Obligation when distributing binaries |
| --- | --- | --- |
| MIT, MIT-0 | 531, 1 | MIT: ship the copyright notice and licence text. MIT-0: none |
| Apache-2.0 (incl. WITH LLVM-exception) | 427, 2 | Ship the licence text, and reproduce any `NOTICE` file. None was found in the graph |
| Zlib | 30 | Keep the notice in source distributions. Misrepresenting the origin is forbidden |
| Unicode-3.0 | 23 | Ship the copyright and permission notice |
| Unlicense, CC0-1.0, 0BSD | 17, 3, 3 | None (public-domain equivalent) |
| BSD-2-Clause, BSD-3-Clause | 4, 9 | Ship the notice. BSD-3 also bars using contributors' names for endorsement |
| ISC, BSL-1.0 | 3, 2 | Ship the notice. BSL-1.0 needs no notice for binary-only distribution |
| MPL-2.0 | 3 | `cbindgen` (build-time code generator, not shipped), `dwrote` (Windows DirectWrite bindings) and `option-ext` (via `shellexpand`, from `gpui-component` and `gpui_platform_apple`). Used unmodified. Tell recipients where to get the MPL-covered source (the crates.io release) and keep its notices. Modified MPL files would have to be published. The owner also accepted `symphonia` (MPL-2.0) on 2026-12-18, for unmodified use as the audio decoder; add it to `deny.toml`'s MPL exceptions when it joins the workspace |
| GPL-2.0-only | 1 | Only as an alternative: `self_cell` is `Apache-2.0 OR GPL-2.0-only`, used under Apache-2.0 |

Bundled assets:
- **Lucide icons:** `gpui-kit-assets` 1.0.0 (Apache-2.0 crate) embeds Lucide SVG icons under ISC, with the Feather-derived icons under MIT. Ship `LICENSE-LUCIDE` with the app.
- **Fonts:** the GPUI crates in the graph include font files (IBM Plex Sans, Lilex, test colour fonts) only inside `#[cfg(test)]` modules, so no font ships in the app binary.

The `cfg_aliases` crate has a `NOTICES.md` crediting MIT-licensed code. It is a build-script dependency, so it is not shipped.

Consequences:
- **Packaging (P9):** generate a third-party notices file from `deny.toml`'s graph (for example with `cargo about`, or from `cargo deny list` plus each crate's licence files). It must include `LICENSE-LUCIDE` and the MPL source pointers. Ship it with every package.
- **Added since the inventory:** `tracing-subscriber`, `tracing-log`, `sharded-slab`, `thread_local` and `valuable` (2026-12-19, for the log; record 0005, item 12). All are MIT (some also Apache-2.0), and `cargo deny check` passes.
- **HTTP client (2026-12-23, for covers; record 0005, item 23):** `ureq` 3.6.0 with `rustls`, its `aws-lc-rs` provider and the operating system's certificates. `cargo deny check` passes with no new licence.
  - `reqwest` 0.12 was the first candidate (ARCHITECTURE §4). It passes the licence check too, but adds 28–33 crates and an async runtime that nothing else uses yet, against 15–18 for `ureq`. Covers are fetched one function call at a time from background tasks, so a blocking client is enough. The client is behind one function (`covers::from_the_internet`), so Phase 3's providers can choose again.
  - The bundled certificate list that `ureq` uses by default (`webpki-roots`) is CDLA-Permissive-2.0, which isn't on the allow-list. The system's own certificates need no new licence and follow the user's settings.
  - `rustls` has deprecated its `ring` provider, so the build uses `aws-lc-rs`, which compiles a C library.
- **New licences:** adding a dependency with a licence not on the allow-list, or another MPL or copyleft crate, needs a decision recorded here, not just an edit to `deny.toml`.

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

10. **Kit dialogs restore focus after their closing animation.** Until the animation timer fires, nothing is focused. Tests must advance the clock (`cx.executor().advance_clock(...)`) before asserting on focus or pressing shortcuts.
11. **A `Dialog` with a custom footer still confirms on Enter.** Enter closes the dialog through its `Confirm` action, so a form must install `on_ok` and return `false` on a validation error. Otherwise Enter closes the dialog without validating.
12. **Kit's driver gives a scripted real-window check for free.** It is debug-only, does not take focus, and needs only the `gpui-kit/driver` feature, here behind the desktop crate's `driver` feature.
13. **Text scale is the theme font size.** Set `Theme::global_mut(cx).font_size`; Kit's root copies it to the window's rem size each frame. Fixed pixel sizes do not follow: `DataTable` needs `.with_size(Size::Size(..))` for its row height, and images need a sized, non-shrinking container. A theme whose config names a font size would reset the scale on a theme change; the bundled themes do not, so the prototype does not handle it.

## Manual checks before acceptance

These were the owner's manual checks (P0.2):
- ~~⌘F, F1 and Down in a visible, focused window~~: passed 2026-12-18 with real macOS key events. ⌘F focused search, typing filtered 10,000 rows to 1,250, Down moved focus into the table and the next Down selected the second row and updated the detail panel, and F1 opened Help. Esc from the owner's keyboard closed Help with the search text kept (the computer-use tool's own Esc never reached the app, in two tries);
- ~~a real IME~~: passed 2026-12-18, run by the owner. With a Japanese input method, Down moved within the candidate window while composing; after commit the word was in search, the table filtered, and Down moved into the results;
- ~~VoiceOver navigation of the table, the help dialog and the add-item dialog, including whether the validation alert is announced~~: run by the owner, who then signed Phase 0 off (2026-12-19). The owner didn't say what each check showed, so no outcome is recorded here.
