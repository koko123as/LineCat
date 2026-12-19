import 'package:season_cat/manager/app_manager.dart';
import 'package:season_cat/providers/app.dart';
import 'package:season_cat/state.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  setUpAll(() {
    globalState.appEnv = 'stable';
  });

  Future<void> pump(WidgetTester tester, {required bool developerBuild}) async {
    await tester.pumpWidget(
      ProviderScope(
        overrides: [isDeveloperBuildProvider.overrideWithValue(developerBuild)],
        child: const Directionality(
          textDirection: TextDirection.ltr,
          child: AppEnvManager(child: SizedBox(key: Key('child'))),
        ),
      ),
    );
  }

  testWidgets('a stable build carries no banner', (tester) async {
    await pump(tester, developerBuild: false);

    expect(find.byKey(const Key('child')), findsOneWidget);
    expect(find.byType(Banner), findsNothing);
  });

  testWidgets('a debug run of a prerelease env is marked DEBUG', (
    tester,
  ) async {
    globalState.appEnv = 'pre';
    addTearDown(() => globalState.appEnv = 'stable');

    await pump(tester, developerBuild: false);

    final banner = tester.widget<Banner>(find.byType(Banner));
    expect(banner.message, 'DEBUG');
  });

  testWidgets('a release build of a prerelease env carries no banner', (
    tester,
  ) async {
    final debugBuild = AppEnvManager.debugBuild;
    globalState.appEnv = 'pre';
    AppEnvManager.debugBuild = false;
    addTearDown(() {
      globalState.appEnv = 'stable';
      AppEnvManager.debugBuild = debugBuild;
    });

    await pump(tester, developerBuild: false);

    expect(find.byKey(const Key('child')), findsOneWidget);
    expect(find.byType(Banner), findsNothing);
  });

  testWidgets('a Developer build is bannered on any channel', (tester) async {
    await pump(tester, developerBuild: true);

    final banner = tester.widget<Banner>(find.byType(Banner));
    expect(banner.message, 'DEVELOPER');
    expect(find.byKey(const Key('child')), findsOneWidget);
  });
}
