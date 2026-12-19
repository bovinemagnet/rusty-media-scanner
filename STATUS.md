# Implementation checkpoint

Updated: 2026-12-18 (fourth session: Phase 0 exit work; PRs #12–#16 merged; owner decisions recorded). **Read this first when resuming.**

## Current goal

Implement the Flutter-to-Rust/GPUI port described in `docs/PRD.md` and `docs/IMPLEMENTATION_PLAN.md`. The user explicitly requires **TDD** and durable progress notes. Follow red → green → refactor for new behaviour. Update this file after meaningful checkpoints and before ending a session.

## Current position

**Phase 1 (storage) was closed by the owner on 2026-12-19** (#32–#44). Phase 2 has started: the first slice shows a real library in the window, read-only, with `--data-dir DIR`. The second gives the table MyMediaScanner's columns and sorts (record 0005). Ranked search found that MyMediaScanner's two full-text update triggers damage the index on any edit; Rust schema 2 replaces them with one and refills the index (record 0004 item 18). The owner decides whether to raise it with MyMediaScanner. Phase 0 (GPUI feasibility prototype) is in progress and **not complete**. PRs #12–#16 are merged. On 2026-12-18 the owner accepted `symphonia` (MPL-2.0), the sandbox, one platform crate allowed `unsafe`, the reference hardware and the bundle ID, deferred the AccurateRip licence, and approved filing MyMediaScanner #163–#170. The owner also deferred the signing identity and keychain choice to Phase 9 and kept #157 as an open issue. The folder grant and camera checks passed (2026-12-18). A real Japanese IME passed (2026-12-18, owner). The visible-window keyboard pass passed too. Open: the unplug check and VoiceOver, which the owner will run later (2026-12-18). Phase 0 stays open until they are reported and the owner signs it off. **Phase 1 started on the owner's instruction (2026-12-18)** while those checks are open: the `scanner-storage` crate exists with Rust schema 1 (= Flutter schema 27), its own migration ledger and refusal of Flutter/foreign/newer files ([decision record 0004](docs/decisions/0004-phase-1-storage.md)). The current development target is macOS on Apple Silicon. Neither the Flutter app nor any user database has been modified.

### Implemented so far

- Cargo workspace with `apps/desktop`, the framework-independent `crates/domain` and `crates/storage` (Phase 1: SQLite via `rusqlite` 0.43 bundled, schema 1 = Flutter schema 27, migration ledger, `application_id` guard; read-only `inspect_snapshot` and staging `import_snapshot` for Flutter backups; `Database` worker, Flutter-format `sync_log`, the `media_items` repository, backup/restore and journalled activation via `DataDir`, versioned settings, `default_data_dir`, the `rms-storage` harness, import cancellation, progress and clean full-disk failure, the column-by-column data model (`docs/DATA_MODEL.md`). Run `cargo test -p scanner-storage` for the current test count. The domain crate gained the `SecretStore` port).
- Rust toolchain pinned to 1.100.1; GPUI Kit pinned to 1.0.0 (resolves to upstream `gpui` 0.3.0); `Cargo.lock` generated.
- Domain code: source-compatible barcode normalisation and type detection, plus the catalogue read model and query code.
- Prototype shell. Behaviour is covered by GPUI interaction tests except panel resizing and the Kit table's own Home/End/Page keys:
  - sidebar category filters, retained search input, sortable and resizable table, detail panel and light/dark toggle;
  - a background query using a generation counter, so the latest query wins;
  - selection kept by item ID across sort and filter changes;
  - ⌘F/Ctrl+F focuses search, F1 or the Help button opens the help dialog, and Kit restores focus when the dialog closes;
  - Down from search moves into the results, and the Kit table handles the arrow, Home/End and Page keys;
  - a sidebar "Stress test: 100,000 rows" toggle;
  - an accessible add-item dialog (labelled fields, alert-role errors, keyboard-only completion, session-only rows).
- Scripted real-window checks through Kit's driver (`tests/real-window/check.py`) and the Phase 0 spikes in `spikes/` (decision record 0003).
- Synthetic demo generator, kept separate from real application data. There is no persistence or migration yet.
- Phase 0 decision record started: `docs/decisions/0001-phase-0-gpui-stack.md`. It holds the GPUI findings, including that `secondary-` needs `KeyBinding::load` and that shortcuts need a focused root handle.

### Validation (2026-12-17)

- `cargo test -p scanner-domain --offline`: 4/4 pass.
- `cargo test -p rusty-media-scanner --features ui-tests --offline`: 11/11 passed on 2026-12-17; 15/15 after the add-item form and 17/17 after the in-app text size (2026-12-18). Nine were written test-first and seen failing. Two are characterisation tests that passed on first run and record Kit behaviour: clipboard shortcuts, and a small window at 2× display scale.
- **Harness evidence only:** IME composition (Down passes through while composing; committed 千 finds the item), clipboard and display scale. These use Kit's test platform, not the OS IME, system clipboard or real displays. The system clipboard and text size were later checked in the real window (see below).
- **Prototype query baseline (not N03 sign-off):** `cargo test -p scanner-domain --release -- --ignored --nocapture n03` on an Apple M4 Pro. In-memory `query()`: 10,000 items p50 0.12 ms, p95 1.2 ms; 100,000 items p50 2.1 ms, p95 12.7 ms. N03 stays open until the SQLite/FTS5 path exists.
- **Schema fixture:** `tests/fixtures/flutter-schema-26/schema.sql` was created by Drift's real `onCreate` in a scratch clone of `10991ed` (live Flutter repo untouched). It has `user_version` 26, passes `integrity_check`, and has 19 tables plus FTS5 with 4 triggers and 10 explicit indexes. The SQL rebuilds an identical schema (same `sqlite_master` hash).
- **CI (2026-12-18, run 50126523353 on `main` at `ec786f6`):** all green. macOS (Apple Silicon): both clippy configurations with `-D warnings`, domain tests 4 passed and 1 ignored (n03), and GPUI tests 11/11. The Windows and Linux compile probes really compiled (`cargo check --workspace --all-targets --locked` finished, with no warnings), so the GPUI graph builds on both (P0.3). The probes use `continue-on-error`, so always read their logs; a green tick alone doesn't prove they compiled. Annotations: `actions/checkout@v4` and `actions/cache@v4` run on the deprecated Node 20, and macOS arm64 runners can queue for longer.
- **Repository recreated with SHA-1 IDs (2026-12-18).** The first GitHub repo used SHA-256 object IDs, and `actions/checkout@v4` failed there with `couldn't find remote ref <64-hex id>`. The history was converted with `git fast-export`/`fast-import`. Every branch was checked for identical files, modes, authors, dates and messages; only GitHub's signature on the initial commit was lost. The old repo is renamed `rusty-media-scanner-sha256-old`, and the old local `.git` is at `/Volumes/mac_volume_1/gitHub/rusty-media-scanner-sha256-backup.git`. Separately, the stacked PRs opened before `ci.yml` was on `main` never triggered `pull_request` runs, in either repo. PR #6, opened against `main` after the merge, did trigger one. Since the workflow reached `main`, stacked PRs trigger runs too: PR #9, based on another branch, ran CI on 2026-12-18.
- **Populated schema-26 snapshot (P0.5):** `tests/fixtures/flutter-schema-26-populated/` holds a snapshot written by Flutter's own repositories and DAOs (scratch clone of `10991ed`), with synthetic rows in all 19 tables. Its `manifest.json` declares the expected contents, and `verify.py` (stdlib `python3`, written red first; 64 failures against the empty schema) checks it. CI runs it in the "Fixtures" job. Findings: all timestamps are milliseconds; `sync_log` payloads double-encode `genres`, `extra_metadata` and `source_apis` as JSON strings; the rip library, playlist, batch, barcode-cache and TMDB writes produce no `sync_log` rows.
- **Re-baseline to Flutter `456c25d` (schema 27):** the audited facts were re-checked at the new commit and still hold. Schema 27 only adds three indexes; `tests/fixtures/flutter-schema-27/` holds its Drift-generated DDL, and `verify.py` (written red first, run in CI) checks that it is schema 26 plus exactly those indexes. Opening the populated schema-26 snapshot with the new code produced a schema identical to a fresh v27 database, with all data unchanged. Flutter's large-library benchmark (20,000 items, in-memory SQLite, M4 Pro) gives a same-machine N03 reference: 28 ms DAO status query, 115 ms with repository mapping. Details are in `docs/SOURCE_AUDIT.md` §1a, including the new 300 ms collection-search debounce.
- **Sync golden fixtures (P0.5):** `tests/fixtures/flutter-golden/sync/` pins Flutter's `SyncStrategy` and `JsonKeyCase` behaviour: 40 hand-derived cases (23 merge, conflict and resolution cases, plus 17 key-case conversions), all matched by Flutter on the first run. It also pins the `sync_log` payload format and checks the payloads against the Postgres migrations. `check.py` (stdlib, written red first, checked by mutation) runs in the CI Fixtures job. **Probable Flutter bug (MyMediaScanner#157):** `loans.due_at`, `media_items.current_value` and `current_value_as_of` are in push payloads, but no Postgres migration creates them. Push uses payload keys as columns, so pushes to a migrations-only server would probably fail. This is from static reading only, not confirmed against a real server.
- **CUE golden fixtures (P0.5):** `tests/fixtures/flutter-golden/cue/` pins `dart_cue` 0.1.1, `planCueTracks` and the GnuDB disc ID path on 20 CUE sheets (encodings, line endings, malformed and EAC noncompliant layouts), plus every MSF frame value. `check.py` runs in CI. The two Flutter CUE parsers disagree on eight kinds of input. Filed `dart_cue` #10–#13 and MyMediaScanner #157–#161. Most serious: #158, the GnuDB lookup rejects every scanned CUE album because the last track of each FILE has no duration (confirmed by running the scan use case).
- **Audio golden fixtures (P0.5):** `tests/fixtures/flutter-golden/audio/` pins `dart_accuraterip` 0.0.5, `dart_flac` 0.0.7, `dart_metaflac` 0.0.3, `dart_rip_log` 0.2.0, `audio_defect_detector` 0.4.0 and `AnalyseRipQualityUseCase`. `check.py` uses independent oracles (its own AccurateRip implementation, the `flac` encoder's source PCM, and the log author's expected JSON) and runs in CI. The probes confirmed four app bugs: CUE single-image rips analysed as whole images, UTF-16 EAC logs ignored, multi-disc albums treated as one disc, and non-CD formats mislabelled for the detector. Decision record 0002 lists what to port and which crates to evaluate.
- **Licences (P0.3):** `cargo deny check` passes. The release graph has 610 crates, all from crates.io, all with SPDX licences. MPL-2.0 is allowed only for `cbindgen`, `dwrote` and `option-ext`; Lucide icons (ISC/MIT) are bundled and need attribution, and no fonts ship. The obligations table is in decision record 0001, and CI enforces the policy in the "Licences, advisories and sources" job.
- **Accessible form and P0.1 (2026-12-18):** an add-item dialog with labelled fields, alert-role validation errors and keyboard-only completion (UI tests now 15/15). The full Flutter suite at `456c25d` with Flutter 3.50.1: 1,892 passed, 0 failed, 3 skipped (live Postgres). Preference and secure-storage keys are inventoried in source audit §3a.
- **Real-window checks (2026-12-18):** `tests/real-window/check.py` passes locally (74 steps; 78 with screenshots) and passes on GitHub's hosted Apple Silicon runner (run 50166153726, all 74 steps including the system clipboard and 160% text), as a non-blocking step. Make it blocking after a few more green runs.
- **Text size (2026-12-18):** the PRD's text scaling is Flutter's in-app `text_scale_factor` (1.0–1.6), not the macOS setting. The prototype now has Smaller/Larger text buttons over that range (session only). A test written first, then a 160% real-window screenshot, found clipped table rows, a collapsed cover and a button outside the sidebar; all three are fixed and under test. Hosted CI then found the Larger button pushed below a shorter window from 140%; the filter list now scrolls above a pinned footer, under a small-window test (17 UI tests). The real-window script checks 160%.
- **System clipboard (2026-12-18):** checked in the real window through the driver. The app is a real process, so ⌘V pasted a marker put on the macOS pasteboard with `pbcopy`, and ⌘C put text back where `pbpaste` read it. The script saves and restores the user's clipboard.
- **Audio device switch (2026-12-18):** measured silently. With BlackHole 2ch as the default output, `play` ran at −60 dB while `ffmpeg` recorded BlackHole's input. The default was then switched through CoreAudio to the Mac mini speakers for 3 s and back. The recording went to digital silence for exactly that interval and the signal returned afterwards, with no stream error and no position reset: **the stream follows the default output**. This matches the `cpal` 0.17.3 source, which opens a stream on the then-default device with CoreAudio's `DefaultOutput` unit; a stream opened on a named, non-default device uses `HalOutput` and reports `DeviceNotAvailable` when that device disappears. The reported position advances about 6% fast while BlackHole is the device (1.06–1.08 s per second) and at 1.00 on the speakers, but the audio plays at true speed (the recording's 4 s envelope period holds), so only the spike's counter is off. From the source, `cpal` gives no error signal for a default-device stream, so an unplug is expected to move playback silently; the port needs its own listener to pause on unplug. (A first run at gain 0 recorded "does not follow", which was inference without a signal check; it is superseded.) A physical unplug is still untested.
- **macOS accessibility tree (2026-12-18):** not observed. `AXIsProcessTrusted()` is true for this terminal, but both an AXUIElement dump and System Events returned no usable window tree for the app, and the Finder control failed the same way (System Events saw no Finder window; AXUIElement reported windows with the role `AXApplication`). The tool path is unreliable on this machine, so this says nothing either way about the app; VoiceOver (or Accessibility Inspector) stays with the user.
- **Native spikes (P0.4, 2026-12-18):** see decision record 0003. FLAC (claxon and symphonia) matches the golden hashes. symphonia seeks FLAC sample-exactly, and MP3 too with two frames of pre-roll. Vision OCR from Rust is byte-identical to Flutter's Swift path. The login keychain works; the data-protection keychain needs a signing identity.
- `cargo clippy --workspace --all-targets` and `cargo clippy -p rusty-media-scanner --features ui-tests --all-targets`: no warnings.
- The real window was built and launched on macOS 27.2.1 (arm64). It rendered correctly, with 10,000 rows and a query time of 11 ms in a debug build. Keyboard shortcuts, 100,000-row mode, the system clipboard and text size were later checked in the real window through Kit's driver. **Still not checked in the real window:** VoiceOver. macOS keyboard delivery passed (2026-12-18). A real Japanese IME passed (2026-12-18, owner).
- Docs review: the PRD and source-audit claims were spot-checked against Flutter commit `10991ed`. Schema 26, 19 tables, sync migrations 001–008, 17 router branches, the nine-table sync allow-list, the 60,000 ms conflict window, `VACUUM INTO` and the `mymediascanner.db.sqlite` file name all match.
- In a sandbox, Cargo's network requests can fail on DNS. Use `--offline`, and request escalation only for downloads you need.

## Next steps, in order

1. Scripted (`tests/real-window/check.py`, 74 steps on 2026-12-18, 86 with the grid since 2026-12-19): shortcuts, Down and arrow navigation, help, the 100,000-row toggle and scrolling, the add-item dialog, the system clipboard and 160% text, all with GPUI-level input in the real window. A real Japanese IME passed by hand (2026-12-18). The visible-window ⌘F/F1/Down pass passed with real macOS key events (2026-12-18). Still manual: VoiceOver table/dialog navigation. Record the results in decision record 0001.
   - Kit's `driver` feature (`GPUI_KIT_DRIVER=stdin`; see `src/driver/command.rs` and `tests/driver_native.rs`) drives a real debug build without taking focus, so it may script the keyboard checks. A real IME and VoiceOver still need manual checks.
2. Phase 1, in order (one stacked PR each, red first): ~~storage crate and schema 1~~ (done, record 0004) → ~~read-only snapshot inspector~~ (done: `inspect_snapshot`, 11 tests) → ~~staging import~~ (done: `import_snapshot`, 7 tests; value and `typeof` comparison both ways, manifest oracle) → ~~database worker and first repository~~ (done: `Database`, Flutter-format `sync_log`, `media_items`; 6 tests; port traits wait for their Phase 2 consumer) → ~~backup, restore and activation journal~~ (done: `DataDir`, journalled activation, file-based recovery, failpoints at every stage; 8 tests; disk-full still untested) → ~~settings and an in-memory secrets port~~ (done: `settings.json`, `SecretStore`, migration inventory in record 0004) → ~~a command-line harness for the exit gate~~ (done: `rms-storage` and `tests/harness.rs`; evidence recorded in the plan, **awaiting the owner's exit decision**; open items in record 0004). The populated schema-27 fixture is in (#40). Phase 2 now wires storage into the window, starting with a narrow test-first slice.
   - **Phase 1 exit scope (owner, 2026-12-18):** the import preview, a MyMediaScanner-generated schema-27 fixture, Windows file safety, and a test on a really full volume. All four must be done before Phase 1 closes (plan, after the exit gate). All four are now done (#40, #41, #42, #43), awaiting the owner's review and exit decision. The owner closed Phase 1 on 2026-12-19 and decided the leftovers (plan, after the exit scope): logging in Phase 2, the version screen in P2.4, other tables with their features, and a workspace `cargo fmt`. MyMediaScanner issues #173 (rescan clears the GnuDB disc ID) and #174 (shelf delete logs position 0) were filed with the owner's approval.
   - **Phase 2 (started 2026-12-19, record 0005):** the first slice shows a real library in the window, read-only (`cargo run -- --data-dir DIR`). The second slice (MyMediaScanner's columns and sorts, newest first), the third (ranked full-text search over a library) the fourth (year, rating and genre facets), the fifth (the sort menu) and the sixth (a grid of cards, with placeholders for covers) are done. Next, in order: P2.2 covers (they need a network and cache decision from the owner) and saved searches, then P2.3 changes from the window through `logged_change`, then P2.4 import and restore from the window with the default data folder. Logging (P2.1) comes with the first change from the window.
3. P0.5 is done. The audio fixtures are in `tests/fixtures/flutter-golden/audio/` and the inventory is [decision record 0002](docs/decisions/0002-audio-and-cue-algorithm-inventory.md). The AccurateRip port licence (the Dart source is GPL-3.0 and was written by consulting whipper) is deferred by the owner and must be decided before the port starts. The app bugs are filed as MyMediaScanner #163–#170. The probable sync bug (MyMediaScanner#157) stays an open issue until someone has a Postgres server to hand (owner, 2026-12-18). Keep any SQLite crate out until Phase 1.
4. Match Flutter's 300 ms collection-search debounce when the real collection screen is built (the prototype queries on every keystroke, latest query wins).
5. P0.4: the automatable spikes are done (decision record 0003, `spikes/`). The folder grant and camera checks passed (2026-12-18). The unplug check waits for the owner, who will run it with the IME and VoiceOver checks. The packaged keychain is deferred to Phase 9 (see the exit checklist).
6. Keep the Antora docs in `src/docs` up to date with each change. They build with `./gradlew antora` (output in `build/site`; Gradle is used only for the docs). The README's build and test instructions are now in the developer module, so the README can be trimmed to point at them.
7. ~~Move `actions/checkout` and `actions/cache` off Node 20~~ (done 2026-12-19: `checkout@v7` and `cache@v6`; each release's `action.yml` declares `node24`).

## Phase 0 exit checklist (2026-12-18)

### The owner's remaining checks (about 15 minutes)

1. **Audio unplug** (P0.4, record 0003):
   - Make headphones or a USB audio device the default output.
   - From `spikes/audio`, run `cargo run --release --bin play -- <file.flac> 30`.
   - While it plays, unplug the device.
   - Report the printed lines and where the sound went.
   - Expected from the source: playback moves to the new default with no error.
2. **VoiceOver** (exit gate, record 0001):
   - Run `cargo run`, then turn VoiceOver on with Command-F5.
   - With VO keys only, move through:
     - the sidebar filters;
     - the "Search collection" field;
     - the table (rows and cells);
     - the detail panel;
     - the help dialog;
     - the add-item dialog.
   - Submit the add-item dialog empty, and check that the validation alert is announced.
   - Report, for each place, whether it is reached and what VoiceOver says.
3. **Sign-off:**
   - Say whether Phase 0 is accepted.
   - Records 0001 and 0003 then move from proposed to accepted.

The user set the goal "finish Phase 0" (2026-12-18). Each clause of P0.1–P0.6 and the exit gate is listed with its evidence and owner. Items marked **user** need someone at the Mac or a product decision. Collect them into one request at the end, with this table as the evidence for sign-off; don't claim Phase 0 complete while any is open.

| Clause | Evidence / state | Owner |
| --- | --- | --- |
| P0.1 commit, schema, routes, tests inventory | Done at `456c25d` (source audit §1a) | — |
| P0.1 preference and secure-storage keys | Done: source audit §3a (31 preference keys, 22 secure keys, migration consequences, four defects not filed) | — |
| P0.1 run Flutter tests, record failures | Done: at `456c25d` with Flutter 3.50.1, 1,892 passed, 0 failed, 3 skipped (the live Postgres cursor tests in `postgres_change_cursor_live_test.dart`, which need `MMS_TEST_PG_PORT`) | — |
| P0.2 window, sidebar, inputs, table, detail, dialog, image thumbnail, keys | Done in the prototype (thumbnail is the demo SVG cover); 17 UI tests | — |
| P0.2 10,000 and 100,000 rows | Done: harness tests, query baseline, and the real window via Kit's driver (`tests/real-window/check.py`) | — |
| P0.2 text scaling, Unicode/IME, clipboard, focus | Text scaling done (in-app 100–160%, as Flutter; UI test and real window). System clipboard done in the real window, both directions. Real-window Unicode typing and focus checked through the driver (GPUI-level input). A real Japanese IME passed (2026-12-18, owner): Down stayed in the candidate window while composing, and after commit the search filtered and Down moved into the results. The visible-window keyboard pass passed (2026-12-18) with real macOS key events: ⌘F, typing, Down ×2 and F1 through a computer-use client; Esc from the owner's keyboard | — |
| Exit gate: one accessible form | Done: the add-item dialog has labelled fields and announces validation errors with the `Alert` role (four UI tests assert the AccessKit roles and labels the elements write, keyboard-only completion (Tab through fields and buttons, Enter to submit or to show the error), focus return after closing, and that a search or filter hiding the new item is cleared). Whether VoiceOver speaks them is part of the VoiceOver check | — |
| Exit gate: VoiceOver navigation | Open. The macOS accessibility tree is exposed: a computer-use client read labelled buttons, the "Search collection" field and the table as rows and cells (2026-12-18, record 0001). Whether VoiceOver speaks it well is the remaining check | **user** |
| P0.3 dependency decision | Record 0001 proposed with the real-window evidence; accept after the manual checks | **user** (manual checks) |
| P0.4 keychain | Spike done (record 0003): the login keychain works from safe Rust; the data-protection keychain (Flutter's) needs team-signed entitlements. Packaged access needs a signing identity. The owner deferred the certificate and keychain choice to Phase 9 packaging (2026-12-18); development uses the login keychain | — (Phase 9) |
| P0.4 persistent macOS folder grant | Done (2026-12-18): the owner picked a folder in the sandboxed spike; a new process, after a rebuild, restored the bookmark and listed the folder (record 0003) | — |
| P0.4 camera frame capture | Done (2026-12-18, run by the owner): AVFoundation captured a 1920×1080 `2vuy` frame from the Elgato virtual camera (`nokhwa` had failed on OBS's BGRA format). Only virtual cameras were available | — |
| P0.4 Vision OCR on a sample | Done: Rust output byte-identical to Flutter's Swift path on four samples | — |
| P0.4 audio backends: FLAC/MP3, CUE seeking, ReplayGain | Done: claxon and symphonia match the golden hashes; symphonia seeks sample-exactly (MP3 with two frames of pre-roll); MP3 within 1 LSB of mpg123; tags read correctly. The owner accepted symphonia under MPL-2.0 (2026-12-18) | — |
| P0.4 audio device interruption | Default-device switch done: the `cpal` stream follows the default output without an error (checked with a BlackHole recording; record 0003). A physical unplug needs a person | **user** (unplug) |
| P0.5 | Done. The AccurateRip port licence was deferred by the owner (2026-12-18) and must be decided before the port starts (record 0002) | — |
| P0.6 platform order, OS/architecture matrix, audio scope | Done (PRD §10) | — |
| P0.6 reference hardware | Confirmed by the owner (2026-12-18): Apple M4 Pro, macOS 27.2.1 (PRD §10) | — |
| P0.6 performance budgets | Defined as PRD N02–N06; Phase 0 query baseline recorded | — |
| P0.6 bundle ID | Not a Phase 0 requirement (PRD: before packaging). The owner confirmed `com.paulsnow.rustymediascanner` (2026-12-18; PRD §10) | — |
| App issues from the audio fixtures and the key inventory | Filed 2026-12-18 as MyMediaScanner #163–#170 | — |

## Product decisions (2026-12-17, recorded in PRD §10)

- Side project: an alternative desktop implementation. Flutter remains the mobile client, so sync interoperability matters.
- Platforms: macOS first, then Windows, then Linux. On macOS, the current major release on Apple Silicon only.
- Display name: **Rusty Media Scanner**. The bundle ID is still to be chosen before packaging.
- Audio: match Flutter's behaviour and results as closely as possible, and record unavoidable differences.
- Docs: design, planning and AI docs stay Markdown in `docs/`. User and developer documentation goes in Antora AsciiDoc under `src/docs`. The site has a user module (`ROOT`) and a `developer` module, built by a pinned `org.antora` Gradle plugin as in `rusty-jira`.

Still open: bundle ID, reference hardware and performance budgets.

## Useful locations

- Flutter source: `/Volumes/mac_volume_1/gitHub/MyMediaScanner`, audited commit `456c25d7109b6e942a7149f61df3af2cb9e23705` (re-baselined from `10991ed` on 2026-12-18). Flutter's own checkout may be on a feature branch; take baselines from its `main`.
- Pinned dependency sources: `~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/gpui-kit-1.0.0/`, `gpui-component-1.0.0/`, `gpui-base-1.0.0/` and `gpui-0.3.0/`. Use these as the API reference, not older web examples.
- Kit's `examples/data_table_workflows.rs` shows table delegates, retained inputs and selection. `tests/ui.rs` and `tests/integration/` show the interaction test API.
- Flutter barcode rules: `lib/core/utils/barcode_utils.dart`. Type detection is shape-based, with no checksum validation.

## Working tree / cautions

All work is committed and merged to `main`. Use a branch and a PR (GitHub stacks are fine) for new work, and don't reset or clean the working tree. Existing code is not rustfmt-formatted, so don't run `cargo fmt` across the workspace unless asked. Don't spawn sub-agents unless the user asks for delegation.

Don't claim persistence, import compatibility, full parity or a completed phase based on a demo window. Keep synthetic/demo data visibly labelled. Never open the Flutter database for writes.
