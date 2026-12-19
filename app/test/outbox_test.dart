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
