import 'dart:math' as math;

import 'package:flutter/widgets.dart';
import 'package:prism_ui/color.dart';
import 'package:prism_ui/theme_data.dart';

/// Soft UI: one base color for the page and everything on it, raised parts
/// lit from the top left and shaded to the bottom right, held or recessed
/// parts sunk into the base.
@immutable
class NeuColors {
  const NeuColors({
    required this.base,
    required this.highlight,
    required this.shade,
    required this.recess,
  });

  factory NeuColors._of(ColorScheme colorScheme) {
    final dark = colorScheme.brightness == Brightness.dark;
    final base = dark
        ? colorScheme.surfaceContainerHigh
        : colorScheme.surfaceContainer;
    return NeuColors(
      base: base,
      highlight: dark ? const Color(0x14FFFFFF) : const Color(0xE6FFFFFF),
      shade: dark
          ? const Color(0x9E000000)
          : base.shiftTone(-20).withValues(alpha: 0.7),
      recess: dark
          ? colorScheme.surfaceContainer
          : colorScheme.surfaceContainerHigh,
    );
  }

  static final _cache = Expando<NeuColors>('neu');

  static NeuColors of(ColorScheme colorScheme) =>
      _cache[colorScheme] ??= NeuColors._of(colorScheme);

  /// The page and every raised part on it.
  final Color base;

  /// Thrown up and left by a raised part.
  final Color highlight;

  /// Thrown down and right by a raised part.
  final Color shade;

  /// What a recessed part is filled with, a step into the base.
  final Color recess;

  @override
  bool operator ==(Object other) =>
      other is NeuColors &&
      other.base == base &&
      other.highlight == highlight &&
      other.shade == shade &&
      other.recess == recess;

  @override
  int get hashCode => Object.hash(base, highlight, shade, recess);
}

/// How far parts stand out of the base.
abstract final class NeuDepth {
  static const double card = 5;
  static const double row = 4;
  static const double control = 3;
  static const double small = 2;
  static const double floating = 8;
}

extension NeuColorScheme on ColorScheme {
  NeuColors get neu => NeuColors.of(this);

  /// The pair of shadows that raise a part [depth] out of the base.
  List<BoxShadow> neuRaised([double depth = NeuDepth.card]) {
    final colors = neu;
    return [
      BoxShadow(
        color: colors.highlight,
        offset: Offset(-depth, -depth),
        blurRadius: depth * 2,
      ),
      BoxShadow(
        color: colors.shade,
        offset: Offset(depth, depth),
        blurRadius: depth * 2,
      ),
    ];
  }

  /// The shadows of a menu, banner or sheet floating over the base, shown at
  /// [share] of their strength.
  List<BoxShadow> neuFloating([double share = 1]) => [
    for (final shadow in neuRaised(NeuDepth.floating))
      BoxShadow(
        color: shadow.color.withValues(alpha: shadow.color.a * share),
        offset: shadow.offset,
        blurRadius: shadow.blurRadius,
      ),
  ];
}

/// Paints the raised and recessed shadows of a soft part on a canvas, for
/// render objects that draw their own fill.
abstract final class NeuPainter {
  static Paint _blurred(Color color, double depth, double strength) {
    return BoxShadow(
      color: color.withValues(alpha: color.a * strength),
      blurRadius: depth * 2,
    ).toPaint();
  }

  /// Shadows under [rect]'s outline; [joinsAbove] and [joinsBelow] leave
  /// the edge shared with a neighbour bare, so stacked rows read as one part.
  static void raised(
    Canvas canvas,
    Rect rect,
    Path Function(Rect rect) outline,
    NeuColors colors,
    double depth, {
    double strength = 1,
    bool joinsAbove = false,
    bool joinsBelow = false,
  }) {
    if (strength <= 0 || depth <= 0) {
      return;
    }
    final reach = depth * 6;
    final source = Rect.fromLTRB(
      rect.left,
      joinsAbove ? rect.top - reach : rect.top,
      rect.right,
      joinsBelow ? rect.bottom + reach : rect.bottom,
    );
    final path = outline(source);
    final clips = joinsAbove || joinsBelow;
    if (clips) {
      canvas
        ..save()
        ..clipRect(
          Rect.fromLTRB(
            rect.left - reach,
            joinsAbove ? rect.top : rect.top - reach,
            rect.right + reach,
            joinsBelow ? rect.bottom : rect.bottom + reach,
          ),
        );
    }
    canvas
      ..drawPath(
        path.shift(Offset(-depth, -depth)),
        _blurred(colors.highlight, depth, strength),
      )
      ..drawPath(
        path.shift(Offset(depth, depth)),
        _blurred(colors.shade, depth, strength),
      );
    if (clips) {
      canvas.restore();
    }
  }

  /// Shadows inside [path], dark along the top left and light along the
  /// bottom right, as if the part were pressed into the base.
  static void inset(
    Canvas canvas,
    Rect rect,
    Path path,
    NeuColors colors,
    double depth, {
    double strength = 1,
  }) {
    if (strength <= 0 || depth <= 0) {
      return;
    }
    final ring = Path()
      ..fillType = PathFillType.evenOdd
      ..addRect(rect.inflate(depth * 4))
      ..addPath(path, Offset.zero);
    canvas
      ..save()
      ..clipPath(path)
      ..drawPath(
        ring.shift(Offset(depth, depth)),
        _blurred(colors.shade, depth, strength),
      )
      ..drawPath(
        ring.shift(Offset(-depth, -depth)),
        _blurred(colors.highlight, depth, strength),
      )
      ..restore();
  }
}

/// A recessed fill in [shape]: a [color] sunk [depth] into the base.
@immutable
class NeuInsetDecoration extends Decoration {
  const NeuInsetDecoration({
    required this.shape,
    required this.color,
    required this.colors,
    this.depth = NeuDepth.control,
    this.strength = 1,
  });

  final ShapeBorder shape;
  final Color color;
  final NeuColors colors;
  final double depth;

  /// How far the recess shows, from 0 for a flat fill to 1.
  final double strength;

  @override
  Path getClipPath(Rect rect, TextDirection textDirection) =>
      shape.getOuterPath(rect, textDirection: textDirection);

  @override
  bool hitTest(Size size, Offset position, {TextDirection? textDirection}) {
    final path = shape.getOuterPath(
      Offset.zero & size,
      textDirection: textDirection,
    );
    return path.contains(position);
  }

  @override
  BoxPainter createBoxPainter([VoidCallback? onChanged]) =>
      _NeuInsetPainter(this);

  @override
  bool operator ==(Object other) =>
      other is NeuInsetDecoration &&
      other.shape == shape &&
      other.color == color &&
      other.colors == colors &&
      other.depth == depth &&
      other.strength == strength;

  @override
  int get hashCode => Object.hash(shape, color, colors, depth, strength);
}

class _NeuInsetPainter extends BoxPainter {
  _NeuInsetPainter(this._decoration);

  final NeuInsetDecoration _decoration;

  @override
  void paint(Canvas canvas, Offset offset, ImageConfiguration configuration) {
    final size = configuration.size;
    if (size == null || size.isEmpty) {
      return;
    }
    final rect = offset & size;
    final decoration = _decoration;
    final path = decoration.shape.getOuterPath(
      rect,
      textDirection: configuration.textDirection,
    );
    if (decoration.color.a > 0) {
      canvas.drawPath(path, Paint()..color = decoration.color);
    }
    NeuPainter.inset(
      canvas,
      rect,
      path,
      decoration.colors,
      math.min(decoration.depth, size.shortestSide / 4),
      strength: decoration.strength,
    );
  }
}
