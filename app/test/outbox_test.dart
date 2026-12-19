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

  test('folderOf names the per-file folder, and nothing outside', () {
    expect(box.folderOf('${box.root}/A/x.jpg'), '${box.root}/A');
    expect(box.folderOf('${box.root}/A/sub/x.jpg'), '${box.root}/A');
    expect(box.folderOf('${box.root}/x.jpg'), isNull);
    expect(box.folderOf('${box.root}/../A/x.jpg'), isNull);
    expect(box.folderOf('${tmp.path}/Documents/x.jpg'), isNull);
    expect(box.folderOf('${box.root}x/A/x.jpg'), isNull);
    final ios = Outbox('/var/mobile/C/Library/Caches/outbox');
    expect(
      ios.folderOf('/private/var/mobile/C/Library/Caches/outbox/A/x.jpg'),
      '/var/mobile/C/Library/Caches/outbox/A',
    );
    // After an app update iOS gives the app a new data container; paths
    // stored before it still name the old one.
    const now =
        '/var/mobile/Containers/Data/Application/'
        '7B010042-FAA3-4EBF-9E3D-214436119F08';
    const before =
        '/private/var/mobile/Containers/Data/Application/'
        '5D296BC6-00C7-4163-95D5-608E4F17305E';
    final updated = Outbox('$now/Library/Caches/outbox');
    expect(
      updated.folderOf('$before/Library/Caches/outbox/A/x.jpg'),
      '$now/Library/Caches/outbox/A',
    );
    expect(updated.folderOf('$before/Documents/x.jpg'), isNull);
  });

  test('Android: folders the core emptied, or a failed send left, are swept',
      () async {
    // MainActivity copies shares to cache/outbox/<nanoTime>/, pickFiles moves
    // file_selector's copies to cache/outbox/p<micros>/.
    const root = '/data/user/0/app.ferrybeam.dev/cache/outbox';
    final android = Outbox(root);
    expect(android.folderOf('$root/123456789/a.jpg'), '$root/123456789');
    expect(android.folderOf('$root/p17000000/b.pdf'), '$root/p17000000');
    // file_selector's own folder is not part of the outbox.
    expect(
      android.folderOf('/data/user/0/app.ferrybeam.dev/cache/3f2a/b.pdf'),
      isNull,
    );
    // send_files_moving moved the file out: an empty folder is left.
    Directory('${box.root}/123456789').createSync(recursive: true);
    put('p17000000', 'failed-send.pdf');
    final later = DateTime.now().add(const Duration(hours: 2));
    expect(await box.sweep({}, now: later), 2);
    expect(Directory(box.root).listSync(), isEmpty);
  });

  test('remove deletes only the folder of that file', () async {
    final a = put('A', 'a.jpg');
    final b = put('B', 'b.jpg');
    await box.remove(a);
    expect(File(a).existsSync(), isFalse);
    expect(Directory('${box.root}/A').existsSync(), isFalse);
    expect(File(b).existsSync(), isTrue);
    await box.remove('${tmp.path}/elsewhere.jpg'); // not in the outbox: no-op
  });

  test('sweep keeps referenced and recent folders', () async {
    put('kept', 'k.jpg');
    put('old', 'o.jpg');
    put('new', 'n.jpg');
    final later = DateTime.now().add(const Duration(hours: 2));
    // "new" is younger than the guard when seen from now.
    expect(await box.sweep({'${box.root}/kept'}), 0);
    // Two hours later: "old" and "new" are both unreferenced and old enough.
    expect(await box.sweep({'${box.root}/kept'}, now: later), 2);
    expect(Directory('${box.root}/kept').existsSync(), isTrue);
    expect(Directory('${box.root}/old').existsSync(), isFalse);
    expect(Directory('${box.root}/new').existsSync(), isFalse);
  });

  test('clear removes the whole outbox; missing outbox is fine', () async {
    put('A', 'a.jpg');
    await box.clear();
    expect(Directory(box.root).existsSync(), isFalse);
    expect(await box.sweep({}), 0);
    await box.clear();
  });
}
