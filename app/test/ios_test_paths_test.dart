import 'package:ferrybeam/platform/real_platform_services.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  const home = '/var/mobile/Containers/Data/Application/X';

  test('relative test paths are taken inside the iOS data container', () {
    expect(
      iosTestPaths([
        '--data-dir=Library/fbtest/A',
        '--test-log=Documents/fbtest/A.log',
        '--ticket-out=Documents/t.txt',
        '--join=@Documents/t.txt',
        '--send-file=Documents/a.bin',
        '--send-file=/abs/b.bin',
        '--shot-dir=Documents/shots',
        '--log-file=Documents/core.log',
        '--send-text=hello Documents/x',
        '--join=TICKET',
        '--auto-accept',
      ], home),
      [
        '--data-dir=$home/Library/fbtest/A',
        '--test-log=$home/Documents/fbtest/A.log',
        '--ticket-out=$home/Documents/t.txt',
        '--join=@$home/Documents/t.txt',
        '--send-file=$home/Documents/a.bin',
        '--send-file=/abs/b.bin',
        '--shot-dir=$home/Documents/shots',
        '--log-file=$home/Documents/core.log',
        '--send-text=hello Documents/x',
        '--join=TICKET',
        '--auto-accept',
      ],
    );
  });

  test('without a container path nothing changes', () {
    expect(iosTestPaths(['--data-dir=A'], ''), ['--data-dir=A']);
  });
}
