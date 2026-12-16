// ignore_for_file: invalid_use_of_visible_for_testing_member

import 'dart:convert';
import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:riverpod/misc.dart' show Override;
import 'package:season_cat/core/service_probe.dart' show routedOutbound;
import 'package:season_cat/enum/enum.dart';
import 'package:season_cat/manager/app_manager.dart';
import 'package:season_cat/models/models.dart';
import 'package:season_cat/pages/home.dart';
import 'package:season_cat/providers/ip_quality.dart';
import 'package:season_cat/providers/outbound_ip.dart';
import 'package:season_cat/providers/providers.dart';
import 'package:season_cat/providers/routed_probe.dart';
import 'package:season_cat/state.dart';
import 'package:season_cat/ui/icons/icons.dart';
import 'package:season_cat/ui/ui.dart';
import 'package:season_cat/views/dashboard/layout.dart';
import 'package:season_cat/views/dashboard/widgets/status_card.dart';
import 'package:season_cat/views/theme.dart';

import '../test/helpers/test_app.dart';
import '../test/helpers/test_profiles.dart';

// Renders the screens CI publishes as images into screenshot_test/goldens:
// run `flutter test screenshot_test` with SCREENSHOT_FONTS naming a directory
// of CJK font files.

const _sans = 'ScreenshotSans';
const _ip = '203.0.113.9';
const _profile = Profile(id: 1, autoUpdateDuration: Duration.zero);
const _quality = IpQuality(
  ip: _ip,
  type: IpType.residential,
  reports: [
    IpSourceReport(
      source: IpQualitySource.ipLocate,
      vpn: false,
      proxy: false,
      tor: false,
      abuser: false,
    ),
  ],
  organization: 'Example Broadband',
  asn: 64500,
);
const _shot = Key('shot');
const _phone = Size(390, 844);

Future<void> _loadFonts() async {
  final manifest =
      jsonDecode(await rootBundle.loadString('FontManifest.json'))
          as List<dynamic>;
  for (final entry in manifest.cast<Map<String, dynamic>>()) {
    final assets = [
      for (final font in (entry['fonts'] as List<dynamic>))
        (font as Map<String, dynamic>)['asset'] as String,
    ];
    for (final family in [
      entry['family'] as String,
      if (entry['family'] == 'JetBrainsMono') 'monospace',
    ]) {
      final loader = FontLoader(family);
      for (final asset in assets) {
        loader.addFont(rootBundle.load(asset));
      }
      await loader.load();
    }
  }
  final directory = Platform.environment['SCREENSHOT_FONTS'];
  if (directory == null) return;
  final loader = FontLoader(_sans);
  for (final file in Directory(directory).listSync().whereType<File>()) {
    loader.addFont(file.readAsBytes().then(ByteData.sublistView));
  }
  await loader.load();
}

List<Override> _statusOverrides({String country = 'JP'}) => [
  profilesProvider.overrideWithValue(const [_profile]),
  suspendProvider.overrideWithValue(false),
  rootAccessProvider.overrideWith((_) async => false),
  outboundIpProbeProvider.overrideWithBuild(
    (_, _) => RoutedProbeState({
      routedOutbound: ProbeEntry(
        phase: ProbePhase.fresh,
        value: IpInfo(ip: _ip, countryCode: country),
      ),
    }),
  ),
  ipQualityProvider.overrideWith((_, _) async => _quality),
];

Widget _statusPage() => ListView(
  padding: const EdgeInsets.fromLTRB(16, 64, 16, 120),
  children: const [
    DashboardDensityScope(
      density: DashboardDensity.mobile,
      scale: 1,
      child: StatusCard(),
    ),
  ],
);

NavigationItemsState _items() => NavigationItemsState(
  value: [
    for (final (glyph, label) in [
      (AppGlyphs.dashboard, PageLabel.dashboard),
      (AppGlyphs.proxies, PageLabel.proxies),
      (AppGlyphs.profiles, PageLabel.profiles),
      (AppGlyphs.tools, PageLabel.tools),
    ])
      NavigationItem(
        glyph: glyph,
        label: label,
        builder: (_) => label == PageLabel.dashboard
            ? _statusPage()
            : const SizedBox.shrink(),
      ),
  ],
);

Future<ProviderContainer> _pump(
  WidgetTester tester, {
  required Widget child,
  Size size = _phone,
  List<Override> overrides = const [],
  Widget Function(Widget child)? wrap,
}) async {
  tester.view
    ..physicalSize = size * 3
    ..devicePixelRatio = 3
    ..padding = const FakeViewPadding(top: 141, bottom: 102);
  addTearDown(tester.view.reset);
  final container = ProviderContainer(overrides: overrides);
  addTearDown(container.dispose);
  globalState.container = container;
  container.read(viewSizeProvider.notifier).value = size;
  final theme = ThemeData(
    colorScheme: container.read(genColorSchemeProvider(Brightness.light)),
    fontFamily: _sans,
    fontFamilyFallback: const ['Twemoji'],
  );
  await tester.pumpWidget(
    RepaintBoundary(
      key: _shot,
      child: UncontrolledProviderScope(
        container: container,
        child: TestApp(
          locale: const Locale('zh'),
          theme: theme,
          themeMode: ThemeMode.light,
          homeBuilder: wrap ?? (child) => child,
          child: child,
        ),
      ),
    ),
  );
  await _settle(tester);
  return container;
}

Future<void> _settle(WidgetTester tester) async {
  for (var i = 0; i < 4; i++) {
    await tester.runAsync(() => Future<void>.delayed(commonDuration));
    await tester.pump(const Duration(milliseconds: 500));
  }
}

Future<void> _capture(WidgetTester tester, String name) async {
  final boundary = tester.renderObject<RenderRepaintBoundary>(
    find.byKey(_shot),
  );
  await tester.runAsync(() async {
    final image = await boundary.toImage(pixelRatio: 3);
    final png = await image.toByteData(format: ui.ImageByteFormat.png);
    image.dispose();
    final file = File('screenshot_test/goldens/$name.png');
    await file.parent.create(recursive: true);
    await file.writeAsBytes(png!.buffer.asUint8List());
  });
}

void main() {
  setUpAll(() async {
    WidgetsApp.debugAllowBannerOverride = false;
    await _loadFonts();
  });

  for (final floating in [true, false]) {
    testWidgets('home with a ${floating ? 'floating' : 'fixed'} bottom bar', (
      tester,
    ) async {
      final container = await _pump(
        tester,
        child: const HomePage(),
        overrides: [
          navigationItemsStateProvider.overrideWithValue(_items()),
          ..._statusOverrides(),
        ],
      );
      container
          .read(appSettingProvider.notifier)
          .update((state) => state.copyWith(floatingNavigationBar: floating));
      await _settle(tester);

      await _capture(tester, floating ? '01_home_floating' : '02_home_fixed');
      expect(tester.takeException(), isNull);
    });
  }

  testWidgets('theme page with the bottom bar style choice', (tester) async {
    await _pump(
      tester,
      child: const ThemeView(),
      size: const Size(390, 1500),
      overrides: [profilesProvider.overrideWith(TestProfiles.new)],
    );

    await _capture(tester, '03_theme');
    expect(tester.takeException(), isNull);
  });

  testWidgets('status card with the flag and its country code', (tester) async {
    await _pump(
      tester,
      child: _statusPage(),
      size: const Size(390, 420),
      overrides: _statusOverrides(),
    );

    await _capture(tester, '04_status_card_jp');
    expect(find.text('JP'), findsOneWidget);
    expect(tester.takeException(), isNull);
  });

  testWidgets('status card with a flag that has no white field', (
    tester,
  ) async {
    await _pump(
      tester,
      child: _statusPage(),
      size: const Size(390, 420),
      overrides: _statusOverrides(country: 'US'),
    );

    await _capture(tester, '07_status_card_us');
    expect(find.text('US'), findsOneWidget);
    expect(tester.takeException(), isNull);
  });

  for (final debugBuild in [false, true]) {
    testWidgets('a ${debugBuild ? 'debug' : 'release'} prerelease build', (
      tester,
    ) async {
      final wasDebug = AppEnvManager.debugBuild;
      globalState.appEnv = 'pre';
      AppEnvManager.debugBuild = debugBuild;
      addTearDown(() {
        globalState.appEnv = 'stable';
        AppEnvManager.debugBuild = wasDebug;
      });

      await _pump(
        tester,
        child: const HomePage(),
        overrides: [
          navigationItemsStateProvider.overrideWithValue(_items()),
          ..._statusOverrides(),
        ],
        wrap: (child) => AppEnvManager(child: child),
      );

      await _capture(tester, debugBuild ? '06_pre_debug' : '05_pre_release');
      expect(find.byType(Banner), debugBuild ? findsOneWidget : findsNothing);
      expect(tester.takeException(), isNull);
    });
  }
}
