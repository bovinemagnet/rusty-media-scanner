# Implementation checkpoint

Updated: 2026-12-17 (second session). **Read this first when resuming.**

## Current goal

Implement the Flutter-to-Rust/GPUI port described in `docs/PRD.md` and `docs/IMPLEMENTATION_PLAN.md`. The user explicitly requires **TDD** and durable progress notes. Follow red → green → refactor for new behaviour. Update this file after meaningful checkpoints and before ending a session.

## Current position

Phase 0 (GPUI feasibility prototype) is in progress and **not complete**. The current development target is macOS on Apple Silicon. Neither the Flutter app nor any user database has been modified.

### Implemented so far

- Cargo workspace with `apps/desktop` and the framework-independent `crates/domain`.
- Rust toolchain pinned to 1.100.1; GPUI Kit pinned to 1.0.0 (resolves to upstream `gpui` 0.3.0); `Cargo.lock` generated.
- Domain code: source-compatible barcode normalisation and type detection, plus the catalogue read model and query code.
- Prototype shell. Behaviour is covered by GPUI interaction tests except panel resizing and the Kit table's own Home/End/Page keys:
  - sidebar category filters, retained search input, sortable and resizable table, detail panel and light/dark toggle;
  - a background query using a generation counter, so the latest query wins;
  - selection kept by item ID across sort and filter changes;
  - ⌘F/Ctrl+F focuses search, F1 or the Help button opens the help dialog, and Kit restores focus when the dialog closes;
  - Down from search moves into the results, and the Kit table handles the arrow, Home/End and Page keys;
  - a sidebar "Stress test: 100,000 rows" toggle.
- Synthetic demo generator, kept separate from real application data. There is no persistence or migration yet.
- Phase 0 decision record started: `docs/decisions/0001-phase-0-gpui-stack.md`. It holds the GPUI findings, including that `secondary-` needs `KeyBinding::load` and that shortcuts need a focused root handle.

### Validation (2026-12-17)

- `cargo test -p scanner-domain --offline`: 4/4 pass.
- `cargo test -p rusty-media-scanner --features ui-tests --offline`: 11/11 pass. Nine were written test-first and seen failing. Two are characterisation tests that passed on first run and record Kit behaviour: clipboard shortcuts, and a small window at 2× display scale.
- **Harness evidence only:** IME composition (Down passes through while composing; committed 千 finds the item), clipboard and display scale. These use Kit's test platform, not the OS IME, system clipboard or real displays. The PRD's text-size setting is untested and remains open.
- **Prototype query baseline (not N03 sign-off):** `cargo test -p scanner-domain --release -- --ignored --nocapture n03` on an Apple M4 Pro. In-memory `query()`: 10,000 items p50 0.12 ms, p95 1.2 ms; 100,000 items p50 2.1 ms, p95 12.7 ms. N03 stays open until the SQLite/FTS5 path exists.
- **Schema fixture:** `tests/fixtures/flutter-schema-26/schema.sql` was created by Drift's real `onCreate` in a scratch clone of `10991ed` (live Flutter repo untouched). It has `user_version` 26, passes `integrity_check`, and has 19 tables plus FTS5 with 4 triggers and 10 explicit indexes. The SQL rebuilds an identical schema (same `sqlite_master` hash).
- **CI:** `.github/workflows/ci.yml` has a required macOS (Apple Silicon) job running clippy with `-D warnings` and both test suites, plus Windows and Linux compile probes. Locally, the CI clippy commands pass with `--locked`. **The workflow has never run** because nothing has been pushed. The probe jobs use `continue-on-error`, so read their logs; a green tick doesn't mean they compiled.
- `cargo clippy --workspace --all-targets` and `cargo clippy -p rusty-media-scanner --features ui-tests --all-targets`: no warnings.
- The real window was built and launched on macOS 27.2.1 (arm64). It rendered correctly, with 10,000 rows and a query time of 11 ms in a debug build. **Not yet checked in the real window:** keyboard shortcuts, 100,000-row mode, IME, clipboard, text scale and VoiceOver. These have only been exercised in the test harness, or not at all.
- Docs review: the PRD and source-audit claims were spot-checked against Flutter commit `10991ed`. Schema 26, 19 tables, sync migrations 001–008, 17 router branches, the nine-table sync allow-list, the 60,000 ms conflict window, `VACUUM INTO` and the `mymediascanner.db.sqlite` file name all match.
- In a sandbox, Cargo's network requests can fail on DNS. Use `--offline`, and request escalation only for downloads you need.

## Next steps, in order

1. Real-window checks: ⌘F, F1, Down into results, arrow navigation, panel resizing, the stress toggle, a real IME (Japanese candidate window plus Down), the system clipboard, text size and VoiceOver table/dialog navigation. Record the results in decision record 0001.
   - Kit's `driver` feature (`GPUI_KIT_DRIVER=stdin`; see `src/driver/command.rs` and `tests/driver_native.rs`) drives a real debug build without taking focus, so it may script the keyboard checks. A real IME and VoiceOver still need manual checks.
2. Push and read the first CI run, including the Windows and Linux probe logs (P0.3).
3. Don't add persistence to the prototype; window and view settings arrive with Phase 1 storage.
4. P0.3: inventory licences for the resolved dependency graph. Windows and Linux build evidence comes from step 2.
5. P0.5: build the **populated** synthetic schema-26 snapshot. The empty schema is done (`tests/fixtures/flutter-schema-26/`). Insert synthetic rows into all 19 tables through Flutter's own DAOs and Drift companions, in a scratch clone of `10991ed` using the same `flutter test` method as the README. Write a manifest of expected counts and relationships, including soft deletes, composite joins, Unicode and unknown metadata keys. Keep any SQLite crate out until Phase 1.
6. P0.4 native spikes: keychain, folder grant, camera, Vision OCR, audio backends.
7. Set up `src/docs` Antora user and developer documentation once the validation tooling is agreed. Move the README's build and test instructions into the developer module.

## Product decisions (2026-12-17, recorded in PRD §10)

- Side project: an alternative desktop implementation. Flutter remains the mobile client, so sync interoperability matters.
- Platforms: macOS first, then Windows, then Linux. On macOS, the current major release on Apple Silicon only.
- Display name: **Rusty Media Scanner**. The bundle ID is still to be chosen before packaging.
- Audio: match Flutter's behaviour and results as closely as possible, and record unavoidable differences.
- Docs: design, planning and AI docs stay Markdown in `docs/`. User and developer documentation goes in Antora AsciiDoc under `src/docs`. The Flutter repo's `src/docs` (modules `ROOT` and `dev`, plus `antora-playbook.yml`) is the model to follow.

Still open: bundle ID, reference hardware and performance budgets, and how to validate the Antora build. `gradle25w antora` needs a Gradle wrapper, which this repo doesn't have.

## Useful locations

- Flutter source: `/Volumes/mac_volume_1/gitHub/MyMediaScanner`, audited commit `10991ed209b0abf40804d31b7effdb494b87a44d`.
- Pinned dependency sources: `~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/gpui-kit-1.0.0/`, `gpui-component-1.0.0/`, `gpui-base-1.0.0/` and `gpui-0.3.0/`. Use these as the API reference, not older web examples.
- Kit's `examples/data_table_workflows.rs` shows table delegates, retained inputs and selection. `tests/ui.rs` and `tests/integration/` show the interaction test API.
- Flutter barcode rules: `lib/core/utils/barcode_utils.dart`. Type detection is shape-based, with no checksum validation.

## Working tree / cautions

The planning documents and implementation are still uncommitted. Preserve them: don't treat them as unrelated changes, and don't reset the working tree. Existing code is not rustfmt-formatted, so don't run `cargo fmt` across the workspace unless asked. Don't spawn sub-agents unless the user asks for delegation.

Don't claim persistence, import compatibility, full parity or a completed phase based on a demo window. Keep synthetic/demo data visibly labelled. Never open the Flutter database for writes.
