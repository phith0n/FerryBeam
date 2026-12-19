import 'dart:io';

import 'package:ferrybeam/ui/files/file_kind.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter_test/flutter_test.dart';

/// The Linux runner refuses to open the same extensions the UI warns about.
/// `linux/runner/file_safety.cc` keeps its list between two marker comments
/// as quoted lower-case strings separated by commas and nothing else.
Set<String> _nativeList() {
  final source = File('linux/runner/file_safety.cc').readAsStringSync();
  const begin = '// BEGIN program-extensions';
  const end = '// END program-extensions';
  final from = source.indexOf(begin);
  final to = source.indexOf(end);
  expect(from, isNonNegative, reason: 'no "$begin" in file_safety.cc');
  expect(to, greaterThan(from), reason: 'no "$end" after "$begin"');
  expect(source.indexOf(begin, from + 1), -1, reason: 'two BEGIN markers');
  final block = source.substring(from + begin.length, to);
  final quoted = RegExp(r'"([^"\\]*)"');
  // Only strings, commas and white space: a comment or a C++ identifier in
  // the block would be invisible to this comparison.
  expect(
    block.replaceAll(quoted, '').trim(),
    matches(RegExp(r'^[\s,]*$')),
    reason: 'the list holds something other than quoted strings',
  );
  final names = [for (final m in quoted.allMatches(block)) m.group(1)!];
  expect(names.toSet(), hasLength(names.length), reason: 'duplicates');
  return names.toSet();
}

void main() {
  test('the Dart and C++ lists of Linux program extensions are identical', () {
    final native = _nativeList();
    expect(
      native.difference(linuxProgramExtensions),
      isEmpty,
      reason: 'only in file_safety.cc',
    );
    expect(
      linuxProgramExtensions.difference(native),
      isEmpty,
      reason: 'only in file_kind.dart',
    );
  });

  test('the Linux list is lower case without a leading dot', () {
    for (final e in linuxProgramExtensions) {
      expect(e, e.toLowerCase());
      expect(e, isNot(startsWith('.')));
      expect(e, isNot(endsWith('.')));
    }
  });

  group('isProgramFile', () {
    tearDown(() => debugDefaultTargetPlatformOverride = null);

    test('Linux: the Linux list, by suffix and in any case', () {
      debugDefaultTargetPlatformOverride = TargetPlatform.linux;
      for (final name in [
        'install.sh',
        'Tool.AppImage',
        'app.desktop',
        'game.pkg.tar.zst',
        'GAME.PKG.TAR.ZST',
        'driver.ko',
        'setup.exe',
        'libfoo.so',
        'Meeting.rdp', // connects to the desktop it names
        'office.remmina',
        'disk.iso', // the desktop mounts it
        'card.img',
      ]) {
        expect(isProgramFile(name), isTrue, reason: name);
      }
      for (final name in [
        'notes.txt',
        'photo.jpg',
        'publish', // ends in "sh" but has no ".sh"
        'archive.tar.zst', // only the package suffix counts
        'zst',
        'run.ps1', // Windows only
        'script.js', // Windows only
        'drawing.vhdx', // Windows only
      ]) {
        expect(isProgramFile(name), isFalse, reason: name);
      }
    });

    test('Windows: the Windows list, as before', () {
      debugDefaultTargetPlatformOverride = TargetPlatform.windows;
      expect(isProgramFile('setup.EXE'), isTrue);
      expect(isProgramFile('run.ps1'), isTrue);
      expect(isProgramFile('disk.iso'), isTrue);
      expect(isProgramFile('tool.AppImage'), isFalse);
      expect(isProgramFile('game.pkg.tar.zst'), isFalse);
      expect(isProgramFile('notes.txt'), isFalse);
    });

    test('elsewhere the native side decides alone', () {
      for (final platform in [
        TargetPlatform.macOS,
        TargetPlatform.android,
        TargetPlatform.iOS,
      ]) {
        debugDefaultTargetPlatformOverride = platform;
        expect(isProgramFile('setup.exe'), isFalse, reason: '$platform');
        expect(isProgramFile('install.sh'), isFalse, reason: '$platform');
      }
    });
  });
}
