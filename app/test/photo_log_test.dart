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

  test('a PNG converted to JPEG, a PNG kept as it is (transparent, or the '
      'JPEG was not smaller), and a PNG sent as original', () async {
    final screenshot = file('Screenshot_1.png', 3067 * 1024);
    final converted = file('Screenshot_1.jpg', 300 * 1024);
    final logo = file('logo.png', 40 * 1024);
    final platform = NoopPlatformServices(isAndroid: true)
      ..preparedPaths = {screenshot: converted};

    final sent = await preparePhotosForSending(
      platform,
      [screenshot, logo],
      convert: true,
      originals: false,
    );
    expect(sent, [converted, logo]);
    expect(lines, [
      'photo picked: png 3067 KB, sent as jpg 300 KB',
      'photo picked: png 40 KB, sent unchanged',
    ]);

    lines.clear();
    final asIs = await preparePhotosForSending(
      platform,
      [screenshot],
      convert: false,
      originals: true,
    );
    expect(asIs, [screenshot]);
    expect(lines, ['photo picked: png 3067 KB, sent as original']);
    expect(lines.join(), isNot(contains('Screenshot')));
  });
}
