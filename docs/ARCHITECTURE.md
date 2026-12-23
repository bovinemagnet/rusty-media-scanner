# Architecture and migration implementation plan

Status: proposed; feasibility decisions are made in Phase 0. See the [PRD](PRD.md), [source audit](SOURCE_AUDIT.md), and [phase plan](IMPLEMENTATION_PLAN.md).

## 1. Architectural decisions

| Decision | Proposed implementation | Reason / validation |
| --- | --- | --- |
| Interface | Rust GPUI views, with a tested GPUI Kit component stack | Native desktop UI and reusable controls; prototype before committing versions |
| Domain | Framework-independent Rust structs/enums, commands, errors and repository traits | Test business behaviour without a window, network or database |
| Persistence | SQLite with explicit SQL migrations and a dedicated database worker | Preserve source semantics, FTS5 and reliable transactions |
| Runtime | GPUI owns UI lifecycle; one managed async runtime handles network services | Keep I/O and CPU work out of UI handlers/rendering |
| Migration | Import a consistent source snapshot into a separate application data directory | Preserve original data and avoid mixed-version writers |
| Sync | Existing direct PostgreSQL protocol, with explicit compatibility tests | Keep Flutter clients interoperable |
| Native features | Small platform adapters for credentials, folder grants, camera, OCR, notifications and audio | Isolate operating-system differences |
| Heavy work | Bounded CPU/file workers and cancellable jobs | Prevent scans, artwork and analysis from starving interaction/playback |
| UI design system | Application-owned wrappers and semantic tokens | Keep dependency churn local and retain product identity |

## 2. Proposed workspace

This layout is a plan, not existing source. Create crates when their owning phase starts rather than filling the repository with empty abstractions.

```text
apps/desktop/              # startup, dependency composition, menus, packaging entry
crates/domain/             # entities, invariants, application commands, port traits
crates/storage/            # SQLite worker, repositories, migrations, backup/import
crates/integrations/       # metadata providers, PostgreSQL and TMDB adapters
crates/media/              # filesystem scanning, tags, CUE, audio, verification
crates/platform/           # keychain, dialogs/grants, notifications, camera/OCR
crates/ui/                 # GPUI shell, feature views, shared controls/theme
tests/fixtures/            # synthetic/sanitised cross-language fixtures
tests/compatibility/       # database, wire-format and Flutter interop scenarios
packaging/                 # per-platform app manifests/resources/installers
docs/decisions/            # versioned architectural decisions and spike results
```

The domain crate must not depend on GPUI, a database driver, HTTP clients or platform SDKs. Storage, integrations, media and platform implement domain ports. The composition root passes service handles to UI controllers. Avoid feature crates calling one another's private storage or view state.

```mermaid
flowchart TD
  App[Desktop composition root] --> UI[GPUI shell and feature views]
  UI --> Commands[Application commands and query ports]
  Commands --> Domain[Domain rules and entities]
  Commands --> DB[SQLite worker and repositories]
  Commands --> Net[Metadata and sync adapters]
  Commands --> Media[Media and audio workers]
  Commands --> OS[Platform adapters]
  DB --> Events[Committed results and progress events]
  Net --> Events
  Media --> Events
  OS --> Events
  Events --> UI
```

Arrows describe runtime collaboration. Compile-time dependencies point inward to domain interfaces; the diagram does not require the domain crate to import concrete adapters.

## 3. GPUI implementation

### Component and dependency selection

Use the official GPUI model for persistent entities, rendered views, actions and background tasks. Prototype **GPUI Kit's styled component layer** for inputs, buttons, dialogs, tables, lists, menus, tabs and progress controls. Its current getting-started guide uses matched snapshot packages and exposes GPUI through Kit re-exports. Resolve the UI as one coherent graph; do not add a second unrelated GPUI version. See [Kit's dependency guidance](https://gpui-kit.com/docs/getting-started/).

Phase 0 must produce a working `Cargo.lock`, exact Rust toolchain, dependency tree and build instructions. Prefer the upstream GPUI backend; optional alternative engines are outside the default plan. If the component stack cannot meet a critical requirement, retain GPUI and implement that control behind the same application wrapper. Record the cost before proceeding.

### State and navigation

- An application shell owns navigation, selected entities, settings and service handles. Each feature owns its inputs, selection, pagination, task handles and subscriptions.
- Keep text input state alive across renders. Stable element/row IDs preserve selection and focus; repeated renders must not create new input entities or subscribe repeatedly.
- Represent screen location with typed navigation state and item IDs. Preserve branch state and master/detail selection; handle back/Escape deliberately.
- Express commands such as AddItem, StartScan, FocusSearch, SaveEdit and TogglePlayback as actions. Bind menus, buttons and shortcuts to the same command handlers.
- Use contextual focus for scanner input. USB keyboard-wedge input is accepted in a scan target; an ordinary title/review input must not have its keystrokes intercepted globally.
- Views render query snapshots and job state. A committed write publishes an invalidation/result; errors keep editable user input intact.

### Responsiveness and concurrency

Never open files, query the database, call providers, decode covers or analyse audio inside render methods. The UI submits commands and receives bounded results through the pinned GPUI version's supported async/context APIs.

Use one owned async runtime for HTTP/PostgreSQL, a serialised SQLite worker for writes, and a bounded pool for CPU-heavy audio/image work. Reads must be paged and cancellable where practical; a long read must not hold a write transaction. Keep runtime shutdown and task ownership explicit.

Each request carries a request ID/generation. A newer search, account change or folder selection invalidates old responses. Coalesce frequent progress events; do not post an event for every audio sample or filesystem entry. Persist resumable job checkpoints only at safe boundaries. Cancellation stops future work and records partial outcomes; it does not interrupt a database transaction midway.

Use virtualised table/grid rendering, stable sort keys and indexed/paged queries. Decode artwork at thumbnail sizes, bound both disk and GPU caches, and release unused image resources. Playback gets priority over analysis; throttle or pause analysis under resource pressure.

### Design and accessibility

Extract semantic colours, spacing, typography, media-category colours, focus styles and text-scale rules from the Flutter theme. Wrap library controls to apply these consistently. Use custom components for album art, metadata confirmation, coverage/quality badges and the mini-player.

Prototype real screen-reader navigation, IME composition, copy/paste, long titles, Unicode, scaled text, table selection and dialog focus before the collection UI is expanded. GPUI documents AccessKit integration, but application roles and native behaviour still require validation. See [GPUI's accessibility overview](https://gpui.rs/).

## 4. Dependency evaluation plan

The following are candidate choices, not tested compatibility claims or fixed versions. Resolve their maintained versions, features, platform dependencies and licenses in the owning phase.

| Responsibility | Starting candidate / approach | Decision test |
| --- | --- | --- |
| SQLite | `rusqlite` with bundled SQLite/FTS5, behind a worker | Import schema-26 and schema-27 fixtures, FTS triggers, WAL backup and rollback |
| Async/network | Covers use `ureq` with `rustls` (record 0001). For providers and sync: Tokio and `reqwest` with an explicit TLS backend, or `ureq` again | Cancellation, timeouts, provider fixtures, OS builds |
| PostgreSQL | `tokio-postgres` plus a validated TLS connector | Existing migrations 001–008 and Flutter interoperability |
| Serialisation/IDs/errors | Serde/JSON, UUID, explicit time conversions and typed errors | Exact wire/DB fixtures, including null and unknown fields |
| Secrets | OS keychain adapter, evaluate `keyring` | Packaged app access, denied/unavailable vault, credential deletion |
| Filesystem/images | Incremental traversal plus bounded image decoding | Symlinks, permissions, moved files, large covers and corrupt data |
| Audio playback | Compare Symphonia + CPAL/Rodio against native libmpv-backed playback | FLAC/MP3 corpus, seeking, CUE, ReplayGain, speed, device change and packaging |
| FLAC tags/PCM | Evaluate Rust metadata libraries and native libFLAC where needed | Preserve unrelated tags/pictures and exact decoded PCM checksums |
| Barcode | Native camera capture plus a tested ZXing-compatible decoder | Actual USB/webcam/device permission tests, EAN/UPC/ISBN fixtures |
| OCR | macOS Vision; evaluate Tesseract for Windows/Linux | Confidence, language data, deployment size and permission handling |
| PDF/printing | Evaluate Rust PDF generation plus OS print/open integration | Label dimensions, fonts, barcode readability and real printer/PDF output |
| Diagnostics | Structured local logging with redaction | No credentials, auth URLs/tokens or unnecessary personal metadata in logs |

Avoid a long-lived Dart helper as the default implementation. If a specialised algorithm needs a temporary bridge, document ownership, packaging, retirement criteria and the affected parity claim. A Rust UI alone does not complete the port.

## 5. Data model and transaction rules

Initially preserve the source schema's logical field meanings, UUIDs, enum strings, timestamp units, nullability, JSON objects, soft deletes and ordering. Preserve unknown metadata keys. Read physical schema and fixture values to determine exact encodings; do not assume every integer is a Unix second or every boolean has the same declaration.

The new database has its own migration history. Separate the Flutter import version from the Rust schema version. Do not claim bidirectional SQLite compatibility merely because table names initially match.

Commit each local user mutation and its required outbound change-log entry atomically. Joins use their source composite keys. Distinguish local-only cache/settings data from replicated records. Restore/delete operations update relationships and FTS in the same transaction. A failure must leave either the previous complete state or the new complete state.

Set connection pragmas deliberately, validate foreign-key assumptions against the source, parameterise values, and allow-list dynamic table identifiers. Include indexes for collection filters, sorted paging, foreign keys, pending changes and rip paths. Rebuild derived FTS state after import and test that deleted records remain absent.

## 6. Migration work package

### Supported input and discovery

First guarantee import from a **schema-26 or schema-27 backup generated by Flutter's Backup screen**. Treat that snapshot as read-only. An optional live-database import must use SQLite's consistent backup mechanism; never copy an open `.sqlite` file alone. Do not auto-open arbitrary files found in application directories.

Inventory source DB, external settings, cached images and media roots separately. Inspect schema version, expected tables/columns, integrity and available disk space. Reject a newer schema. Older schemas remain unsupported until a fixture-backed converter exists; guide the user to update/export with a compatible Flutter version if appropriate, with a warning that historical Flutter migrations may rebuild rip data.

### Import sequence

1. Create a unique migration workspace inside the Rust application data directory; keep the input immutable and record its checksum, schema version and source baseline.
2. Validate the snapshot and calculate per-table counts, deleted/live counts and relationship summaries. Do not collect secrets in the report.
3. Copy/convert into a staging database inside a transaction. Preserve IDs, values, pending work and conflicts; track each conversion warning. Avoid destructive cleanup and automatic network writes.
4. Rebuild indexes/FTS and run SQLite integrity checks plus relationship checks. Compare canonical field values as well as counts; counts alone cannot prove correctness.
5. Produce an import preview: imported entities, pending conflicts, unknown fields/versions, missing media paths and the non-database settings that need attention.
6. Activate the staged database only after successful validation and the user's import action. Close connections, keep the previous Rust database, and use a recoverable activation journal plus same-volume renames.
7. On restart, recover deterministically from every activation stage. An interrupted copy cannot be mistaken for a complete database.
8. Re-select inaccessible media folders, restore permitted preferences, and re-enter/re-authorise credentials where needed. Verify server/account identity before enabling integrations.

### Resuming integrations after migration

Give the Rust install its own device identity. Preserve pending local changes and durable conflicts; never push everything as newly created data. A copied database may lack the preference-stored pull cursor: safely bootstrap the source-compatible inclusive pull and reconcile, rather than inventing a timestamp. Do not clear dirty flags to make migration appear successful.

TMDB bridge entries and pending changes must be associated with the verified account before replay. Imported credentials/bookmarks are not assumed usable under the new application's identity. Keep both PostgreSQL and TMDB paused until this validation is complete.

### Backup and rollback

Implement consistent backup and staged restore before users depend on new data. Preserve rollback copies and never swap a file beneath an open connection. Record whether backups contain just the database or additional non-secret settings; do not imply that media files or credentials are included.

Returning to Flutter uses its untouched database. Changes made only in Rust are not automatically present there: replicated data can travel through tested sync; other data needs an explicit compatible export. There is no promised reverse database migration.

### Required migration fixtures

- Fresh and populated schemas 26 and 27; all 19 tables represented; soft deletes and composite joins.
- Null/Unicode/long strings, unknown extra metadata, all media categories, pending batch and sync state.
- Remote-first TMDB rows with no local item; playlists/rip links; missing paths.
- Corrupt/wrong-application/newer-version files and low-disk/permission failures.
- Crash injection during copy, transaction, validation and activation; repeat import of the same snapshot without unintended duplicates.
- Older versions only when explicitly declared supported, including partial legacy migration cases and the pre-17 rip-data hazard.

## 7. Integration compatibility

### Metadata

Port DTO-to-domain mapping and provider selection as separate modules. Capture deterministic fixtures for no match, one match, multiple editions, malformed responses, missing artwork, 401/403, 429/Retry-After and transient failures. Preserve user edits when enrichment arrives. Provider-specific budgets, backoff and circuit breaking belong in a shared transport layer with provider configuration.

MusicBrainz/Discogs fallback, Google Books/Open Library fallback, TMDB/TVDB routing, IGDB authentication and UPC hints are source behaviours to verify, not a new generic search algorithm. Valuation, artwork and recommendations are separate enrichment flows. Revalidate live API requirements when implementing each adapter.

### PostgreSQL

Match the existing nine-table allow-list, payload mapping, composite keys, tombstones, record merge rules, durable conflicts and server transaction cursor. Require and detect the server migrations actually needed, including 008. Do not silently modify a user's server schema from the UI.

Advance a cursor only when corresponding rows and conflicts are safely persisted. Preserve overlap/idempotency and push suppression for unresolved media-item conflicts. Test concurrent transaction commit order, retries, dropped connections and restart. Keep TLS and certificate verification enabled by default with deliberate development-only overrides matching product settings.

### TMDB

Implement account lifecycle, per-device bridge state, remote-first and local saves, list membership, ratings, favourites/watchlist, ownership mirroring, pending changes, retries and conflict policy as a separate service. Never equate a successful local save with a successful remote write. Test browser cancellation, expired/revoked sessions, failed callbacks and account changes. Preserve the source desktop auth workflow; mobile-specific deep linking is outside the initial port.

## 8. Media subsystem

Separate discovery, metadata extraction, matching, playback, tag mutation and quality analysis. Store scan provenance and timestamps so a rescan can distinguish unchanged, changed, missing and inaccessible files. Treat an unavailable drive as unavailable, not proof that its albums were deleted.

For tag edits, preview intended changes, preserve unknown tags and pictures, and use temporary output plus verification/replace where feasible. Fail before mutation for unsupported files. A batch operation reports success/failure per file and preserves recoverable originals according to the chosen edit policy.

CUE must account for frame offsets, pregaps, multi-file layouts and track boundaries; compare source planner fixtures. Audio verification must preserve AccurateRip checksum/offset semantics and distinguish rip-log evidence from computed verification. Defect scores are heuristics and must not be presented as proof of bit-perfect audio.

Choose the audio backend using measurable acceptance cases: FLAC/MP3, seek accuracy, gapless requirements, CUE segment playback, ReplayGain/headroom, speed change, output-device loss and packaging. Do not promise codec coverage from a crate name alone.

## 9. Validation and operations

Use portable golden fixtures for business rules, SQL/wire formats, candidate ranking, import parsers, CUE and audio results. Run Rust unit/integration tests for these behaviours; use GPUI interaction tests for state/focus and real OS tests for native input, GPU rendering, audio, permissions and assistive technology.

CI should build with a locked graph, run formatting/lints/domain/storage tests, and add UI/platform suites as their phases land. Network-provider tests use fixtures by default. Live service tests are opt-in with isolated accounts/data. PostgreSQL compatibility tests use a disposable server with the actual SQL migrations.

Release packaging owns application identity, entitlements, icon/font notices, native libraries, signing/notarisation, installer tests and recovery instructions. Do not reuse Flutter credentials or signing assumptions automatically. Gate each platform on its actual test evidence.
