import 'dart:io';

import 'package:ferrybeam/dev/test_file.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  test('generated test files are deterministic', () async {
    final dir = await Directory.systemTemp.createTemp('fb-testfile-');
    try {
      final a = await writeTestFile('${dir.path}/a', 3 << 20);
      final b = await writeTestFile('${dir.path}/b', 3 << 20);
      final c = await writeTestFile('${dir.path}/c', 3 << 20, seed: 2);
      final odd = await writeTestFile('${dir.path}/d', 1000);
      final bytesA = await a.readAsBytes();
      expect(bytesA.length, 3 << 20);
      expect(await b.readAsBytes(), bytesA);
      expect(await c.readAsBytes(), isNot(bytesA));
      expect(await odd.readAsBytes(), bytesA.sublist(0, 1000));
      // xorshift32 from 1: first word 0x00042021, little-endian.
      expect(bytesA.sublist(0, 4), [0x21, 0x20, 0x04, 0x00]);
    } finally {
      await dir.delete(recursive: true);
    }
  });
}
