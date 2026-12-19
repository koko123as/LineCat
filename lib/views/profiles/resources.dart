import 'package:season_cat/common/common.dart';
import 'package:season_cat/ui/icons/icons.dart';
import 'package:season_cat/ui/ui.dart';
import 'package:season_cat/views/config/filters.dart';
import 'package:season_cat/views/config/icon_sets.dart';
import 'package:season_cat/views/config/providers.dart';
import 'package:season_cat/views/config/rules.dart';
import 'package:season_cat/views/config/scripts.dart';
import 'package:season_cat/views/profiles/custom/custom_proxies.dart';
import 'package:flutter/widgets.dart';

class ProfileResourcesView extends StatelessWidget {
  const ProfileResourcesView({super.key});

  @override
  Widget build(BuildContext context) {
    final appLocalizations = context.appLocalizations;
    return Scaffold(
      title: appLocalizations.profileResources,
      body: SectionsView(
        children: [
          generateSection(
            title: appLocalizations.resourcesBasic,
            items: [
              ListItem.open(
                title: Text(appLocalizations.addedRules),
                leading: const GlyphIcon(AppGlyphs.rules),
                widget: const AddedRulesView(),
              ),
              ListItem.open(
                title: Text(appLocalizations.script),
                leading: const GlyphIcon(AppGlyphs.code),
                widget: const ScriptsView(),
              ),
            ],
          ),
          generateSection(
            title: appLocalizations.resourcesAdvanced,
            last: true,
            items: [
              ListItem.open(
                title: Text(appLocalizations.proxies),
                leading: const GlyphIcon(AppGlyphs.proxies),
                widget: const CustomProxiesView(),
              ),
              ListItem.open(
                title: Text(appLocalizations.ruleProviders),
                leading: const GlyphIcon(AppGlyphs.resources),
                widget: const ClashProvidersView(),
              ),
              ListItem.open(
                title: Text(appLocalizations.filters),
                leading: const GlyphIcon(AppGlyphs.filter),
                widget: const FiltersView(),
              ),
              ListItem.open(
                title: Text(appLocalizations.iconSets),
                leading: const GlyphIcon(AppGlyphs.photos),
                widget: const IconSetsView(),
              ),
            ],
          ),
        ],
      ),
    );
  }
}
