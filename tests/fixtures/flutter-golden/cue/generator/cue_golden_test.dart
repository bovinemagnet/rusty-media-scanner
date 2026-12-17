// Records what dart_cue and MyMediaScanner's CUE code return for the inputs
// in cases.json.
//
// Run from a scratch clone of MyMediaScanner, never the live repository:
//
//   cp cue_golden_test.dart <clone>/test/zz_cue_golden_test.dart
//   cd <clone> && CUE_FIXTURES=/abs/tests/fixtures/flutter-golden/cue \
//     flutter test test/zz_cue_golden_test.dart
//
// It writes golden.json next to cases.json.
//
// Author: Paul Snow
// Since: 0.0.0

import 'dart:convert';
import 'dart:io';

import 'package:dart_cue/dart_cue.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';
import 'package:mymediascanner/core/gnudb/cddb_disc_id_calculator.dart';
import 'package:mymediascanner/core/gnudb/cue_frame_offsets_parser.dart';
import 'package:mymediascanner/domain/entities/gnudb_query_result.dart';
import 'package:mymediascanner/domain/entities/rip_album.dart';
import 'package:mymediascanner/domain/entities/rip_track.dart';
import 'package:mymediascanner/domain/repositories/i_gnudb_candidate_cache.dart';
import 'package:mymediascanner/domain/repositories/i_gnudb_service.dart';
import 'package:mymediascanner/domain/repositories/i_rip_library_repository.dart';
import 'package:mymediascanner/domain/services/cue_track_planner.dart';
import 'package:mymediascanner/domain/usecases/lookup_gnudb_for_rip_usecase.dart';

class _Api extends Mock implements IGnudbService {}

class _Cache extends Mock implements IGnudbCandidateCache {}

class _Repo extends Mock implements IRipLibraryRepository {}

/// Error text without machine-specific detail (paths, runtime type names).
String errorText(Object e) => switch (e) {
  ArgumentError() => 'ArgumentError(${e.name}): ${e.message}',
  FileSystemException() => 'FileSystemException: ${e.message}',
  FormatException() => 'FormatException: ${e.message}',
  _ => e.toString(),
};

void main() {
  setUpAll(() {
    registerFallbackValue(const <int>[]);
  });

  test('record CUE golden outputs', () async {
    final root = Directory(Platform.environment['CUE_FIXTURES']!);
    final inputsDir = '${root.path}/inputs';
    final cases = jsonDecode(
      File('${root.path}/cases.json').readAsStringSync(),
    ) as Map<String, dynamic>;
    final cueDirectory = cases['cue_directory'] as String;

    final inputs = <String, dynamic>{};
    for (final name in (cases['inputs'] as Map).keys.cast<String>()) {
      final path = '$inputsDir/$name';
      final bytes = File(path).readAsBytesSync();
      // As the rip scanner reads it: parseCueFile -> parseCueBytes.
      final sheet = await parseCueFile(path);

      // Diagnostics need a string; record them only when the bytes are UTF-8.
      List<dynamic>? issues;
      try {
        final text = utf8.decode(bytes);
        issues = [
          for (final i in parseCueSheetWithDiagnostics(text).issues)
            [i.line, i.severity.name, i.message],
        ];
      } on FormatException {
        issues = null;
      }

      Object offsets;
      try {
        offsets = [
          for (final o in await CueFrameOffsetsParser.parseFile(path))
            [o.trackNumber, o.filePath, o.inFileFrameOffset],
        ];
      } catch (e) {
        offsets = {'error': errorText(e)};
      }

      bool? roundtrip;
      String? written;
      if (sheet != null) {
        written = toCueString(sheet);
        final again = parseCueSheet(written);
        roundtrip =
            again != null &&
            jsonEncode(again.toJson()) == jsonEncode(sheet.toJson());
      }

      inputs[name] = {
        'sheet': sheet?.toJson(),
        'start_end_ms': sheet == null
            ? null
            : [
                for (final f in sheet.files)
                  for (final t in f.tracks)
                    [
                      t.trackNumber,
                      t.startTime?.inMilliseconds,
                      t.endTime?.inMilliseconds,
                    ],
              ],
        'plan': sheet == null
            ? null
            : [
                for (final p in planCueTracks(sheet, cueDirectory))
                  {
                    'file': p.filePath,
                    'disc': p.discNumber,
                    'track': p.trackNumber,
                    'title': p.title,
                    'start_ms': p.startMs,
                    'end_ms': p.endMs,
                  },
              ],
        'offsets': offsets,
        'issues': issues,
        'written': written,
        'roundtrip': roundtrip,
      };
    }

    final msfParse = <String, dynamic>{
      for (final s in (cases['msf_parse'] as Map).keys.cast<String>())
        s: parseMsf(s)?.inMilliseconds,
    };
    final msfFormat = <String, dynamic>{
      for (final s in (cases['msf_format'] as Map).keys.cast<String>())
        s: formatMsf(Duration(milliseconds: int.parse(s))),
    };

    final lookup = <String, dynamic>{};
    for (final c in (cases['cddb_lookup'] as List).cast<Map>()) {
      final api = _Api();
      final cache = _Cache();
      final repo = _Repo();
      when(() => repo.updateGnudbDiscId(any(), any())).thenAnswer((_) async {});
      when(() => cache.read(any())).thenAnswer((_) async => null);
      Map<String, dynamic>? query;
      when(
        () => api.query(
          discId: any(named: 'discId'),
          frameOffsets: any(named: 'frameOffsets'),
          totalSeconds: any(named: 'totalSeconds'),
        ),
      ).thenAnswer((inv) async {
        query = {
          'disc_id': inv.namedArguments[#discId],
          'frame_offsets': inv.namedArguments[#frameOffsets],
          'total_seconds': inv.namedArguments[#totalSeconds],
        };
        return const GnudbQueryNoMatch();
      });
      final durations = (c['durations_ms'] as List).cast<int>();
      final GnudbLookupResult result;
      try {
        result =
            await LookupGnudbForRipUseCase(
              api: api,
              cache: cache,
              repository: repo,
              rootPath: inputsDir,
            ).execute(
              album: RipAlbum(
                id: 'album',
                libraryPath: inputsDir,
                trackCount: durations.length,
                discCount: 1,
                totalSizeBytes: 0,
                cueFilePath: c['cue'] as String,
                lastScannedAt: 0,
                updatedAt: 0,
              ),
              tracks: [
                for (var i = 0; i < durations.length; i++)
                  RipTrack(
                    id: 't${i + 1}',
                    ripAlbumId: 'album',
                    discNumber: 1,
                    trackNumber: i + 1,
                    filePath: 't${i + 1}',
                    durationMs: durations[i],
                    fileSizeBytes: 0,
                    updatedAt: 0,
                  ),
              ],
            );
      } catch (e) {
        // The use case lets some errors escape instead of returning
        // GnudbLookupError; record them as thrown.
        lookup[c['id'] as String] = {'throws': errorText(e)};
        continue;
      }
      lookup[c['id'] as String] = switch (result) {
        GnudbLookupError(:final message) => {'error': message},
        GnudbLookupNoMatch() => query,
        _ => {'unexpected': result.runtimeType.toString()},
      };
    }

    final calculator = <String, dynamic>{};
    for (final c in (cases['cddb_calculator'] as List).cast<Map>()) {
      try {
        calculator[c['id'] as String] = CddbDiscIdCalculator.calculate(
          frameOffsets: (c['frame_offsets'] as List).cast<int>(),
          leadoutFrame: c['leadout'] as int,
        );
      } catch (e) {
        calculator[c['id'] as String] = {'error': errorText(e)};
      }
    }

    final golden = {
      'inputs': inputs,
      'msf_parse': msfParse,
      'msf_format': msfFormat,
      'cddb_lookup': lookup,
      'cddb_calculator': calculator,
    };
    File('${root.path}/golden.json').writeAsStringSync(
      '${const JsonEncoder.withIndent(' ').convert(golden)}\n',
    );
  });
}
