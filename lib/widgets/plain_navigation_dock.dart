import 'dart:math' as math;

import 'package:flutter/widgets.dart';
import 'package:prism_ui/icons/icons.dart';
import 'package:prism_ui/prism_ui.dart';

const double _barPadding = 4;
const double _edgeMargin = 21;
const double _topRoom = 8;
const double _maxItemExtent = 86;
const _fullWidthCount = 5;
const double _widestPhone = 440;
const double _iconSize = 28;
const double _labelGap = 1;
const double _labelInset = 2;
const double _labelSize = 10;
const double _labelLeading = 12;
const double _contentLift = 1;
const Duration _travel = Duration(milliseconds: 260);

/// The floating bottom bar: the same size, shape and inset as
/// [NavigationDock], drawn flat with no shadow, and switched by a plain tap.
/// Its selection only slides to the destination tapped; it neither lifts,
/// stretches nor follows a drag.
class PlainNavigationDock extends StatelessWidget {
  const PlainNavigationDock({
    super.key,
    required this.destinations,
    required this.selectedIndex,
    required this.onSelected,
  });

  final List<NavigationDockDestination> destinations;
  final int selectedIndex;
  final ValueChanged<int> onSelected;

  @override
  Widget build(BuildContext context) {
    final height = NavigationDock.heightOf(context);
    final bottom = NavigationDock.insetOf(context) - height;
    final maxWidth = destinations.length >= _fullWidthCount
        ? _widestPhone - _edgeMargin * 2
        : destinations.length * _maxItemExtent + _barPadding * 4;
    return SizedBox(
      width: double.infinity,
      height: _topRoom + height + bottom,
      child: Padding(
        padding: EdgeInsets.fromLTRB(
          _edgeMargin,
          _topRoom,
          _edgeMargin,
          bottom,
        ),
        child: Center(
          child: ConstrainedBox(
            constraints: BoxConstraints(maxWidth: maxWidth),
            child: SizedBox(
              height: height,
              child: PlainDockBar(
                destinations: destinations,
                selectedIndex: selectedIndex,
                onSelected: onSelected,
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// The pill of [PlainNavigationDock], its destinations in equal cells.
class PlainDockBar extends StatelessWidget {
  const PlainDockBar({
    super.key,
    required this.destinations,
    required this.selectedIndex,
    required this.onSelected,
  });

  final List<NavigationDockDestination> destinations;
  final int selectedIndex;
  final ValueChanged<int> onSelected;

  @override
  Widget build(BuildContext context) {
    final colorScheme = context.colorScheme;
    final floating = SurfaceLevel.floatingOf(colorScheme);
    final labelStyle = AppTextStyle.custom(
      context,
      size: _labelSize,
      leading: _labelLeading,
      weight: FontWeight.w500,
    );
    final count = destinations.length;
    final selected = count == 0 ? 0 : selectedIndex.clamp(0, count - 1);
    return Surface(
      color: floating.colorOf(colorScheme),
      shape: AppShape.full,
      child: Padding(
        padding: const EdgeInsets.all(_barPadding),
        child: LayoutBuilder(
          builder: (context, constraints) {
            final cell = count == 0
                ? 0.0
                : math.max(constraints.maxWidth / count, 0.0);
            return Stack(
              children: [
                if (count > 0)
                  AnimatedPositionedDirectional(
                    key: const ValueKey('plain-dock-selection'),
                    duration: _travel,
                    curve: Curves.easeOutCubic,
                    start: cell * selected,
                    top: 0,
                    bottom: 0,
                    width: cell,
                    child: DecoratedBox(
                      decoration: ShapeDecoration(
                        color: floating.next.colorOf(colorScheme),
                        shape: AppShape.full,
                      ),
                    ),
                  ),
                Row(
                  children: [
                    for (final (index, destination) in destinations.indexed)
                      SizedBox(
                        width: cell,
                        child: _PlainDockItem(
                          destination: destination,
                          selected: index == selected,
                          labelStyle: labelStyle,
                          onTap: () {
                            if (index != selectedIndex) {
                              onSelected(index);
                            }
                          },
                        ),
                      ),
                  ],
                ),
              ],
            );
          },
        ),
      ),
    );
  }
}

class _PlainDockItem extends StatefulWidget {
  const _PlainDockItem({
    required this.destination,
    required this.selected,
    required this.labelStyle,
    required this.onTap,
  });

  final NavigationDockDestination destination;
  final bool selected;
  final TextStyle labelStyle;
  final VoidCallback onTap;

  @override
  State<_PlainDockItem> createState() => _PlainDockItemState();
}

class _PlainDockItemState extends State<_PlainDockItem> {
  late final Map<Type, Action<Intent>> _actions = {
    ActivateIntent: CallbackAction<ActivateIntent>(
      onInvoke: (_) {
        widget.onTap();
        return null;
      },
    ),
  };
  bool _focused = false;

  @override
  Widget build(BuildContext context) {
    final colorScheme = context.colorScheme;
    final color = widget.selected
        ? colorScheme.primary
        : colorScheme.onSurfaceVariant;
    return FocusableActionDetector(
      actions: _actions,
      mouseCursor: SystemMouseCursors.click,
      onShowFocusHighlight: (value) => setState(() => _focused = value),
      child: Semantics(
        container: true,
        button: true,
        selected: widget.selected,
        label: widget.destination.label,
        excludeSemantics: true,
        onTap: widget.onTap,
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          onTap: widget.onTap,
          child: DecoratedBox(
            decoration: ShapeDecoration(
              color: _focused
                  ? colorScheme.onSurface.withValues(alpha: 0.1)
                  : const Color(0x00000000),
              shape: AppShape.full.copyWith(
                side: _focused ? focusRingSide(colorScheme) : BorderSide.none,
              ),
            ),
            child: Padding(
              padding: const EdgeInsets.fromLTRB(
                _labelInset,
                0,
                _labelInset,
                _contentLift,
              ),
              child: Column(
                mainAxisAlignment: MainAxisAlignment.center,
                children: [
                  GlyphIcon(
                    widget.destination.glyph,
                    size: _iconSize,
                    color: color,
                    fill: 1,
                  ),
                  const SizedBox(height: _labelGap),
                  Text(
                    widget.destination.label,
                    maxLines: 1,
                    softWrap: false,
                    overflow: TextOverflow.ellipsis,
                    style: widget.labelStyle.copyWith(color: color),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}
