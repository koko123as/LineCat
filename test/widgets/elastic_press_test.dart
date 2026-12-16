import 'dart:math' as math;
import 'dart:typed_data';

import 'package:season_cat/ui/icons/icons.dart';
import 'package:season_cat/widgets/widgets.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';

import '../helpers/test_app.dart';
import '../helpers/host_scaffold.dart';

const _addLabel = 'Add';

// A press only paints, so its swell shows in the paint transform.
Rect _painted(WidgetTester tester, RenderObject box, Rect resting) {
  Matrix4? transform;
  expect(
    box,
    paints..everything((method, arguments) {
      if (method == #transform) {
        transform ??= Matrix4.fromFloat64List(arguments.single as Float64List);
      }
      return true;
    }),
  );
  final local = Offset.zero & resting.size;
  return (transform == null
          ? local
          : MatrixUtils.transformRect(transform!, local))
      .shift(resting.topLeft);
}

void main() {
  testWidgets('a quick tap swells an elastic press all the way', (
    tester,
  ) async {
    await tester.pumpWidget(
      const TestApp(
        child: Center(
          child: ElasticPress(
            child: ColoredBox(
              color: Color(0xFF2196F3),
              child: SizedBox.square(dimension: 40),
            ),
          ),
        ),
      ),
    );
    final press = find.byType(ElasticPress);
    final resting = tester.getRect(press);
    Rect painted() => _painted(tester, tester.renderObject(press), resting);

    final gesture = await tester.startGesture(resting.center);
    await tester.pump(const Duration(milliseconds: 40));
    await gesture.up();
    var swollen = resting.width;
    for (var i = 0; i < 30; i++) {
      await tester.pump(const Duration(milliseconds: 16));
      swollen = math.max(swollen, painted().width);
    }
    expect(swollen, greaterThan(resting.width * 1.24));

    await tester.pumpAndSettle();
    expect(painted(), resting);
  });

  testWidgets('a pointer lifts a tonal button part way, with no state layer', (
    tester,
  ) async {
    await tester.pumpWidget(
      TestApp(
        child: Center(
          child: TonalButtonTheme(
            child: ElasticPress(
              child: IconButton(
                tooltip: _addLabel,
                onPressed: () {},
                icon: const GlyphIcon(AppGlyphs.add),
              ),
            ),
          ),
        ),
      ),
    );
    final press = find.byType(ElasticPress);
    final resting = tester.getRect(press);
    double width() =>
        _painted(tester, tester.renderObject(press), resting).width;
    CardSurface surface() => tester.widget<CardSurface>(
      find.descendant(
        of: find.byType(IconButton),
        matching: find.byType(CardSurface),
      ),
    );
    final fill = surface().fill;
    expect(surface().look, PressLook.none);

    final mouse = await tester.createGesture(kind: PointerDeviceKind.mouse);
    await mouse.addPointer(location: Offset.zero);
    await mouse.moveTo(resting.center);
    await tester.pumpAndSettle();
    final hovered = width();
    expect(hovered, greaterThan(resting.width * 1.05));
    expect(surface().fill, fill);

    await mouse.down(resting.center);
    await tester.pumpAndSettle();
    expect(width(), greaterThan(hovered));
    expect(surface().fill, fill);

    await mouse.up();
    await tester.pumpAndSettle();
    expect(width(), moreOrLessEquals(hovered));

    await mouse.moveTo(Offset.zero);
    await tester.pumpAndSettle();
    expect(width(), resting.width);
    await mouse.removePointer();
  });

  testWidgets('a pointer trembling on the edge of a tonal button keeps it '
      'lifted', (tester) async {
    await tester.pumpWidget(
      TestApp(
        child: Center(
          child: TonalButton(
            size: TonalButtonSize.bar,
            glyph: AppGlyphs.sync,
            label: _addLabel,
            onPressed: () {},
          ),
        ),
      ),
    );
    final press = find.byType(ElasticPress);
    final resting = tester.getRect(press);
    double width() =>
        _painted(tester, tester.renderObject(press), resting).width;
    final inside = resting.centerRight - const Offset(1, 0);
    final outside = resting.centerRight + const Offset(1, 0);

    final mouse = await tester.createGesture(kind: PointerDeviceKind.mouse);
    await mouse.addPointer(location: outside);
    await tester.pumpAndSettle();
    expect(width(), resting.width);

    await mouse.moveTo(inside);
    await tester.pumpAndSettle();
    final hovered = width();
    expect(hovered, greaterThan(resting.width));
    for (var i = 0; i < 7; i++) {
      await mouse.moveTo(i.isEven ? outside : inside);
      await tester.pump(const Duration(milliseconds: 50));
    }
    await tester.pumpAndSettle();
    expect(width(), moreOrLessEquals(hovered));

    await mouse.moveTo(Offset.zero);
    await tester.pumpAndSettle();
    expect(width(), resting.width);
    await mouse.removePointer();
  });

  testWidgets(
    'an elastic button leaves a press to the swell and keeps the icon theme',
    (tester) async {
      await tester.pumpWidget(
        TestApp(
          child: HostScaffold(
            body: IconTheme.merge(
              data: const IconThemeData(fill: 1),
              child: Row(
                children: [
                  ElasticButton(
                    child: IconButton.filled(
                      tooltip: _addLabel,
                      onPressed: () {},
                      icon: const GlyphIcon(AppGlyphs.add),
                    ),
                  ),
                  ElasticButton(
                    child: FilledButton(
                      onPressed: () {},
                      child: const Text(_addLabel),
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      );
      for (final button in [IconButton, FilledButton]) {
        expect(
          tester
              .widget<CardSurface>(
                find.descendant(
                  of: find.byType(button),
                  matching: find.byType(CardSurface),
                ),
              )
              .look,
          PressLook.none,
        );
      }
      expect(
        IconTheme.of(tester.element(find.byType(GlyphIcon).first)).fill,
        1,
      );
    },
  );
}
