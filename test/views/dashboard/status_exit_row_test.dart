import 'package:season_cat/core/service_probe.dart' show routedOutbound;
import 'package:season_cat/enum/enum.dart';
import 'package:season_cat/models/models.dart';
import 'package:season_cat/providers/ip_quality.dart';
import 'package:season_cat/providers/outbound_ip.dart';
import 'package:season_cat/providers/providers.dart';
import 'package:season_cat/providers/routed_probe.dart';
import 'package:season_cat/views/dashboard/layout.dart';
import 'package:season_cat/views/dashboard/widgets/status_card.dart';
import 'dart:async';

import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:prism_ui/prism_ui.dart';

import '../../helpers/host_scaffold.dart';
import '../../helpers/test_app.dart';

const _ip = '203.0.113.9';

const _profile = Profile(id: 1, autoUpdateDuration: Duration.zero);

const _residential = IpQuality(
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

Widget _app(
  Future<IpQuality> Function(Ref ref, String ip) quality, {
  DashboardDensity density = DashboardDensity.mobile,
}) {
  return TestApp(
    locale: const Locale('en'),
    overrides: [
      profilesProvider.overrideWithValue(const [_profile]),
      suspendProvider.overrideWithValue(false),
      rootAccessProvider.overrideWith((_) async => false),
      outboundIpProbeProvider.overrideWithBuild(
        (_, _) => const RoutedProbeState({
          routedOutbound: ProbeEntry(
            phase: ProbePhase.fresh,
            value: IpInfo(ip: _ip, countryCode: 'GB'),
          ),
        }),
      ),
      ipQualityProvider.overrideWith(quality),
    ],
    child: HostScaffold(
      body: SizedBox(
        width: density.isDesktop ? 600 : 380,
        height: density.isDesktop ? 208 : null,
        child: DashboardDensityScope(
          density: density,
          scale: 1,
          child: const StatusCard(),
        ),
      ),
    ),
  );
}

Finder _badge() => find.descendant(
  of: find.byTooltip('Retry'),
  matching: find.byWidgetPredicate((widget) => widget is PressRegion),
);

double _fontSize(WidgetTester tester, String text) =>
    tester.widget<Text>(find.text(text)).style!.fontSize!;

void main() {
  for (final density in DashboardDensity.values) {
    testWidgets('sizes the country code like the chips beside it on '
        '${density.name}', (tester) async {
      await tester.pumpWidget(
        _app((_, _) async => _residential, density: density),
      );
      await tester.pump();

      final code = _fontSize(tester, 'GB');
      expect(_fontSize(tester, 'Home'), code);
      expect(_fontSize(tester, 'Good'), code);
      final large = !density.isDesktop;
      expect(
        code,
        (large ? AppTextStyle.footnote : AppTextStyle.caption1).size,
      );
      expect(tester.takeException(), isNull);
    });

    testWidgets('centres the flag on the address on ${density.name}', (
      tester,
    ) async {
      await tester.pumpWidget(
        _app((_, _) async => _residential, density: density),
      );
      await tester.pump();

      final flag = tester.getRect(_badge());
      final ip = tester.getRect(find.text(_ip));
      expect(flag.center.dy, moreOrLessEquals(ip.center.dy, epsilon: 0.5));
      final code = tester.getRect(find.text('GB'));
      final chip = tester.getRect(find.text('Home'));
      expect(code.center.dy, moreOrLessEquals(chip.center.dy, epsilon: 0.5));
      expect(code.top, greaterThanOrEqualTo(flag.bottom));
      expect(tester.takeException(), isNull);
    });

    testWidgets('keeps the checking ring clear of the header on '
        '${density.name}', (tester) async {
      final pending = Completer<IpQuality>();
      await tester.pumpWidget(_app((_, _) => pending.future, density: density));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 400));

      final ring = tester.getRect(
        find.descendant(of: _badge(), matching: find.byType(ActivityIndicator)),
      );
      final header = tester.getRect(find.byType(StatusCardHeader));
      expect(ring.top, greaterThan(header.bottom));
      expect(tester.takeException(), isNull);
    });
  }
}
