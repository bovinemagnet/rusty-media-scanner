# Sync golden fixtures

Golden outputs from MyMediaScanner's sync code, which the Rust sync port (Phase 7) must reproduce:
- **Merge, conflicts and resolutions:** `SyncStrategy` (`mergeFields`, `detectConflicts`, `mergeWithResolutions`).
- **Key conversion:** `JsonKeyCase`.
- **Payloads:** the `sync_log` payload format.

| File | Purpose |
| --- | --- |
| `cases.json` | Inputs, with expected outputs derived by hand from the Dart source, and notes |
| `golden.json` | What Flutter actually returned, written by `generator/sync_golden_test.dart` |
| `wire.json` | The declared `sync_log` payload format and the known gaps against the server schema |
| `postgres-migrations/` | Copies of Flutter's `lib/data/remote/sync/migrations/` 001–008 (unchanged between `10991ed` and `456c25d`) |
| `check.py` | The check, standard-library Python only |

```sh
python3 tests/fixtures/flutter-golden/sync/check.py
```

`check.py` checks four things:
- **Golden against expectations:** `golden.json` must equal the expectations in `cases.json` exactly, keeping int, float, bool and null distinct.
- **Drift keys:** every table's Drift `toJson` keys, snake_cased by `JsonKeyCase`, must be that table's SQLite column names (all 19 tables).
- **Payloads:** every `sync_log` payload in `../../flutter-schema-26-populated/snapshot.sqlite` must follow `wire.json`.
- **Server columns:** the columns the payloads carry must match the columns the migrations create, with exactly the declared gaps.

CI runs it in the "Fixtures" job. It was written red first. To check it isn't vacuous, I changed four values in a copy of the fixtures (a conflict list, an int turned into a float, a Drift key, and the declared server gap); each was reported.

## Provenance

- Generated on 2026-12-18 from MyMediaScanner `456c25d7109b6e942a7149f61df3af2cb9e23705` in a scratch clone, never the live repository.
- Every expectation in `cases.json` was written before the generator ran, and Flutter agreed with all of them on the first run.
- Regenerating gives identical output, because there are no clocks or random IDs:

```sh
cp generator/sync_golden_test.dart <clone>/test/zz_sync_golden_test.dart
cp ../../flutter-schema-26-populated/snapshot.sqlite /tmp/copy.sqlite   # opening it migrates it
cd <clone> && CASES=/abs/cases.json GOLDEN=/abs/golden.json SNAPSHOT_COPY=/tmp/copy.sqlite \
  flutter test test/zz_sync_golden_test.dart
```

- MyMediaScanner has no licence file. Its migrations are copied here by its owner, who also owns this repository.

## Behaviour a natural Rust port would get wrong

- **Last write wins per record, not per field.** `mergeFields` overlays the newer side's map on the older one. On a tie, or when `updated_at` is missing (it counts as 0), local wins. Keys present on only one side survive. A null from the newer side overwrites a value.
- **The conflict window is inclusive.** Detection is skipped only when the gap is strictly greater than 60,000 ms, so a gap of exactly 60,000 ms is still checked. The gap is absolute.
- **Some fields never conflict.** `id`, `updated_at`, `synced_at`, `created_at`, `date_added`, `date_scanned` and `deleted` are never reported, so a delete racing an edit is not flagged. Keys present on only one side are ignored. Conflicts come out in local key order, then remote-only keys.
- **Equality is Dart's `==`.**
  - Numbers compare by value: `4` equals `4.0`. `serde_json::Value` treats them as different, so compare numbers numerically.
  - Lists and maps compare by identity, so equal lists or maps always conflict. That can't happen through Postgres today, because `genres`, `extra_metadata` and `source_apis` are `TEXT` columns and arrive as strings. It is pinned so the port knows about it.
- **`keepBoth`.** Two strings are joined as `"local | remote"`. Anything else keeps the local value.
- **Key case.** `JsonKeyCase` is character-based:
  - Digits get no underscore (`accurateRipCrcV1` becomes `accurate_rip_crc_v1`).
  - Each capital letter gets its own (`tmdbID` becomes `tmdb_i_d`).
  - A key that already contains `_` is left unchanged.
  - In the other direction, empty segments are dropped (`a__b` becomes `aB`, `_x` becomes `X`).

  Every Drift column name round-trips correctly.

## Payload format (`wire.json`)

- A payload is a snake_case snapshot of every local column of the entity's table. The one exception is that `media_items` payloads leave out `synced_at`. Deletes carry the full row with `deleted` = 1, not just the ID.
- `genres`, `extra_metadata` and `source_apis` are JSON strings nested inside the JSON payload (for example `"genres":"[\"Jazz\"]"`).
- Push takes the upsert column list straight from the payload keys (`PostgresSyncClient.buildBatchUpsertSql`).

### Probable Flutter bug: payload columns the migrations never create

| Table | Payload columns not created by migrations 001–008 |
| --- | --- |
| `loans` | `due_at` |
| `media_items` | `current_value`, `current_value_as_of` |

Push sends every payload key as a column. A server built only from these migrations would therefore probably reject every loan and media-item push with "column does not exist". This comes from reading the code. The migrations were parsed statically, because no Postgres server was available, and nothing was run against a real server. A production server may have these columns added some other way. Confirm it against a real server before the Rust client copies or works around the behaviour.

## Known gaps

- The pull side (remote row shapes, `created_at` as `TIMESTAMPTZ`, `device_id`, `change_txid` and the pull horizon) needs a real Postgres and is not covered here.
- `rip_albums`, `rip_tracks`, playlists, batches, `barcode_cache` and TMDB rows produce no `sync_log` rows (see the populated snapshot), so they are outside this format.
