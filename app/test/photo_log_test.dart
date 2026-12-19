import 'dart:io';

import 'package:ferrybeam/platform/app_log.dart';
import 'package:ferrybeam/platform/photo_log.dart';
import 'package:ferrybeam/platform/platform_services.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  late Directory dir;
  late List<String> lines;

  setUp(() {
    dir = Directory.systemTemp.createTempSync('photo_log_test');
    lines = [];
    AppLog.sink = (level, message) => lines.add(message);
  });

  tearDown(() {
    AppLog.sink = null;
    dir.deleteSync(recursive: true);
  });

  String file(String name, int bytes) {
    final f = File('${dir.path}/$name')
      ..writeAsBytesSync(List.filled(bytes, 0));
    return f.path;
  }

  test('one line per photo: format and size as picked, how it was sent, '
      'no file names', () async {
    final heic = file('IMG_4056.HEIC', 3 * 1024);
    final png = file('Screenshot.png', 1024);
    final jpg = file('IMG_4056.jpg', 2 * 1024);
    final platform = NoopPlatformServices(isAndroid: true)
      ..preparedPaths = {heic: jpg};

    final sent = await preparePhotosForSending(
      platform,
      [heic, png],
      convert: true,
      originals: false,
    );
    expect(sent, [jpg, png]);
    expect(lines, [
      'photo picked: heic 3 KB, sent as jpg 2 KB',
      'photo picked: png 1 KB, sent unchanged',
    ]);

    lines.clear();
    final asIs = await preparePhotosForSending(
      platform,
      [heic],
      convert: false,
      originals: true,
    );
    expect(asIs, [heic]);
    expect(lines, ['photo picked: heic 3 KB, sent as original']);
    expect(lines.join(), isNot(contains('IMG_')));
  });
}
