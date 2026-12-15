import 'dart:convert';
import 'dart:io';

import 'git.dart';
import 'models.dart';
import 'parser.dart';
import 'render.dart';

/// Versions up to and including this tag are frozen: they predate the
/// structured pipeline and are kept verbatim at the bottom of `CHANGELOG.md`.
const frozenBoundaryTag = 'v0.8.96';

const changelogDataPath = 'changelog.json';

const changelogMarkdownPath = 'CHANGELOG.md';

class PendingVersion {
  const PendingVersion({
    required this.version,
    required this.date,
    this.prerelease = false,
  });

  final String version;
  final String date;
  final bool prerelease;

  String get tag => 'v$version';
}

class ChangelogBuildResult {
  const ChangelogBuildResult({
    required this.changelog,
    required this.warnings,
    this.commitIdsByTag = const <String, Set<String>>{},
    this.underivable = const <String>{},
  });

  final Changelog changelog;
  final List<String> warnings;

  /// Short hashes of every commit that fed each version, including the ones
  /// that produced no entry. `verify` uses it to allow hand written entries as
  /// long as they point at a commit that really is in the version's range.
  final Map<String, Set<String>> commitIdsByTag;

  /// Versions whose range starts at a boundary tag this clone lacks. Git
  /// cannot say which commits they hold, so they are kept as recorded (or left
  /// empty) and `verify` skips them rather than walking the whole history.
  final Set<String> underivable;
}

class ChangelogBuilder {
  ChangelogBuilder(this.git, {this.boundary = frozenBoundaryTag});

  final Git git;
  final String boundary;

  /// A stable version [recorded] already holds is kept as written, so wording,
  /// merges and omissions edited after a release survive the next one.
  ChangelogBuildResult build({PendingVersion? pending, Changelog? recorded}) {
    final kept = <String, ChangelogVersion>{
      for (final version in recorded?.versions ?? const <ChangelogVersion>[])
        if (!version.prerelease) version.tag: version,
    };
    final boundaryTag = VersionTag.tryParse(boundary);
    final boundaryRef = boundaryTag == null
        ? null
        : git.resolveVersion(boundaryTag.name);
    final boundaryMissing = boundaryTag != null && boundaryRef == null;
    final stable = git
        .stableTags()
        .where((tag) => boundaryTag == null || tag.compareTo(boundaryTag) > 0)
        .toList();
    final parser = ChangelogParser();
    final versions = <ChangelogVersion>[];
    final commitIdsByTag = <String, Set<String>>{};
    final underivable = <String>{};
    final warnings = <String>[];

    String unbounded(String tag) =>
        '$tag starts at $boundary, which this repository has neither as a '
        'tag nor as a release commit; its commits are not derived';

    final pendingTag = pending != null && !git.tagExists(pending.tag)
        ? pending.tag
        : null;
    if (pending != null && pendingTag != null) {
      final unknownStart = stable.isEmpty && boundaryMissing;
      final commits = unknownStart
          ? const <RawCommit>[]
          : git.commits(
              from: stable.isEmpty ? boundaryRef : stable.first.ref,
              to: 'HEAD',
            );
      if (unknownStart) {
        underivable.add(pendingTag);
        warnings.add(unbounded(pendingTag));
      }
      commitIdsByTag[pendingTag] = _idsOf(commits);
      versions.add(
        ChangelogVersion(
          version: pending.version,
          tag: pendingTag,
          date: pending.date,
          prerelease: pending.prerelease,
          groups: groupItems(parser.parseAll(commits)),
        ),
      );
    }

    for (var index = 0; index < stable.length; index++) {
      final tag = stable[index];
      // A prerelease of a version whose release commit is already here: the
      // pending section is the one being published, so it takes the tag.
      if (tag.name == pendingTag) {
        continue;
      }
      final existing = kept[tag.name];
      if (index + 1 >= stable.length && boundaryMissing) {
        underivable.add(tag.name);
        if (existing == null) {
          warnings.add(unbounded(tag.name));
        }
        versions.add(
          existing ??
              ChangelogVersion(
                version: tag.version,
                tag: tag.name,
                date: git.tagDate(tag.ref),
                groups: const <ChangelogGroup>[],
              ),
        );
        continue;
      }
      final previous = index + 1 < stable.length
          ? stable[index + 1].ref
          : boundaryRef;
      final commits = git.commits(from: previous, to: tag.ref);
      commitIdsByTag[tag.name] = _idsOf(commits);
      if (existing != null) {
        versions.add(existing);
        continue;
      }
      versions.add(
        ChangelogVersion(
          version: tag.version,
          tag: tag.name,
          date: git.tagDate(tag.ref),
          groups: groupItems(parser.parseAll(commits)),
        ),
      );
    }

    return ChangelogBuildResult(
      changelog: Changelog(versions: versions),
      warnings: [...parser.warnings, ...warnings],
      commitIdsByTag: commitIdsByTag,
      underivable: underivable,
    );
  }

  Set<String> _idsOf(List<RawCommit> commits) =>
      commits.map((commit) => commit.shortHash).toSet();
}

final _frozenComment = RegExp(r'\s*<!--.*?-->', dotAll: true);

/// End of the generated head: the frozen marker plus whatever comment lines
/// follow it. Matching comments by shape rather than by text means the note can
/// be reworded without stranding the previous wording in the frozen tail.
int _frozenBoundary(String content) {
  final markerIndex = content.indexOf(changelogFrozenMarker);
  if (markerIndex < 0) {
    return -1;
  }
  var cursor = markerIndex + changelogFrozenMarker.length;
  while (true) {
    final match = _frozenComment.matchAsPrefix(content, cursor);
    if (match == null) {
      return cursor;
    }
    cursor = match.end;
  }
}

String mergeMarkdown(String rendered, String existing) {
  final boundary = _frozenBoundary(existing);
  if (boundary < 0) {
    var tail = existing.trimLeft();
    if (tail.startsWith(changelogTitle)) {
      tail = tail.substring(changelogTitle.length).trimLeft();
    }
    return '$rendered$tail';
  }
  return '$rendered${existing.substring(boundary).trimLeft()}';
}

String markdownHead(String content) {
  final boundary = _frozenBoundary(content);
  return boundary < 0 ? content : content.substring(0, boundary);
}

/// Tags [derived] has a version for that [recorded] never wrote down.
///
/// This is what catches a release tagged without running `release` first. The
/// entry-by-entry checks in `verify` only look at versions both sides have, so
/// a version missing from `changelog.json` outright would otherwise pass and
/// only surface at the end of the release, when `render` finds no notes for the
/// tag being published.
List<String> missingReleaseTags(Changelog recorded, Changelog derived) {
  final known = <String>{for (final version in recorded.versions) version.tag};
  return <String>[
    for (final version in derived.versions)
      if (!known.contains(version.tag)) version.tag,
  ];
}

String encodeChangelog(Changelog changelog) =>
    '${const JsonEncoder.withIndent('  ').convert(changelog.toJson())}\n';

Changelog decodeChangelog(String source) =>
    Changelog.fromJson(jsonDecode(source) as Map<String, dynamic>);

String readPubspecVersion(String pubspec) {
  final match = RegExp(
    r'^version:\s*(\d+\.\d+\.\d+)',
    multiLine: true,
  ).firstMatch(pubspec);
  if (match == null) {
    throw StateError('No version found in pubspec.yaml');
  }
  return match.group(1)!;
}

String today() {
  final now = DateTime.now();
  final month = now.month.toString().padLeft(2, '0');
  final day = now.day.toString().padLeft(2, '0');
  return '${now.year}-$month-$day';
}

File resolve(String root, String path) {
  final separator = Platform.pathSeparator;
  if (path.startsWith(separator) || RegExp(r'^[A-Za-z]:[\\/]').hasMatch(path)) {
    return File(path);
  }
  return File('$root$separator$path');
}
