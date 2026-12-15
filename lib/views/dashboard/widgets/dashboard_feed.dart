import 'package:season_cat/common/common.dart';
import 'package:season_cat/enum/enum.dart';
import 'package:season_cat/views/connection/requests.dart';
import 'package:season_cat/widgets/widgets.dart';
import 'package:flutter/widgets.dart';

enum DashboardFeed {
  connections,
  requests,
  dns;

  String get label => switch (this) {
    connections => currentAppLocalizations.liveConnections,
    requests => currentAppLocalizations.recentRequests,
    dns => PageLabel.dns.label,
  };
}

void openDashboardFeed(BuildContext context, DashboardFeed feed) {
  showSnapSheet(
    context,
    builder: (_, controller) => NestedPagedSheet(
      builder: (_) => RequestsView(
        scrollController: controller,
        entry: switch (feed) {
          DashboardFeed.connections => RequestsEntry.activeConnections,
          DashboardFeed.requests => RequestsEntry.recentConnections,
          DashboardFeed.dns => RequestsEntry.dns,
        },
      ),
    ),
  );
}
