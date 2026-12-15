import 'dart:io';

import 'package:season_cat/common/constant.dart';
import 'package:season_cat/common/legacy_data.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:path/path.dart' as p;

void main() {
  group('legacyDataPath', () {
    test('names the macOS and Linux directory after the former id', () {
      expect(
        legacyDataPath(
          '/Users/a/Library/Application Support/com.season.cat',
          windows: false,
        ),
        '/Users/a/Library/Application Support/com.follow.clash',
      );
      expect(
        legacyDataPath('/home/a/.local/share/com.season.cat', windows: false),
        '/home/a/.local/share/com.follow.clash',
      );
    });

    test('keeps the suffix of a macOS debug build', () {
      expect(
        legacyDataPath('/Users/a/Support/com.season.cat.debug', windows: false),
        '/Users/a/Support/com.follow.clash.debug',
      );
    });

    test('names the Windows company and product folders', () {
      expect(
        legacyDataPath(r'C:\Users\a\Roaming\com.season\cat', windows: true),
        r'C:\Users\a\Roaming\com.follow\clash',
      );
    });

    test('leaves a directory named after something else alone', () {
      expect(legacyDataPath('/data/user/0/app/files', windows: false), isNull);
      expect(legacyDataPath('/home/a/SeasonCat', windows: false), isNull);
      expect(legacyDataPath(r'C:\Roaming\other\cat', windows: true), isNull);
      expect(legacyDataPath('/a/com.season.catalog', windows: false), isNull);
    });
  });

  group('adoptLegacyDataDirectory', () {
    late Directory root;
    late Directory current;
    late Directory legacy;

    setUp(() {
      root = Directory.systemTemp.createTempSync('legacy_data_test');
      current = Directory(p.join(root.path, packageName));
      legacy = Directory(p.join(root.path, legacyPackageName));
    });

    tearDown(() => root.deleteSync(recursive: true));

    void write(Directory directory, String name, String content) {
      File(p.join(directory.path, name))
        ..createSync(recursive: true)
        ..writeAsStringSync(content);
    }

    String read(Directory directory, String name) =>
        File(p.join(directory.path, name)).readAsStringSync();

    test('moves the former data into an empty directory', () async {
      current.createSync();
      write(legacy, 'database.sqlite', 'old');
      write(legacy, 'profiles/1.yaml', 'profile');
      final moved = <(String, String)>[];

      final result = await adoptLegacyDataDirectory(
        current,
        windows: false,
        onMoved: (from, to) async => moved.add((from, to)),
      );

      expect(result.path, current.path);
      expect(read(current, 'database.sqlite'), 'old');
      expect(read(current, 'profiles/1.yaml'), 'profile');
      expect(legacy.existsSync(), isFalse);
      expect(moved, [(legacy.path, current.path)]);
    });

    test('moves the former data when the directory is missing', () async {
      write(legacy, 'config.yaml', 'old');

      final result = await adoptLegacyDataDirectory(current, windows: false);

      expect(result.path, current.path);
      expect(read(current, 'config.yaml'), 'old');
    });

    test('keeps a directory that already holds data', () async {
      write(current, 'database.sqlite', 'new');
      write(legacy, 'database.sqlite', 'old');
      var moved = false;

      final result = await adoptLegacyDataDirectory(
        current,
        windows: false,
        onMoved: (_, _) async => moved = true,
      );

      expect(result.path, current.path);
      expect(read(current, 'database.sqlite'), 'new');
      expect(read(legacy, 'database.sqlite'), 'old');
      expect(moved, isFalse);
    });

    test('changes nothing without former data', () async {
      current.createSync();
      legacy.createSync();

      final result = await adoptLegacyDataDirectory(current, windows: false);

      expect(result.path, current.path);
      expect(current.existsSync(), isTrue);
      expect(legacy.existsSync(), isTrue);
    });

    test('ignores a directory not named after the app', () async {
      final other = Directory(p.join(root.path, 'files'))..createSync();

      final result = await adoptLegacyDataDirectory(other, windows: false);

      expect(result.path, other.path);
    });

    test('finishes the move when the follow-up step fails', () async {
      write(legacy, 'config.yaml', 'old');

      final result = await adoptLegacyDataDirectory(
        current,
        windows: false,
        onMoved: (_, _) async => throw const FileSystemException('busy'),
      );

      expect(result.path, current.path);
      expect(read(current, 'config.yaml'), 'old');
    });
  });

  group('copyMacosDefaults', () {
    test('exports the former domain and imports it under the new id', () async {
      final calls = <List<String>>[];
      Future<ProcessResult> run(String name, List<String> arguments) async {
        calls.add([name, ...arguments]);
        if (arguments.first == 'export') {
          File(arguments.last).writeAsStringSync('<plist/>');
        }
        return ProcessResult(0, 0, '', '');
      }

      await copyMacosDefaults(
        from: legacyPackageName,
        to: packageName,
        run: run,
      );

      expect(calls, hasLength(2));
      expect(calls[0].take(3), ['defaults', 'export', legacyPackageName]);
      expect(calls[1].take(3), ['defaults', 'import', packageName]);
      expect(calls[1].last, calls[0].last);
      expect(File(calls[0].last).existsSync(), isFalse);
    });

    test('imports nothing when the former domain is missing', () async {
      final calls = <List<String>>[];
      Future<ProcessResult> run(String name, List<String> arguments) async {
        calls.add([name, ...arguments]);
        return ProcessResult(0, 1, '', 'Domain does not exist');
      }

      await copyMacosDefaults(
        from: legacyPackageName,
        to: packageName,
        run: run,
      );

      expect(calls, hasLength(1));
    });
  });
}
