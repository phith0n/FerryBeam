import 'package:fake_async/fake_async.dart';
import 'package:ferrybeam/backend/backend.dart';
import 'package:ferrybeam/state/app_controller.dart';
import 'package:ferrybeam/state/notice_batcher.dart';
import 'package:flutter_test/flutter_test.dart';

const _phoneId =
    'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa';
const _laptopId =
    'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb';
const _phone = DeviceInfo(
  id: _phoneId,
  name: 'Pixel 8',
  platform: DevicePlatform.android,
);
const _laptop = DeviceInfo(
  id: _laptopId,
  name: 'Work laptop',
  platform: DevicePlatform.windows,
);
const _withPhone = Scope.withDevice(_phoneId);
const _withLaptop = Scope.withDevice(_laptopId);

FileItem _file(
  String author,
  int seq,
  String name, {
  FileState state = FileState.remote,
}) => FileItem(
  id: ItemId(author, seq),
  timestamp: DateTime(2026),
  name: name,
  size: 1000,
  mime: 'image/jpeg',
  state: state,
  authorName: author == _phoneId ? 'Pixel 8' : 'Work laptop',
);

TextItem _text(String author, int seq, String text) => TextItem(
  id: ItemId(author, seq),
  timestamp: DateTime(2026),
  text: text,
  authorName: author == _phoneId ? 'Pixel 8' : 'Work laptop',
);

IncomingNotice _arrived(List<TimelineItem> items, {Scope scope = _withPhone}) =>
    IncomingNotice(
      items,
      items.last.id.author == _phoneId ? _phone : _laptop,
      scope: scope,
    );

DownloadedNotice _saved(FileItem file) =>
    DownloadedNotice(_withState(file, FileState.done));

FileItem _withState(FileItem f, FileState state) => FileItem(
  id: f.id,
  timestamp: f.timestamp,
  name: f.name,
  size: f.size,
  mime: f.mime,
  state: state,
  authorName: f.authorName,
);

void main() {
  late List<IncomingNotice> arrivals;
  late List<List<FileItem>> downloads;
  late bool foreground;
  late NoticeBatcher batcher;

  setUp(() {
    arrivals = [];
    downloads = [];
    foreground = false;
    batcher = NoticeBatcher(
      inForeground: () => foreground,
      showArrivals: arrivals.add,
      showDownloads: downloads.add,
    );
  });

  const quiet = NoticeBatcher.quietPeriod;
  const step = Duration(milliseconds: 100);

  test('the cap stays below the 5 seconds iOS keeps the app running', () {
    expect(NoticeBatcher.maxDelay, lessThan(const Duration(seconds: 5)));
    expect(NoticeBatcher.quietPeriod, lessThan(NoticeBatcher.maxDelay));
  });

  test('a single item is shown as it came, after the quiet period', () {
    fakeAsync((async) {
      final hello = _text(_phoneId, 1, 'hello');
      batcher.add(_arrived([hello]));
      async.elapse(quiet - step);
      expect(arrivals, isEmpty);
      async.elapse(step);
      expect(arrivals, hasLength(1));
      expect(arrivals.single.items, [hello]);
      expect(arrivals.single.scope, _withPhone);
      expect(arrivals.single.senderName, 'Pixel 8');
      expect(batcher.isPending, isFalse);
    });
  });

  test('a burst of arrivals in one conversation: one notice with every '
      'item, in timeline order', () {
    fakeAsync((async) {
      // Pictures of one send arrive in several passes, not always in order.
      final pics = [for (var i = 1; i <= 5; i++) _file(_phoneId, i, '$i.jpg')];
      batcher.add(_arrived([pics[0], pics[1]]));
      async.elapse(const Duration(milliseconds: 300));
      batcher.add(_arrived([pics[3], pics[4]]));
      async.elapse(const Duration(milliseconds: 300));
      batcher.add(_arrived([pics[2]]));
      async.elapse(quiet);
      expect(arrivals, hasLength(1));
      expect(arrivals.single.items.map((i) => i.id), pics.map((p) => p.id));
      expect(arrivals.single.scope, _withPhone);
      expect(downloads, isEmpty);
    });
  });

  test('two conversations: two notices', () {
    fakeAsync((async) {
      batcher.add(_arrived([_text(_phoneId, 1, 'a')]));
      batcher.add(
        _arrived([_text(_laptopId, 2, 'b')], scope: Scope.allDevices),
      );
      batcher.add(_arrived([_text(_laptopId, 3, 'c')], scope: _withLaptop));
      batcher.add(_arrived([_text(_phoneId, 4, 'd')]));
      async.elapse(quiet);
      expect(arrivals.map((n) => n.scope), [
        _withPhone,
        Scope.allDevices,
        _withLaptop,
      ]);
      expect(arrivals.map((n) => n.items.length), [2, 1, 1]);
      expect(arrivals[1].senderName, 'Work laptop');
    });
  });

  test('the title is the sender of the newest item', () {
    fakeAsync((async) {
      batcher.add(
        _arrived([_text(_laptopId, 5, 'newer')], scope: Scope.allDevices),
      );
      batcher.add(
        _arrived([_text(_phoneId, 2, 'older')], scope: Scope.allDevices),
      );
      async.elapse(quiet);
      expect(arrivals.single.items.last.id, const ItemId(_laptopId, 5));
      expect(arrivals.single.senderName, 'Work laptop');
    });
  });

  test('a download that finishes while its arrival waits is not shown on '
      'its own', () {
    fakeAsync((async) {
      final pic = _file(_phoneId, 1, 'cat.jpg');
      batcher.add(_arrived([pic]));
      async.elapse(const Duration(milliseconds: 500));
      batcher.add(_saved(pic));
      async.elapse(quiet);
      expect(arrivals, hasLength(1));
      expect(arrivals.single.items.single.id, pic.id);
      expect(downloads, isEmpty);
    });
  });

  test('downloads finishing after their arrival was shown: one notice for '
      'all of them', () {
    fakeAsync((async) {
      final pics = [for (var i = 1; i <= 3; i++) _file(_phoneId, i, '$i.jpg')];
      batcher.add(_arrived(pics));
      async.elapse(quiet);
      expect(arrivals, hasLength(1));

      // Large files: they finish one by one, later.
      for (final p in pics.reversed) {
        batcher.add(_saved(p));
        async.elapse(const Duration(milliseconds: 700));
      }
      async.elapse(quiet);
      expect(downloads, hasLength(1));
      expect(downloads.single.map((f) => f.id), pics.map((p) => p.id));
      expect(arrivals, hasLength(1));
    });
  });

  test('a single late download is shown on its own', () {
    fakeAsync((async) {
      final pic = _file(_phoneId, 1, 'cat.jpg');
      batcher.add(_saved(pic));
      async.elapse(quiet);
      expect(downloads.single.single.name, 'cat.jpg');
    });
  });

  test('in the foreground when due: nothing is shown, and nothing is kept '
      'for later', () {
    fakeAsync((async) {
      final pic = _file(_phoneId, 1, 'cat.jpg');
      batcher.add(_arrived([pic]));
      batcher.add(_saved(_file(_phoneId, 0, 'old.jpg')));
      foreground = true;
      async.elapse(quiet);
      expect(arrivals, isEmpty);
      expect(downloads, isEmpty);
      expect(batcher.isPending, isFalse);

      // Back in the background: the download of what the user saw is
      // announced again as any finished download.
      foreground = false;
      batcher.add(_saved(pic));
      async.elapse(quiet);
      expect(arrivals, isEmpty);
      expect(downloads.single.single.id, pic.id);
    });
  });

  test('a continuous stream is shown at the latest after the cap', () {
    fakeAsync((async) {
      var seq = 0;
      final every = quiet - step;
      // A new item just before each quiet period ends.
      void next() => batcher.add(_arrived([_text(_phoneId, ++seq, '$seq')]));
      next();
      var waited = Duration.zero;
      while (waited + every < NoticeBatcher.maxDelay) {
        async.elapse(every);
        waited += every;
        expect(arrivals, isEmpty);
        next();
      }
      async.elapse(NoticeBatcher.maxDelay - waited);
      expect(arrivals, hasLength(1));
      expect(arrivals.single.items, hasLength(seq));

      // What comes after starts a new collection.
      next();
      async.elapse(quiet);
      expect(arrivals, hasLength(2));
      expect(arrivals.last.items.single.id, ItemId(_phoneId, seq));
    });
  });

  test('dispose drops what was collected and leaves no timer', () {
    fakeAsync((async) {
      batcher.add(_arrived([_text(_phoneId, 1, 'bye')]));
      batcher.dispose();
      expect(async.pendingTimers, isEmpty);
      async.elapse(NoticeBatcher.maxDelay);
      expect(arrivals, isEmpty);
    });
  });
}
