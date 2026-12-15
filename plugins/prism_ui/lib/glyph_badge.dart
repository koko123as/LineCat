import 'package:flutter/widgets.dart';
import 'package:prism_ui/color.dart';
import 'package:prism_ui/context.dart';
import 'package:prism_ui/icons/icons.dart';
import 'package:prism_ui/list_leading_space.dart';
import 'package:prism_ui/metrics.dart';
import 'package:prism_ui/neu.dart';
import 'package:prism_ui/shape.dart';

/// A glyph on a rounded plate raised out of the soft base, inked in the
/// tone's color. A badge is given only a [tone]: it reads the colors from the
/// theme itself, and which tone a glyph takes is [ListLeadingStyle]'s to pick.
class GlyphBadge extends StatelessWidget implements ListLeadingSpace {
  const GlyphBadge({super.key, required this.glyph, required this.tone});

  final Glyph glyph;
  final GlyphTone tone;

  @override
  ListLeadingFit leadingFitIn(BuildContext context) =>
      const ListLeadingFit.badge();

  @override
  Widget build(BuildContext context) {
    final colorScheme = context.colorScheme;
    final (ink, _) = colorScheme.glyphFills.of(tone);
    return DecoratedBox(
      decoration: ShapeDecoration(
        color: colorScheme.neu.base,
        shape: AppShape.sm,
        shadows: colorScheme.neuRaised(NeuDepth.small),
      ),
      child: SizedBox.square(
        dimension: listBadgeSize,
        child: Center(
          child: GlyphIcon(
            glyph,
            size: listBadgeGlyphSize,
            color: ink,
            fill: 1,
          ),
        ),
      ),
    );
  }
}
