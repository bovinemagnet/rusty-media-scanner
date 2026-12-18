# Flutter schema-27 populated snapshot

`snapshot.sqlite` is a MyMediaScanner database at schema version 27, written by MyMediaScanner's own repositories and DAOs. It has the same synthetic data in all 19 tables as the schema-26 snapshot in `../flutter-schema-26-populated/`. The importer and the inspector use it as their schema-27 input, in place of the copy that used to be derived from the schema-26 snapshot.

All data is synthetic, as in the schema-26 snapshot.

## Files

| File | Purpose |
| --- | --- |
| `snapshot.sqlite` | The database (274,432 bytes, 4,096-byte pages, rollback journal, `user_version` 27). SHA-256 `1b09a280944d1a434f26ba2c707570b7e6946d1bb5ff9db23eae4fb53031b6c0` |
| `manifest.json` | Extends the schema-26 manifest. Only `user_version` (27) and `schema_fixture` (`../flutter-schema-27/schema.sql`) differ |
| `verify.py` | Runs the schema-26 verifier against this directory's manifest |

## Verification

```sh
python3 tests/fixtures/flutter-schema-27-populated/verify.py
```

It runs every check the schema-26 verifier does, against schema 27: rows, soft deletes, exact and JSON values, `sync_log` payloads, FTS5 matches and millisecond timestamps.
- An empty schema-27 database fails 64 checks, so the checks are not vacuous.
- The schema-26 snapshot fails exactly two: `user_version`, and the schema (the three schema-27 indexes).
- The schema-26 verifier also fails this file on exactly those two.

## Provenance

- **Source:** MyMediaScanner `main` at commit `456c25d7109b6e942a7149f61df3af2cb9e23705`, the audited schema-27 commit. Both projects have the same owner.
- **Where:** generated on 2026-12-18 in a scratch clone of that commit, never in the live repository. No user database was opened. Dependencies came from the local pub cache (`flutter pub get --offline`), with Flutter 3.50.1.
- **Generator:** the schema-26 generator, unchanged: `../flutter-schema-26-populated/generator/populate_snapshot_test.dart`. Its test is still named "write the populated schema-26 snapshot", but it writes whatever schema the clone's `AppDatabase` creates.

To regenerate (`SNAPSHOT_OUT` must be an absolute path):

```sh
git clone <MyMediaScanner> <clone> && cd <clone> && git checkout 456c25d7109b6e942a7149f61df3af2cb9e23705
flutter pub get --offline
cp <rusty-media-scanner>/tests/fixtures/flutter-schema-26-populated/generator/populate_snapshot_test.dart test/zz_populate_snapshot_test.dart
SNAPSHOT_OUT=/abs/path/snapshot.sqlite flutter test test/zz_populate_snapshot_test.dart
python3 <rusty-media-scanner>/tests/fixtures/flutter-schema-27-populated/verify.py /abs/path/snapshot.sqlite
```

A regenerated file is logically equivalent but not byte-identical, for the reasons in the schema-26 README. Update the SHA-256 in `crates/storage/tests/snapshot.rs` if you replace it.
