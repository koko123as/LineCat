import 'package:season_cat/common/app_ports.dart';
import 'package:season_cat/enum/enum.dart';
import 'package:season_cat/models/models.dart';
import 'package:season_cat/pages/home.dart';
import 'package:season_cat/providers/providers.dart';
import 'package:season_cat/state.dart';
import 'package:season_cat/ui/icons/icons.dart';
import 'package:season_cat/views/navigation.dart';
import 'package:season_cat/widgets/widgets.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:riverpod_annotation/riverpod_annotation.dart';

import '../helpers/test_app.dart';
import '../helpers/host_scaffold.dart';

const _mobileSize = Size(400, 800);

final _bar = find.byType(PlainDockBar);

final _selection = find.byKey(const ValueKey('plain-dock-selection'));

const _addLabel = 'Add';

IconButtonData _addAction() {
  return IconButtonData(
    glyph: AppGlyphs.add,
    onPressed: () {},
    tooltip: _addLabel,
  );
}

Widget _page(String title, {IconButtonData? primaryAction}) {
  return Scaffold(
    title: title,
    primaryAction: primaryAction,
    body: Text('page:$title'),
  );
}

Future<ProviderContainer> _pumpHome(
  WidgetTester tester, {
  List<Override> overrides = const [],
  bool settle = true,
}) async {
  tester.view.physicalSize = _mobileSize;
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  final container = ProviderContainer(
    overrides: [
      profilesProvider.overrideWithValue([
        const Profile(id: 1, autoUpdateDuration: Duration.zero),
      ]),
      suspendProvider.overrideWithValue(false),
      ...overrides,
      navigationItemsStateProvider.overrideWithValue(
        NavigationItemsState(
          value: [
            NavigationItem(
              glyph: AppGlyphs.dashboard,
              label: PageLabel.dashboard,
              builder: (_) => _page('dashboard'),
            ),
            NavigationItem(
              glyph: AppGlyphs.profiles,
              label: PageLabel.profiles,
              builder: (_) => _page('profiles', primaryAction: _addAction()),
            ),
            NavigationItem(
              glyph: AppGlyphs.tools,
              label: PageLabel.tools,
              builder: (_) => _page('tools'),
            ),
          ],
        ),
      ),
    ],
  );
  addTearDown(container.dispose);
  globalState.container = container;
  container.read(viewSizeProvider.notifier).value = _mobileSize;
  await tester.pumpWidget(
    UncontrolledProviderScope(
      container: container,
      child: const TestApp(includeNavigatorKey: false, child: HomePage()),
    ),
  );
  if (settle) {
    await tester.pumpAndSettle();
  } else {
    await tester.pump(const Duration(seconds: 1));
  }
  return container;
}

Future<void> _pumpDock(WidgetTester tester, List<String> labels) {
  return tester.pumpWidget(
    TestApp(
      child: HostScaffold(
        body: Align(
          alignment: Alignment.bottomCenter,
          child: PlainNavigationDock(
            destinations: [
              for (final label in labels)
                NavigationDockDestination(glyph: AppGlyphs.tools, label: label),
            ],
            selectedIndex: 0,
            onSelected: (_) {},
          ),
        ),
      ),
    ),
  );
}

Finder _glyphIn(Glyph glyph) => find.descendant(
  of: _bar,
  matching: find.byWidgetPredicate(
    (widget) => widget is GlyphIcon && widget.glyph == glyph,
  ),
);

void main() {
  setUp(() {
    navigationPort = navigation;
    addTearDown(() => navigationPort = null);
  });

  testWidgets('the dock stays centred alone on every page, the dashboard '
      'included', (tester) async {
    final container = await _pumpHome(tester);

    final bar = tester.getRect(_bar);
    expect(bar.center.dx, _mobileSize.width / 2);

    await tester.tap(_glyphIn(AppGlyphs.tools));
    await tester.pumpAndSettle();
    expect(container.read(currentPageLabelProvider), PageLabel.tools);
    final alone = tester.getRect(_bar);
    expect(alone.center.dx, _mobileSize.width / 2);
    expect(alone.width, lessThan(_mobileSize.width - 40));
    expect(tester.takeException(), isNull);
  });

  testWidgets('the dock keeps the floating dock\'s height and inset', (
    tester,
  ) async {
    await _pumpHome(tester);
    final dock = find.byType(PlainNavigationDock);
    final context = tester.element(dock);
    expect(tester.getSize(_bar).height, NavigationDock.heightOf(context));
    expect(
      tester.getRect(_bar).bottom,
      _mobileSize.height -
          (NavigationDock.insetOf(context) - NavigationDock.heightOf(context)),
    );
  });

  testWidgets('the dock draws flat, with no shadow and no glass', (
    tester,
  ) async {
    await _pumpHome(tester);
    final dock = find.byType(PlainNavigationDock);
    final shadowed = find.descendant(
      of: dock,
      matching: find.byWidgetPredicate(
        (widget) => switch (widget) {
          DecoratedBox(decoration: ShapeDecoration(:final shadows?)) =>
            shadows.isNotEmpty,
          DecoratedBox(decoration: BoxDecoration(:final boxShadow?)) =>
            boxShadow.isNotEmpty,
          PhysicalModel(:final elevation) => elevation > 0,
          PhysicalShape(:final elevation) => elevation > 0,
          _ => false,
        },
      ),
    );
    expect(shadowed, findsNothing);
    expect(
      find.descendant(of: dock, matching: find.byType(LiquidGlass)),
      findsNothing,
    );
    for (final surface in tester.widgetList<Surface>(
      find.descendant(of: dock, matching: find.byType(Surface)),
    )) {
      expect(surface.elevation, 0);
    }
  });

  testWidgets('a tap switches the page and the selection rests under it', (
    tester,
  ) async {
    final container = await _pumpHome(tester);
    final dashboard = tester.getRect(_glyphIn(AppGlyphs.dashboard));
    expect(
      tester.getRect(_selection).center.dx,
      closeTo(dashboard.center.dx, 1),
    );

    await tester.tap(_glyphIn(AppGlyphs.tools));
    await tester.pumpAndSettle();
    expect(container.read(currentPageLabelProvider), PageLabel.tools);
    expect(tester.widget<PlainDockBar>(_bar).selectedIndex, 2);
    final tools = tester.getRect(_glyphIn(AppGlyphs.tools));
    final rest = tester.getRect(_selection);
    expect(rest.center.dx, closeTo(tools.center.dx, 1));
    expect(rest.height, tester.getSize(_bar).height - 8);
    expect(tester.takeException(), isNull);
  });

  testWidgets('a press neither swells nor lifts anything', (tester) async {
    await _pumpHome(tester);
    final bar = tester.getRect(_bar);
    final selection = tester.getRect(_selection);
    final tools = tester.getRect(_glyphIn(AppGlyphs.tools));

    final finger = await tester.startGesture(tools.center);
    for (var i = 0; i < 20; i++) {
      await tester.pump(const Duration(milliseconds: 16));
      expect(tester.getRect(_bar), bar);
      expect(tester.getRect(_selection), selection);
      expect(tester.getRect(_glyphIn(AppGlyphs.tools)), tools);
    }
    await finger.cancel();
    await tester.pumpAndSettle();
    expect(tester.getRect(_selection), selection);
  });

  testWidgets('dragging along the dock selects nothing', (tester) async {
    final container = await _pumpHome(tester);
    final bar = tester.getRect(_bar);
    final selection = tester.getRect(_selection);

    final finger = await tester.startGesture(
      tester.getCenter(_glyphIn(AppGlyphs.dashboard)),
    );
    for (var i = 1; i <= 10; i++) {
      await finger.moveBy(Offset(bar.width * 0.07, 0));
      await tester.pump(const Duration(milliseconds: 16));
      expect(tester.getRect(_selection), selection);
    }
    await finger.up();
    await tester.pumpAndSettle();
    expect(container.read(currentPageLabelProvider), PageLabel.dashboard);
    expect(tester.getRect(_selection), selection);
    expect(tester.getRect(_bar), bar);
  });

  testWidgets('a long press selects only as a tap would', (tester) async {
    final container = await _pumpHome(tester);
    final selection = tester.getRect(_selection);

    await tester.longPress(_glyphIn(AppGlyphs.profiles));
    await tester.pumpAndSettle();
    expect(container.read(currentPageLabelProvider), PageLabel.profiles);
    final profiles = tester.getRect(_glyphIn(AppGlyphs.profiles));
    final rest = tester.getRect(_selection);
    expect(rest.center.dx, closeTo(profiles.center.dx, 1));
    expect(rest.size, selection.size);
  });

  for (final floating in [true, false]) {
    testWidgets('a phone page shows its primary action in its bar above a '
        '${floating ? 'floating' : 'fixed'} navigation bar', (tester) async {
      final container = await _pumpHome(tester);
      container
          .read(appSettingProvider.notifier)
          .update((state) => state.copyWith(floatingNavigationBar: floating));
      container
          .read(currentPageLabelProvider.notifier)
          .toPage(PageLabel.profiles);
      await tester.pumpAndSettle();

      final action = find.byWidgetPredicate(
        (widget) =>
            widget is AppBarActionButton && widget.data.tooltip == _addLabel,
      );
      expect(action, findsOneWidget);
      expect(
        find.ancestor(of: action, matching: find.byType(AppBar)),
        findsOneWidget,
      );
      expect(tester.takeException(), isNull);
    });
  }

  testWidgets('four destinations keep to their width, and five fill the row '
      'up to the widest iPhone and center past it', (tester) async {
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);

    Future<Rect> pumpBar(double width, int count) async {
      tester.view.physicalSize = Size(width, 800);
      await _pumpDock(tester, [
        for (var index = 0; index < count; index++) '$index',
      ]);
      return tester.getRect(find.byType(PlainDockBar));
    }

    final four = await pumpBar(560, 4);
    expect(four.center.dx, 280);
    expect(four.width, 360);
    for (final width in [402.0, 440.0]) {
      final five = await pumpBar(width, 5);
      expect(five.left, 21);
      expect(five.right, width - 21);
    }
    for (final width in [441.0, 500.0, 600.0]) {
      final five = await pumpBar(width, 5);
      expect(five.width, 398);
      expect(five.center.dx, width / 2);
    }
  });
}
