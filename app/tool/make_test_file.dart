// Regenerates a test file identical to the one the app's `--send-generated`
// hook writes, so its hash can be compared with what arrived.
//
//   dart run tool/make_test_file.dart <path> <MiB> [seed]
// ignore: avoid_relative_lib_imports
import '../lib/dev/test_file.dart';

Future<void> main(List<String> args) async {
  if (args.length < 2) {
    throw ArgumentError('usage: make_test_file.dart <path> <MiB> [seed]');
  }
  final mib = int.parse(args[1]);
  final seed = args.length > 2 ? int.parse(args[2]) : 1;
  await writeTestFile(args[0], mib << 20, seed: seed);
}
