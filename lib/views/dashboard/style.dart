import 'package:season_cat/common/common.dart';
import 'package:season_cat/ui/ui.dart';
import 'package:intl/intl.dart' show NumberFormat;
import 'package:flutter/widgets.dart';

class DashboardColors {
  const DashboardColors._({
    required this.page,
    required this.card,
    required this.tone,
    required this.tone2,
    required this.track,
    required this.thumb,
    required this.series2,
    required this.ok,
    required this.okFill,
    required this.onOkFill,
    required this.warn,
    required this.warnFill,
    required this.onWarnFill,
  });

  factory DashboardColors.of(BuildContext context) {
    final colorScheme = context.colorScheme;
    final card = SurfaceLevel.card.colorOf(colorScheme);
    return DashboardColors._(
      page: SurfaceLevel.page.colorOf(colorScheme),
      card: card,
      tone: colorScheme.neu.recess,
      tone2: Color.alphaBlend(
        colorScheme.onSurface.withValues(alpha: 0.04),
        colorScheme.neu.recess,
      ),
      track: colorScheme.surfaceContainerHighest,
      thumb: colorScheme.outline,
      series2: Color.alphaBlend(
        colorScheme.primary.withValues(alpha: 0.45),
        card,
      ),
      ok: colorScheme.success,
      okFill: colorScheme.successFill,
      onOkFill: colorScheme.onSuccessFill,
      warn: colorScheme.warning,
      warnFill: colorScheme.warningFill,
      onWarnFill: colorScheme.onWarningFill,
    );
  }

  final Color page;
  final Color card;

  final Color tone;

  final Color tone2;
  final Color track;
  final Color thumb;
  final Color series2;
  final Color ok;
  final Color okFill;
  final Color onOkFill;
  final Color warn;
  final Color warnFill;
  final Color onWarnFill;
}

abstract final class DashboardShadows {
  /// A card raised out of the soft base it shares a color with.
  static List<BoxShadow> e1(BuildContext context) =>
      context.colorScheme.neuRaised(NeuDepth.card + 1);

  /// A card lifted off the grid while it is dragged.
  static List<BoxShadow> e2(BuildContext context) =>
      context.colorScheme.neuRaised(NeuDepth.floating + 4);

  /// A small mark, the exit flag, raised just off what it sits on.
  static List<BoxShadow> mark(BuildContext context) =>
      context.colorScheme.neuRaised(NeuDepth.small / 2);
}

/// Off the [AppCorner] scale: a dashboard card is taller than any other
/// surface in the app and keeps a larger corner than a sheet.
abstract final class DashboardCorner {
  static const desktopCard = 32.0;
  static const mobileCard = 34.0;
  static const block = 20.0;
  static const mobileBlock = 22.0;
  static const tab = 16.0;
  static const tableHeader = 12.0;
  static const badge = 14.0;
}

/// What the app's large cards, the dashboard's, the usage summary and the
/// requests detail pane, pad their content by: a phone's and a desktop's.
abstract final class LargeCardInsets {
  static const narrow = EdgeInsets.symmetric(horizontal: 20, vertical: 18);
  static const wide = EdgeInsets.symmetric(horizontal: 22, vertical: 20);
}

final _groupedFormat = NumberFormat.decimalPattern('en');

/// Grouped digits, as the design shows them, until they outgrow a third of a
/// phone's width.
String dashboardCount(int count) =>
    count < 100000 ? _groupedFormat.format(count) : count.compact;

String dashboardTraffic(num bytes) {
  final show = bytes.traffic;
  return '${show.value} ${show.unit}';
}

/// The dashboard's text roles; every figure reads in tabular digits.
abstract final class DashboardText {
  static TextStyle cardTitle(BuildContext context) => AppTextStyle.footnote
      .of(context, emphasized: true)
      .copyWith(color: context.colorScheme.onSurfaceVariant);

  static TextStyle mobileCardTitle(BuildContext context) =>
      AppTextStyle.subheadline.of(context, emphasized: true);

  static TextStyle label(BuildContext context, {Color? color}) => AppTextStyle
      .caption1
      .of(context)
      .toTabular
      .copyWith(color: color ?? context.colorScheme.onSurfaceVariant);

  static TextStyle figure(
    BuildContext context,
    AppTextStyle style, {
    Color? color,
  }) => style
      .of(context, emphasized: true)
      .toTabular
      .copyWith(color: color, letterSpacing: -0.02 * style.size);

  static TextStyle unit(
    BuildContext context, [
    AppTextStyle style = AppTextStyle.subheadline,
  ]) => style
      .of(context, emphasized: true)
      .copyWith(color: context.colorScheme.onSurfaceVariant);

  static TextStyle rowTitle(BuildContext context) =>
      AppTextStyle.subheadline.of(context, emphasized: true);
}
