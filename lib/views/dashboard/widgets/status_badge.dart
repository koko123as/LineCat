import 'package:season_cat/widgets/widgets.dart';
import 'package:flutter/widgets.dart';
import 'package:prism_ui/prism_ui.dart';

ButtonStyle statusBadgeStyle(
  BuildContext context, {
  Color? background,
  Color? foreground,
  required double glyphSize,
}) {
  final scheme = context.colorScheme;
  return ButtonStyle.from(
    iconSize: glyphSize,
    padding: EdgeInsets.zero,
    pressLook: PressLook.none,
    foregroundColor: background == null ? scheme.onSurface : foreground,
    backgroundColor: background ?? context.raisedSurfaceLevel.colorOf(scheme),
  );
}
