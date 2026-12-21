import 'dart:async';
import 'dart:math' as math;
import 'dart:typed_data';

import 'package:season_cat/common/common.dart';
import 'package:season_cat/enum/enum.dart';
import 'package:season_cat/features/features.dart';
import 'package:season_cat/features/ip_quality/labels.dart';
import 'package:season_cat/models/models.dart';
import 'package:season_cat/providers/providers.dart';
import 'package:season_cat/ui/icons/icons.dart';
import 'package:season_cat/views/dashboard/layout.dart';
import 'package:season_cat/views/dashboard/style.dart';
import 'package:season_cat/widgets/widgets.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_svg/flutter_svg.dart';
import 'package:vector_graphics/vector_graphics_compat.dart'
    show RenderingStrategy;

import 'card.dart';
import 'exit_flag_globe.dart';

const _ipChipGap = 4.0;

const _flagMask =
    '<mask id="a"><circle cx="256" cy="256" r="256" fill="#fff"/></mask>'
    '<g mask="url(#a)">';
const _flagClip =
    '<clipPath id="a"><circle cx="256" cy="256" r="256"/></clipPath>'
    '<g clip-path="url(#a)">';

double outboundExitHeight(
  BuildContext context, {
  required AppTextStyle ip,
  required double badgeSize,
  required bool large,
}) =>
    _addressLineHeight(context, ip: ip, badgeSize: badgeSize) +
    _ipChipGap +
    _chipLineHeight(large);

// The flag and the address share one line, centred on each other.
double _addressLineHeight(
  BuildContext context, {
  required AppTextStyle ip,
  required double badgeSize,
}) => math.max(ip.leading * DashboardDensityScope.scaleOf(context), badgeSize);

// The country's code and the address's chips share one line too.
double _chipLineHeight(bool large) =>
    math.max(_chipHeight(large), _codeChipHeight(large));

// The text of every chip under the address, the country's code with them.
AppTextStyle _chipText({required bool large}) =>
    large ? AppTextStyle.footnote : AppTextStyle.caption1;

sealed class ExitFlag {
  const ExitFlag();
}

class AwaitedFlag extends ExitFlag {
  const AwaitedFlag();
}

class CountryFlag extends ExitFlag {
  CountryFlag(String code) : code = code.toLowerCase();

  final String code;
}

class UnknownFlag extends ExitFlag {
  const UnknownFlag();
}

class OutboundExitRow extends StatelessWidget {
  const OutboundExitRow({
    super.key,
    required this.info,
    required this.flag,
    required this.failed,
    required this.loading,
    required this.checking,
    required this.onRefresh,
    required this.quality,
    required this.active,
    required this.badgeSize,
    required this.ipStyle,
    required this.large,
  });

  final IpInfo? info;
  final ExitFlag flag;
  final bool failed;
  final bool loading;
  final bool checking;
  final VoidCallback onRefresh;
  final IpQuality? quality;
  final bool active;
  final double badgeSize;
  final AppTextStyle ipStyle;
  final bool large;

  @override
  Widget build(BuildContext context) {
    final colorScheme = context.colorScheme;
    final style = DashboardText.figure(
      context,
      ipStyle,
      color: active ? colorScheme.onSurface : colorScheme.onSurfaceVariant,
    ).copyWith(letterSpacing: 0);
    final info = this.info;
    final appLocalizations = context.appLocalizations;
    final Widget ip = info != null
        ? Tooltip(
            message: appLocalizations.details(appLocalizations.outboundIp),
            child: FocusRing(
              shape: AppShape.xs,
              standsOff: true,
              child: PressRegion(
                onTap: () => showIpQualitySheet(context, ip: info.ip),
                shape: AppShape.xs,
                overlay: PressRegion.focusOverlay,
                child: _IpText(ip: info.ip, style: style),
              ),
            ),
          )
        : failed
        ? Text(
            appLocalizations.serviceFailed,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: style.copyWith(color: colorScheme.error),
          )
        : SkeletonText(width: 140, style: style);
    final addressLine = _addressLineHeight(
      context,
      ip: ipStyle,
      badgeSize: badgeSize,
    );
    final chipLine = _chipLineHeight(large);
    return Row(
      spacing: 12,
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Column(
          mainAxisSize: MainAxisSize.min,
          spacing: _ipChipGap,
          children: [
            SizedBox(
              height: addressLine,
              child: Center(
                child: _CountryBadge(
                  flag: flag,
                  size: badgeSize,
                  active: active,
                  checking: checking,
                  onRefresh: onRefresh,
                ),
              ),
            ),
            SizedBox(
              height: chipLine,
              child: Center(child: _CountryCode(flag: flag, large: large)),
            ),
          ],
        ),
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            spacing: _ipChipGap,
            children: [
              SizedBox(
                height: addressLine,
                child: Align(
                  alignment: AlignmentDirectional.centerStart,
                  child: ip,
                ),
              ),
              SizedBox(
                height: chipLine,
                child: Align(
                  alignment: AlignmentDirectional.centerStart,
                  child: failed
                      ? Text(
                          appLocalizations.tapIconToRetry,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: DashboardText.label(context),
                        )
                      : _IpChips(
                          quality: quality,
                          loading: loading,
                          large: large,
                        ),
                ),
              ),
            ],
          ),
        ),
      ],
    );
  }
}

class _IpText extends ConsumerWidget {
  const _IpText({required this.ip, required this.style});

  final String ip;
  final TextStyle style;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final hideIp = ref.watch(
      appSettingProvider.select((state) => state.hideIp),
    );
    return DashboardFitText(hideIp ? IpQualityText.mask : ip, style: style);
  }
}

double _chipHeight(bool large) => large ? 28 : 24;

class _IpChips extends StatelessWidget {
  const _IpChips({
    required this.quality,
    required this.loading,
    required this.large,
  });

  final IpQuality? quality;
  final bool loading;
  final bool large;

  @override
  Widget build(BuildContext context) {
    final height = _chipHeight(large);
    return SizedBox(
      height: height,
      child: FittedBox(
        fit: BoxFit.scaleDown,
        alignment: AlignmentDirectional.centerStart,
        child: Row(
          spacing: 6,
          children: switch (quality) {
            final quality? => [
              Semantics(
                label: quality.type.label(context),
                excludeSemantics: true,
                child: DashboardChip(
                  label: quality.type.shortLabel(context),
                  large: large,
                  text: _chipText(large: large),
                ),
              ),
              if (quality.level case final level?)
                _QualityChip(level: level, large: large),
            ],
            null when loading => [
              for (var i = 0; i < 2; i++)
                SkeletonPill(width: 48, height: height),
            ],
            null => [
              DashboardChip(
                label: context.appLocalizations.ipTypeUnknown,
                large: large,
                text: _chipText(large: large),
              ),
            ],
          },
        ),
      ),
    );
  }
}

class _QualityChip extends StatelessWidget {
  const _QualityChip({required this.level, required this.large});

  final IpQualityLevel level;
  final bool large;

  @override
  Widget build(BuildContext context) {
    return Semantics(
      label: '${context.appLocalizations.ipQuality} ${level.label(context)}',
      excludeSemantics: true,
      child: DashboardChip(
        label: level.shortLabel(context),
        tone: switch (level) {
          IpQualityLevel.good => DashboardChipTone.ok,
          IpQualityLevel.normal => DashboardChipTone.warn,
          IpQualityLevel.risky => DashboardChipTone.error,
        },
        large: large,
        text: _chipText(large: large),
      ),
    );
  }
}

sealed class _Change {
  const _Change(this.to);

  final String to;
}

class _Drawing extends _Change {
  const _Drawing(super.to);
}

class _Preparing extends _Change {
  const _Preparing(super.to, this.globe);

  final Future<FlagGlobe?> globe;
}

class _Turning extends _Change {
  const _Turning(super.to, this.globe);

  final FlagGlobe globe;
}

class _CountryBadge extends StatefulWidget {
  const _CountryBadge({
    required this.flag,
    required this.size,
    required this.active,
    required this.checking,
    required this.onRefresh,
  });

  final ExitFlag flag;
  final double size;
  final bool active;
  final bool checking;
  final VoidCallback onRefresh;

  @override
  State<_CountryBadge> createState() => _CountryBadgeState();
}

class _CountryBadgeState extends State<_CountryBadge>
    with SingleTickerProviderStateMixin {
  // Above zero, or the incoming flag is not painted and so not rasterized.
  static const _primed = AlwaysStoppedAnimation(1 / 255);

  var _hovered = false;
  var _focused = false;
  late final AnimationController _swap =
      AnimationController(vsync: this, duration: GlobeMotion.duration)
        ..addStatusListener((status) {
          if (status.isCompleted) {
            setState(_land);
          }
        });
  String? _shown;
  _Change? _change;
  var _drawn = false;

  @override
  void initState() {
    super.initState();
    if (widget.flag case CountryFlag(:final code)) {
      _shown = code;
    }
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (context.disableAnimations && _change is _Turning) {
      _land();
    }
  }

  @override
  void didUpdateWidget(_CountryBadge oldWidget) {
    super.didUpdateWidget(oldWidget);
    // A turn under way runs out first, or its half turned flag would jump.
    switch (widget.flag) {
      case AwaitedFlag():
        if (_change is! _Turning) {
          _change = null;
        }
      case UnknownFlag():
        _swap.reset();
        _dropChange();
        _shown = null;
        _drawn = false;
      case CountryFlag(:final code):
        if (_change is! _Turning) {
          _take(code);
        }
    }
  }

  void _take(String code) {
    if (code == _shown) {
      _change = null;
    } else if (_shown == null || !_drawn) {
      _shown = code;
      _change = null;
      _drawn = false;
    } else if (code != _change?.to) {
      _change = _Drawing(code);
    }
  }

  void _dropChange() {
    if (_change case _Turning(:final globe)) {
      globe.dispose();
    }
    _change = null;
  }

  void _land() {
    _shown = _change?.to;
    _dropChange();
    _swap.reset();
    if (widget.flag case CountryFlag(:final code)) {
      _take(code);
    }
  }

  @override
  void dispose() {
    _dropChange();
    _swap.dispose();
    super.dispose();
  }

  void _onReady(String code) {
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted) {
        return;
      }
      if (code == _shown) {
        _drawn = true;
      } else if (_change case _Drawing(:final to) when to == code) {
        if (context.disableAnimations) {
          setState(_land);
        } else {
          unawaited(_turnTo(code));
        }
      }
    });
  }

  Future<void> _turnTo(String code) async {
    final preparing = _Preparing(
      code,
      FlagGlobe.load(
        bundle: DefaultAssetBundle.of(context),
        from: _shown!,
        to: code,
        pixels: (widget.size * MediaQuery.devicePixelRatioOf(context) * 2)
            .ceil(),
      ),
    );
    _change = preparing;
    final globe = await preparing.globe;
    if (!mounted || !identical(_change, preparing)) {
      globe?.dispose();
      return;
    }
    if (globe == null || context.disableAnimations) {
      globe?.dispose();
      setState(_land);
      return;
    }
    final turning = _Turning(code, globe);
    setState(() => _change = turning);
    // One still frame first: it compiles the pipeline and uploads the flags.
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (identical(_change, turning)) {
        _swap.forward(from: 0);
      }
    });
  }

  Widget _buildFlag(String code, Widget fallback) {
    final incoming = code == _change?.to;
    final opacity = _change is _Turning
        ? kAlwaysDismissedAnimation
        : incoming
        ? _primed
        : kAlwaysCompleteAnimation;
    return ExcludeSemantics(
      key: ValueKey(code),
      excluding: incoming,
      child: FadeTransition(
        opacity: opacity,
        alwaysIncludeSemantics: !incoming,
        child: _CircleFlag(
          code: code,
          size: widget.size,
          fallback: fallback,
          placeholder: !incoming,
          onReady: () => _onReady(code),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final colorScheme = context.colorScheme;
    final foreground = widget.active
        ? colorScheme.onSurface
        : colorScheme.onSurfaceVariant;
    final enabled = !widget.checking;
    final size = widget.size;
    final flag = widget.flag;
    final skeleton = flag is AwaitedFlag && (_shown == null || !_drawn);
    final tooltip = context.appLocalizations.retry;
    final unknown = _UnknownCountry(size: size, color: foreground);
    // ActivityIndicator's 4 wide ring fills 20/24 of it; the 2 clears the flag.
    final ringSize = (size / 2 + 2 + 4) * 2 * 24 / 20;
    return Tooltip(
      message: tooltip,
      child: Semantics(
        button: true,
        enabled: enabled,
        label: tooltip,
        child: PressRegion(
          onTap: enabled ? widget.onRefresh : null,
          onHover: (value) => setState(() => _hovered = value),
          onFocusChange: (value) => setState(() => _focused = value),
          child: ElasticPress(
            enabled: enabled,
            child: DecoratedBox(
              position: DecorationPosition.foreground,
              decoration: ShapeDecoration(
                color: foreground.withValues(
                  alpha: enabled && _hovered ? 0.08 : 0,
                ),
                shape: AppShape.circle.copyWith(
                  side: _focused ? focusRingSide(colorScheme) : BorderSide.none,
                ),
              ),
              child: Stack(
                clipBehavior: Clip.none,
                children: [
                  if (flag is UnknownFlag)
                    unknown
                  else if (skeleton)
                    SkeletonPill(width: size, height: size)
                  else
                    SizedBox.square(
                      dimension: size,
                      child: Stack(
                        clipBehavior: Clip.none,
                        children: [
                          if (_change?.to case final code?)
                            _buildFlag(code, unknown),
                          if (_shown case final code?)
                            _buildFlag(code, unknown),
                          if (_change case _Turning(:final globe))
                            Positioned.fill(
                              key: const ValueKey(FlagGlobe),
                              child: RepaintBoundary(
                                child: CustomPaint(
                                  painter: FlagGlobePainter(
                                    globe: globe,
                                    progress: _swap,
                                    shadows: const [],
                                    devicePixelRatio:
                                        MediaQuery.devicePixelRatioOf(context),
                                  ),
                                ),
                              ),
                            ),
                        ],
                      ),
                    ),
                  Positioned.fill(
                    child: OverflowBox(
                      maxWidth: ringSize,
                      maxHeight: ringSize,
                      child: FadeBox(
                        child: widget.checking && !skeleton
                            ? ActivityIndicator(size: ringSize)
                            : const SizedBox.shrink(),
                      ),
                    ),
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

class _CircleFlag extends StatelessWidget {
  const _CircleFlag({
    required this.code,
    required this.size,
    required this.fallback,
    required this.placeholder,
    required this.onReady,
  });

  final String code;
  final double size;
  final Widget fallback;
  final bool placeholder;
  final VoidCallback onReady;

  @override
  Widget build(BuildContext context) {
    // Only the package's assets are used: its widget cannot rasterize, so the
    // SVG mask would cost two offscreen layers on every frame.
    return SvgPicture(
      _CircleFlagLoader(code),
      width: size,
      height: size,
      renderingStrategy: RenderingStrategy.raster,
      semanticsLabel: code.toUpperCase(),
      placeholderBuilder: (_) => placeholder
          ? SkeletonPill(width: size, height: size)
          : SizedBox.square(dimension: size),
      // The round flag itself fills the circle edge to edge: no disc, ring or
      // shadow behind it.
      imageBuilder: (_, flag) {
        onReady();
        return SizedBox.square(dimension: size, child: flag);
      },
      errorBuilder: (_, _, _) {
        onReady();
        return fallback;
      },
    );
  }
}

double _codeChipHeight(bool large) => large ? 24 : 20;

/// The country's code under its flag, as the data spells it.
class _CountryCode extends StatelessWidget {
  const _CountryCode({required this.flag, required this.large});

  final ExitFlag flag;
  final bool large;

  @override
  Widget build(BuildContext context) {
    final height = _codeChipHeight(large);
    final text = _chipText(large: large);
    return switch (flag) {
      AwaitedFlag() => SkeletonPill(width: 28, height: height),
      CountryFlag(:final code) => ExcludeSemantics(
        child: Container(
          height: height,
          constraints: BoxConstraints(minWidth: height),
          padding: const EdgeInsets.symmetric(horizontal: 7),
          alignment: Alignment.center,
          decoration: ShapeDecoration(
            color: DashboardColors.of(context).tone,
            shape: AppShape.full,
          ),
          child: Text(
            code.toUpperCase(),
            maxLines: 1,
            style: text
                .of(context, emphasized: true)
                .toTabular
                .copyWith(color: context.colorScheme.onSurfaceVariant),
          ),
        ),
      ),
      UnknownFlag() => SizedBox(height: height),
    };
  }
}

// vector_graphics drops a mask's alpha, which leaves the round flag's rim jagged.
class _CircleFlagLoader extends SvgAssetLoader {
  const _CircleFlagLoader(String code)
    : super('assets/svg/$code.svg', packageName: 'circle_flags');

  @override
  String provideSvg(ByteData? message) =>
      super.provideSvg(message).replaceFirst(_flagMask, _flagClip);
}

class _UnknownCountry extends StatelessWidget {
  const _UnknownCountry({required this.size, required this.color});

  final double size;
  final Color color;

  @override
  Widget build(BuildContext context) {
    return DecoratedBox(
      decoration: ShapeDecoration(
        color: DashboardColors.of(context).tone2,
        shape: AppShape.circle,
      ),
      child: SizedBox.square(
        dimension: size,
        child: Center(
          child: GlyphIcon(AppGlyphs.proxies, size: size * 0.42, color: color),
        ),
      ),
    );
  }
}
