import 'dart:async';
import 'dart:collection';

import 'package:collection/collection.dart';
import 'package:season_cat/common/common.dart';
import 'package:season_cat/common/mitm_module_file.dart';
import 'package:season_cat/core/core.dart';
import 'package:season_cat/database/database.dart';
import 'package:season_cat/enum/enum.dart';
import 'package:season_cat/models/custom_profile_issues.dart';
import 'package:season_cat/models/custom_proxy_names.dart';
import 'package:season_cat/models/models.dart';
import 'package:season_cat/ui/ui.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:freezed_annotation/freezed_annotation.dart'
    show EqualUnmodifiableListView;
import 'package:riverpod_annotation/riverpod_annotation.dart';

import 'app.dart';
import 'config.dart';
import 'core.dart';
import 'database.dart';
import 'mitm.dart';
import 'tailnet.dart';

part 'generated/state.g.dart';
part 'state/proxies.dart';
part 'state/navigation.dart';
part 'state/system.dart';
part 'state/theme.dart';
part 'state/profile.dart';
part 'state/custom.dart';
