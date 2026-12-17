// Records what MyMediaScanner's audio stack returns for the inputs in
// cases.json, and how AnalyseRipQualityUseCase drives it.
//
// Run from a scratch clone of MyMediaScanner, never the live repository:
//
//   python3 synth.py /tmp/pcm
//   cp generator/audio_golden_test.dart <clone>/test/zz_audio_golden_test.dart
//   cd <clone> && AUDIO_FIXTURES=/abs/tests/fixtures/flutter-golden/audio \
//     PCM_DIR=/tmp/pcm WORK_DIR=/tmp/audio-work \
//     flutter test test/zz_audio_golden_test.dart
//
// It writes golden.json next to cases.json.
//
// Author: Paul Snow
// Since: 0.0.0

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:audio_defect_detector/audio_defect_detector.dart' as add;
import 'package:crypto/crypto.dart';
import 'package:dart_accuraterip/dart_accuraterip.dart' as ar;
import 'package:dart_rip_log/dart_rip_log.dart' as rl;
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';
import 'package:mymediascanner/core/utils/flac_decoder.dart';
import 'package:mymediascanner/core/utils/flac_reader.dart';
import 'package:mymediascanner/domain/entities/rip_track.dart';
import 'package:mymediascanner/domain/repositories/i_rip_library_repository.dart';
import 'package:mymediascanner/domain/usecases/analyse_rip_quality_usecase.dart';
import 'package:path/path.dart' as p;

String sha(List<int> bytes) => sha256.convert(bytes).toString();

Uint8List hex(String s) => Uint8List.fromList([
  for (var i = 0; i < s.length; i += 2)
    int.parse(s.substring(i, i + 2), radix: 16),
]);

/// Runs work inline so the probes' recording closures stay in this isolate.
Future<R> inline<R>(FutureOr<R> Function() computation) async =>
    await computation();

class _Repo extends Fake implements IRipLibraryRepository {
  _Repo(this.tracks);
  final List<RipTrack> tracks;
  final updates = <List<Object?>>[];
  final crcs = <Map<String, Object?>>[];

  @override
  Future<List<RipTrack>> getTracksForAlbum(String ripAlbumId) async => tracks;

  @override
  Future<void> updateTrackQuality(
    String trackId, {
    String? arStatus,
    int? arConfidence,
    String? arCrcV1,
    String? arCrcV2,
    double? peakLevel,
    double? trackQuality,
    String? copyCrc,
    int? clickCount,
    int? popCount,
    int? clippingCount,
    int? dropoutCount,
    double? defectConfidence,
    String? ripLogSource,
    int? qualityCheckedAt,
  }) async {
    updates.add([trackId, arStatus, ripLogSource]);
    if (arCrcV1 != null) {
      crcs.add({'track_id': trackId, 'v1': arCrcV1, 'v2': arCrcV2});
    }
  }
}

class _Decoder extends FlacDecoder {
  _Decoder({this.available = true, this.pcmByPath});
  final bool available;
  final Map<String, Uint8List>? pcmByPath;
  final calls = <String>[];

  @override
  Future<bool> isAvailable() async => available;

  @override
  Future<Uint8List> decode(String flacFilePath) async {
    calls.add(p.basename(flacFilePath));
    return pcmByPath?[flacFilePath] ?? await super.decode(flacFilePath);
  }
}

RipTrack track(
  String id,
  String path, {
  int disc = 1,
  required int number,
  int? startMs,
  int? endMs,
}) => RipTrack(
  id: id,
  ripAlbumId: 'album',
  discNumber: disc,
  trackNumber: number,
  filePath: path,
  fileSizeBytes: 0,
  updatedAt: 0,
  startMs: startMs,
  endMs: endMs,
);

Future<Map<String, Object?>> runProbe({
  required List<RipTrack> tracks,
  required _Decoder decoder,
  FlacMetadataReader? metadata,
  Uint8List? arResponse,
}) async {
  final repo = _Repo(tracks);
  final metadataCalls = <String>[];
  final urls = <String>[];
  final detectorCalls = <List<int>>[];
  final useCase = AnalyseRipQualityUseCase(
    repository: repo,
    flacDecoder: decoder,
    accurateRipClient: ar.AccurateRipClient(
      fetch: (url) async {
        urls.add(url.toString());
        return arResponse ?? Uint8List(0);
      },
    ),
    isolateRunner: inline,
    flacMetadataReader: (path) {
      metadataCalls.add(p.basename(path));
      return (metadata ?? FlacReader.readMetadata)(path);
    },
    defectDetector: (pcm, {required format, required config}) {
      detectorCalls.add([
        pcm.length,
        format.sampleRate,
        format.bitDepth,
        format.channels,
      ]);
      return add.analysePcm(pcm, format: format, config: config);
    },
  );
  await useCase.execute('album').drain<void>();
  return {
    'metadata_calls': metadataCalls,
    'decode_calls': decoder.calls,
    'ar_urls': urls,
    'detector_calls': detectorCalls,
    'updates': repo.updates,
    'saved_crcs': repo.crcs,
  };
}

void main() {
  test('record audio golden outputs', () async {
    final env = Platform.environment;
    final root = env['AUDIO_FIXTURES']!;
    final pcmDir = env['PCM_DIR']!;
    final work = Directory(env['WORK_DIR']!)..createSync(recursive: true);
    final cases =
        jsonDecode(File('$root/cases.json').readAsStringSync())
            as Map<String, dynamic>;
    Uint8List pcm(String name) => File('$pcmDir/$name').readAsBytesSync();
    final arCases = cases['accuraterip'] as Map<String, dynamic>;

    // AccurateRip.
    final crc = <String, dynamic>{};
    for (final c in (arCases['crc'] as List).cast<Map>()) {
      final data = pcm('ar-${c['track']}.pcm');
      crc[c['id'] as String] = {
        'v1': ar.computeArV1(
          data,
          isFirstTrack: c['first'] as bool,
          isLastTrack: c['last'] as bool,
        ),
        'v2': ar.computeArV2(
          data,
          isFirstTrack: c['first'] as bool,
          isLastTrack: c['last'] as bool,
        ),
      };
    }
    final discIds = <String, dynamic>{};
    for (final c in (arCases['disc_ids'] as List).cast<Map>()) {
      final id = ar.AccurateRipDiscId.fromTrackSampleCounts(
        (c['sample_counts'] as List).cast<int>(),
      );
      discIds[c['id'] as String] = {
        'disc_id1': id.discId1,
        'disc_id2': id.discId2,
        'cddb_disc_id': id.cddbDiscId,
        'track_count': id.trackCount,
        'url': ar.buildAccurateRipUrl(id).toString(),
      };
    }
    final dbar = <String, dynamic>{};
    final matches = <String, dynamic>{};
    for (final c in (arCases['dbar'] as List).cast<Map>()) {
      final result = ar.parseAccurateRipResponse(hex(c['hex'] as String));
      final id = c['id'] as String;
      dbar[id] = result == null
          ? null
          : [
              for (final t in result.tracks)
                {
                  'track': t.trackNumber,
                  'entries': [
                    for (final e in t.entries)
                      {
                        'confidence': e.confidence,
                        'crc': e.crc,
                        'frame450_crc': e.frame450Crc,
                      },
                  ],
                },
            ];
      if (result == null) {
        matches[id] = null;
        continue;
      }
      final against = (c['match_against'] as List).cast<List>();
      matches[id] = [
        for (var i = 0; i < against.length; i++)
          () {
            final data = pcm('ar-${against[i][0]}.pcm');
            final first = against[i][1] as bool;
            final last = against[i][2] as bool;
            final v1 = ar.computeArV1(
              data,
              isFirstTrack: first,
              isLastTrack: last,
            );
            final v2 = ar.computeArV2(
              data,
              isFirstTrack: first,
              isLastTrack: last,
            );
            final index = result.tracks[i].entries.indexWhere(
              (e) => e.matches(computedV1: v1, computedV2: v2),
            );
            return index < 0 ? null : index;
          }(),
      ];
    }

    // FLAC decoding (as the app does: 16-bit output) and metadata.
    final flac = <String, dynamic>{};
    final decoded = <String, Uint8List>{};
    for (final name in (cases['flac'] as Map).keys.cast<String>()) {
      final path = '$root/inputs/flac/$name';
      final entry = <String, dynamic>{};
      try {
        final data = await FlacDecoder().decode(path);
        decoded[name] = data;
        entry['decoded_sha256'] = sha(data);
        entry['decoded_bytes'] = data.length;
      } catch (e) {
        entry['error'] = e.toString().replaceAll(root, '<fixtures>');
      }
      final m = await FlacReader.readMetadata(path);
      entry['metadata'] = m == null
          ? null
          : {
              'artist': m.artist,
              'albumArtist': m.albumArtist,
              'album': m.album,
              'title': m.title,
              'trackNumber': m.trackNumber,
              'discNumber': m.discNumber,
              'barcode': m.barcode,
              'totalTracks': m.totalTracks,
              'durationMs': m.durationMs,
              'totalSamples': m.totalSamples,
              'rawTags': m.rawTags,
              'coverArtSha256': m.coverArt == null ? null : sha(m.coverArt!),
              'coverArtMimeType': m.coverArtMimeType,
            };
      flac[name] = entry;
    }

    // Rip logs, through the library's own file reader.
    final logs = <String, dynamic>{};
    for (final name in (cases['logs'] as Map).keys.cast<String>()) {
      try {
        final json = rl.toJson(
          await rl.parseRipLogFile('$root/inputs/logs/$name'),
        );
        // `source.parsedAt` is the wall-clock time of the parse.
        if (json['source'] case final Map source) source['parsedAt'] = null;
        logs[name] = json;
      } catch (e) {
        logs[name] = {'error': e.toString()};
      }
    }

    // Defect detection, as the use case calls it.
    final defects = <String, dynamic>{};
    final defectInputs = <String, Uint8List>{
      for (final s in (cases['defects']['synthetic'] as List).cast<Map>())
        'defect-${s['id']}.pcm': pcm('defect-${s['id']}.pcm'),
      ...decoded,
    };
    for (final MapEntry(:key, :value) in defectInputs.entries) {
      defects[key] = {
        for (final s
            in (cases['defects']['sensitivities'] as List).cast<String>())
          s: add
              .analysePcm(
                value,
                format: const add.PcmFormat(
                  sampleRate: 44100,
                  bitDepth: 16,
                  channels: 2,
                ),
                config: add.DetectorConfig(
                  sensitivity: add.Sensitivity.values.byName(s),
                ),
              )
              .toJson(),
      };
    }

    // App probes.
    final probes = <String, dynamic>{};
    Directory album(String id) =>
        Directory('${work.path}/$id')..createSync(recursive: true);

    final cue = album('cue-single-image');
    final image = File(
      '$root/inputs/flac/dart_flac-stereo_16_44100.flac',
    ).copySync('${cue.path}/album.flac').path;
    probes['cue-single-image'] = await runProbe(
      tracks: [
        track('c1', image, number: 1, startMs: 0, endMs: 4),
        track('c2', image, number: 2, startMs: 4, endMs: 8),
        track('c3', image, number: 3, startMs: 8),
      ],
      decoder: _Decoder(),
    );

    for (final (id, logName) in [
      ('eac-log-utf8', 'eac_sample.log'),
      ('eac-log-utf16', 'eac_sample_utf16le.log'),
    ]) {
      final dir = album(id);
      File('$root/inputs/logs/$logName').copySync('${dir.path}/rip.log');
      probes[id] = await runProbe(
        tracks: [
          for (var n = 1; n <= 3; n++)
            track('l$n', '${dir.path}/0$n.flac', number: n),
        ],
        decoder: _Decoder(available: false),
      );
    }

    final multi = album('multi-disc');
    final layout = [
      ('d1t1', 1, 1, 't1'),
      ('d1t2', 1, 2, 't2'),
      ('d2t1', 2, 1, 't3'),
      ('d2t2', 2, 2, 't1'),
    ];
    final multiPcm = <String, Uint8List>{
      for (final (id, _, _, synthetic) in layout)
        '${multi.path}/$id.flac': pcm('ar-$synthetic.pcm'),
    };
    final miss = BytesBuilder()
      ..addByte(4)
      ..add(Uint8List(12));
    for (var i = 0; i < 4; i++) {
      miss
        ..addByte(1)
        ..add([1, 0, 0, 0])
        ..add([0, 0, 0, 0]);
    }
    probes['multi-disc'] = await runProbe(
      tracks: [
        for (final (id, disc, number, _) in layout)
          track(id, '${multi.path}/$id.flac', disc: disc, number: number),
      ],
      decoder: _Decoder(pcmByPath: multiPcm),
      metadata: (path) async =>
          FlacMetadata(totalSamples: multiPcm[path]!.length ~/ 4),
      arResponse: miss.toBytes(),
    );

    final hires = album('non-cd-formats');
    probes['non-cd-formats'] = await runProbe(
      tracks: [
        track(
          'h1',
          File(
            '$root/inputs/flac/dart_flac-stereo_24_96000.flac',
          ).copySync('${hires.path}/01.flac').path,
          number: 1,
        ),
        track(
          'h2',
          File(
            '$root/inputs/flac/detector-sine_16_mono.flac',
          ).copySync('${hires.path}/02.flac').path,
          number: 2,
        ),
      ],
      decoder: _Decoder(),
    );

    final golden = {
      'accuraterip': {
        'crc': crc,
        'disc_ids': discIds,
        'dbar': dbar,
        'matches': matches,
      },
      'flac': flac,
      'logs': logs,
      'defects': defects,
      'app_probes': probes,
    };
    File('$root/golden.json').writeAsStringSync(
      '${const JsonEncoder.withIndent(' ').convert(golden)}\n',
    );
  });
}
