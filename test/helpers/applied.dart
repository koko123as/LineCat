import 'package:season_cat/common/recipe.dart';
import 'package:season_cat/models/models.dart';
import 'package:season_cat/state.dart';

const ApplyKey appliedKey = (
  digest: 'd',
  recipe: Recipe(source: 'profile.yaml'),
  tailscaleInbound: TailscaleInbound(),
  host: <String, Object?>{},
  options: CoreOptions(testUrl: 'https://a.test'),
);
