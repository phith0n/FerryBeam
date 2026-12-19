import 'dart:io';

import 'package:ferrybeam/state/outbox.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  late Directory tmp;
  late Outbox box;

  setUp(() {
    tmp = Directory.systemTemp.createTempSync('fb-outbox-');
    box = Outbox('${tmp.path}/outbox');
  });
  tearDown(() => tmp.deleteSync(recursive: true));

  String put(String folder, String name) {
    final f = File('${box.root}/$folder/$name')..createSync(recursive: true);
    return f.path;
  }

  test(
    'Android: folders the core emptied, or a failed send left, are swept',
    () async {
      // MainActivity copies shares to cache/outbox/<nanoTime>/, pickFiles moves
      // file_selector's copies to cache/outbox/p<micros>/.
      // send_files_moving moved the file out: an empty folder is left.
      Directory('${box.root}/123456789').createSync(recursive: true);
      put('p17000000', 'failed-send.pdf');
      final later = DateTime.now().add(const Duration(hours: 2));
      expect(await box.sweep(now: later), 2);
      expect(Directory(box.root).listSync(), isEmpty);
    },
  );

  test('sweep keeps recent folders', () async {
    put('old', 'o.jpg');
    put('new', 'n.jpg');
    final later = DateTime.now().add(const Duration(hours: 2));
    // Both are younger than the guard when seen from now.
    expect(await box.sweep(), 0);
    expect(await box.sweep(now: later), 2);
    expect(Directory(box.root).listSync(), isEmpty);
  });

  test('clear removes the whole outbox; missing outbox is fine', () async {
    put('A', 'a.jpg');
    await box.clear();
    expect(Directory(box.root).existsSync(), isFalse);
    expect(await box.sweep(), 0);
    await box.clear();
  });
}
