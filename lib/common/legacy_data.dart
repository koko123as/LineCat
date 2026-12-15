import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:path/path.dart' as p;
import 'package:path_provider/path_provider.dart';

import 'constant.dart';
import 'system.dart' show ProcessRunner;

/// The identifier releases before [packageName] shipped under: the macOS
/// bundle id and the Linux application id, which name the data directory.
const legacyPackageName = 'com.follow.clash';

/// Where [current], the data directory of this install, was before the app
/// identifier became [packageName], or null when [current] is not named after
/// it.
///
/// macOS and Linux name the directory after the identifier, a macOS debug
/// build adding `.debug`. Windows names it `<CompanyName>\<ProductName>` from
/// windows/runner/Runner.rc, `com.follow\clash` before and `com.season\cat`
/// now.
@visibleForTesting
String? legacyDataPath(String current, {required bool windows}) {
  final context = windows ? p.windows : p.posix;
  final name = context.basename(current);
  if (windows) {
    final company = context.dirname(current);
    if ('${context.basename(company)}.$name' != packageName) return null;
    return context.join(context.dirname(company), 'com.follow', 'clash');
  }
  if (name != packageName && !name.startsWith('$packageName.')) return null;
  return context.join(
    context.dirname(current),
    '$legacyPackageName${name.substring(packageName.length)}',
  );
}

/// Moves the data an install kept under [legacyPackageName] into [current]
/// the first time the renamed app starts, while [current] is still empty.
///
/// Returns the directory to use: [current], or the former one when it could
/// not be moved, such as while the old version still runs and holds its files
/// open on Windows, so a failed move never shows an empty install. The next
/// start tries the move again. [onMoved] runs once the data has moved.
Future<Directory> adoptLegacyDataDirectory(
  Directory current, {
  bool? windows,
  Future<void> Function(String legacyPath, String currentPath)? onMoved,
}) async {
  final isWindows = windows ?? Platform.isWindows;
  final legacyPath = legacyDataPath(current.path, windows: isWindows);
  if (legacyPath == null) return current;
  final legacy = Directory(legacyPath);
  try {
    if (!await legacy.exists() || await legacy.list().isEmpty) {
      return current;
    }
    if (await current.exists()) {
      if (!await current.list().isEmpty) return current;
      await current.delete();
    }
    await current.parent.create(recursive: true);
    await legacy.rename(current.path);
  } catch (e) {
    debugPrint('Could not move $legacyPath to ${current.path}: $e');
    return await legacy.exists() ? legacy : current;
  }
  if (isWindows) await _removeEmpty(legacy.parent);
  if (onMoved != null) {
    try {
      await onMoved(legacyPath, current.path);
    } catch (e) {
      debugPrint('Could not finish moving $legacyPath: $e');
    }
  }
  return current;
}

/// Windows leaves the `com.follow` folder behind once `clash` moves out.
Future<void> _removeEmpty(Directory parent) async {
  try {
    if (await parent.list().isEmpty) await parent.delete();
  } catch (_) {
    // A folder left behind is harmless.
  }
}

/// Copies the macOS user defaults, where shared_preferences keeps its values,
/// from the bundle id a moved data directory was named after to the one it is
/// named after now.
Future<void> copyMacosDefaults({
  required String from,
  required String to,
  ProcessRunner run = Process.run,
}) async {
  final temp = await Directory.systemTemp.createTemp('seasoncat_defaults');
  try {
    final plist = p.join(temp.path, 'defaults.plist');
    final exported = await run('defaults', ['export', from, plist]);
    if (exported.exitCode != 0 || !await File(plist).exists()) return;
    final imported = await run('defaults', ['import', to, plist]);
    if (imported.exitCode != 0) {
      debugPrint('defaults import $to failed: ${imported.stderr}');
    }
  } finally {
    await temp.delete(recursive: true);
  }
}

/// The data directory path_provider names after the app identifier, holding
/// what a release before the identifier changed kept there.
Future<Directory> supportDirectoryWithLegacyData() async {
  final current = await getApplicationSupportDirectory();
  return adoptLegacyDataDirectory(current, onMoved: _adoptMacosDefaults);
}

Future<void> _adoptMacosDefaults(String legacyPath, String currentPath) async {
  if (!Platform.isMacOS) return;
  await copyMacosDefaults(
    from: p.basename(legacyPath),
    to: p.basename(currentPath),
  );
}
