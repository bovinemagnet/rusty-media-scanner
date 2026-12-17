// Records what MyMediaScanner's SyncStrategy and JsonKeyCase return for the
// inputs in cases.json, and the snake_case keys of every table's Drift row.
//
// Run from a scratch clone of MyMediaScanner, never the live repository:
//
//   cp sync_golden_test.dart <clone>/test/zz_sync_golden_test.dart
//   cd <clone> && CASES=/abs/cases.json GOLDEN=/abs/golden.json \
//     SNAPSHOT_COPY=/abs/copy-of-snapshot.sqlite \
//     flutter test test/zz_sync_golden_test.dart
//
// SNAPSHOT_COPY must be a disposable copy of the populated schema-26 snapshot:
// opening it runs the clone's migrations.
//
// Author: Paul Snow
// Since: 0.0.0

import 'dart:convert';
import 'dart:io';

import 'package:drift/drift.dart';
import 'package:drift/native.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mymediascanner/data/local/database/app_database.dart';
import 'package:mymediascanner/data/remote/sync/json_key_case.dart';
import 'package:mymediascanner/data/remote/sync/sync_strategy.dart';
import 'package:mymediascanner/domain/entities/sync_conflict.dart';

Map<String, dynamic> conflictJson(SyncConflict c) => {
      'field': c.fieldName,
      'local': c.localValue,
      'remote': c.remoteValue,
      'local_updated_at': c.localUpdatedAt,
      'remote_updated_at': c.remoteUpdatedAt,
    };

void main() {
  test('record sync golden outputs', () async {
    final env = Platform.environment;
    final cases = jsonDecode(File(env['CASES']!).readAsStringSync())
        as Map<String, dynamic>;
    Map<String, dynamic> obj(dynamic v) => (v as Map).cast<String, dynamic>();

    final merge = <String, dynamic>{};
    for (final c in cases['merge_fields'] as List) {
      merge[c['id'] as String] =
          SyncStrategy.mergeFields(obj(c['local']), obj(c['remote']));
    }

    final conflicts = <String, dynamic>{};
    for (final c in cases['detect_conflicts'] as List) {
      conflicts[c['id'] as String] = SyncStrategy.detectConflicts(
        obj(c['local']),
        obj(c['remote']),
        entityType: 'media_item',
        entityId: 'fixture',
      ).map(conflictJson).toList();
    }

    final resolutions = <String, dynamic>{};
    for (final c in cases['merge_with_resolutions'] as List) {
      final local = obj(c['local']);
      final remote = obj(c['remote']);
      resolutions[c['id'] as String] = SyncStrategy.mergeWithResolutions(
        local,
        remote,
        [
          for (final r in c['resolutions'] as List)
            SyncConflict(
              entityType: 'media_item',
              entityId: 'fixture',
              fieldName: r['field'] as String,
              localValue: r['local'],
              remoteValue: r['remote'],
              localUpdatedAt: local['updated_at'] as int? ?? 0,
              remoteUpdatedAt: remote['updated_at'] as int? ?? 0,
              resolution:
                  ConflictResolution.values.byName(r['resolution'] as String),
            ),
        ],
      );
    }

    String snake(String key) => JsonKeyCase.toSnakeCase({key: null}).keys.single;
    String camel(String key) => JsonKeyCase.toCamelCase({key: null}).keys.single;

    // Every table's Drift row keys, as the sync code normalises them.
    final db = AppDatabase.forTesting(NativeDatabase(File(env['SNAPSHOT_COPY']!)));
    final driftKeys = <String, dynamic>{};
    for (final table in db.allTables) {
      final rows = await db.select(table as TableInfo<Table, dynamic>).get();
      if (rows.isEmpty) continue;
      final json = (rows.first as DataClass).toJson();
      driftKeys[table.actualTableName] = JsonKeyCase.toSnakeCase(json).keys.toList();
    }
    await db.close();

    final golden = {
      'merge_fields': merge,
      'detect_conflicts': conflicts,
      'merge_with_resolutions': resolutions,
      'to_snake_case': {
        for (final k in (cases['to_snake_case'] as Map).keys) k: snake(k as String)
      },
      'to_camel_case': {
        for (final k in (cases['to_camel_case'] as Map).keys) k: camel(k as String)
      },
      'drift_row_keys_snake_case': driftKeys,
    };
    File(env['GOLDEN']!).writeAsStringSync(
        '${const JsonEncoder.withIndent('  ').convert(golden)}\n');
  });
}
