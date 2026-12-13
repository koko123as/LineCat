# Code Map

One line per source file, so an agent can learn the whole layout before opening code. Read this first, then open only
the files a task needs. Concord (`concord/`) is a submodule with its own rules and is not mapped here.

Entry: `` `path` [size] F: responsibility | R: files to read with it | A: what callers use | S: constraints you cannot
see from the code ``. Size is T <100 lines, S <200, M <400, L 400+. R and A list the most relevant names, not all.

Keeping it current (required in every commit that touches mapped files):

- Changed what a file does, what it depends on or what it exposes: edit its line.
- Added a `.rs`, `.slint`, `.kt` or `.java` file: add its line in the right section, sorted by path.
- Deleted or moved a file: remove or move its line.
- `python3 tool/codemap.py` lists files without a line and lines without a file; CI runs it and warns.

## Architecture in brief

- `ui/` is the Slint UI crate, built into `libseasoncat_ui.so`. `ui/ui/app.slint` holds AppWindow and imports
  the rest of the markup (`theme`, `types`, `widgets` and one file per page);
  `ui/src/lib.rs` owns `App` and wires each `*_app.rs` module (page behaviour) to the window. A plain `x.rs` holds the
  model or logic and `x_app.rs` its page wiring.
- The UI makes no JNI calls (except `activity.rs` for back, a missed surface, leaving the screen and the selection
  haptic). It talks to the Kotlin shell over one local socket
  (`ui/src/bridge.rs` <-> `UiBridge.kt`): channel 0 carries Core JSON-RPC, channel 1 the shell's own ops.
- `android/app` is the Kotlin shell: `SlintActivity` hosts the UI; `ServiceStateMachine` alone arbitrates VPN start and
  stop. `android/service` runs the VPN/proxy services; `android/core` loads `libconcord.so` (bundled or in-app updated
  via `KernelLoader`) through the JNI crate in `android/core/jni`.
- Persistent state: `ui/src/store.rs` (one JSON file plus profile YAML under the Core home).
- `services/helper` and the desktop packaging dirs are kept for a future desktop client; Android does not build them.

## Rust UI: core plumbing (ui/src)

- `ui/src/activity.rs` [M] F: JNI to SlintActivity for system back, a missed surface, leaving the screen (finish when moveTaskToBack refuses) and the selection haptic | A: set_ui, leave, haptic, resurface | S: The single allowed JNI exception
- `ui/src/bridge.rs` [L] F: Local socket to UiBridge.kt: length-prefixed frames, ch0 Core JSON-RPC, ch1 shell ops | A: CH_CORE, CH_SHELL, Handler, Resynced, Dropped, Ended, CoreError | S: Must match UiBridge.kt framing
- `ui/src/core_caps.rs` [S] F: Core capabilities and rule table; everything allowed until read | A: Capabilities, RuleTable, set_capabilities, set_rules, supports, standing_rule
- `ui/src/core_feeds_app.rs` [M] F: Connection-lifetime Core feeds and debounce | R: bridge, proxies, state_sync, streams_app | A: Debounce, debounce, warnings_soon, SEARCH_DEBOUNCE, PatchRun
- `ui/src/edges.rs` [T] F: Window insets from WindowEdges.kt | A: Insets
- `ui/src/heap.rs` [S] F: Returns freed heap pages to the system (purge), Core included | R: bridge, core_feeds_app | A: purge, InspectKey
- `ui/src/leftovers.rs` [T] F: Removes files left by old rs.5/rs.6 crash and disconnect recorders | A: remove, remove_later
- `ui/src/lib.rs` [L] F: App root: module list, App struct, window bindings wiring every *_app module, bridge setup; shared now_secs/now_ms and the monotonic new_id | R: requests_app, streams_app | A: now_ms, new_id | S: No JNI/Android calls; everything via bridge
- `ui/src/panics.rs` [S] F: Panic catching and crash file | A: LockExt, set_crash_file, catch, Busy, keep_running, message | S: Core and VPN share the process; a panic drops the tunnel
- `ui/src/state_sync.rs` [L] F: Orders Core stateChanged vs config.general baseline and local writes by seq; adopts nothing while the Core runs its fallback | R: logs, store | A: Write, ApplyOutcome, StateEvent, StateSync, Adopted, adopt_general
- `ui/src/store.rs` [L] F: Settings and profiles persisted as one JSON file; profile YAML under ui/profiles | R: access, backup, colors, custom_profile, custom_proxies, icon_picker | A: Settings, TextScale, Network, TUN_MTU, CONGESTION_CONTROLLERS, General | S: config.apply only reads files inside Core home; UI-thread callers save_later, workers holding the lock save_outside
- `ui/src/streams_app.rs` [L] F: Page streams and ticker (a tick skipped under the UI hold runs once it lands); paused/resumed with shell pause/resume | R: bridge, dashboard, requests_app | A: Stale, resumes, start_ticker
## Rust UI: pages and models (ui/src)

- `ui/src/access.rs` [M] F: Per-app proxy (access control) model | A: Mode, Sort, AccessControl, Package, matches, parse_package_names
- `ui/src/access_app.rs` [L] F: Access control page: installed apps, draft selection, save to vpnOptions | R: access, app_icons, core_feeds_app, streams_app | A: menu_items
- `ui/src/app_icons.rs` [S] F: Installed app icon PNG cache and the per-package images Slint draws, scaled to their drawn size | A: Pixels, MAX_BYTES, DRAWN_SIDE, Cache, cache, image, scaled, is_package, decode_png_within | S: Must be cleared when leaving the page (memory)
- `ui/src/backup.rs` [L] F: Backup/restore zip locally or WebDAV | R: custom_profile, dav_auth, flclash_config, flclash_db, icon_picker, items | A: DAV_ROOT, DAV_FILE_NAME, SCRIPTS_DIR, RULE_SETS_DIR, Dav, encode_password, base64, unbase64 | S: base64/unbase64 are the crate's one Base64 pair
- `ui/src/backup_app.rs` [L] F: Backup page and WebDAV form | R: backup, editor_app, store | A: sections, check_dav
- `ui/src/boot_guard.rs` [L] F: Launch guard: skips auto setup after failed launches | A: CLEAR_THRESHOLD, ExitReason, ExitInfo, Stage, Record, Recovery
- `ui/src/boot_guard_app.rs` [S] F: Launch guard and start failure page wiring | R: activity, boot_guard, bridge, requests_app
- `ui/src/ca_trust.rs` [M] F: MITM CA trust state texts and replies | A: READY, NOT_INSTALLED, CHECKING, INSTALL, INSTALLED, REMOVE
- `ui/src/ca_trust_app.rs` [M] F: CA trust install/remove/regenerate via shell ca.* ops | R: ca_trust, mitm, settings_app
- `ui/src/cidr.rs` [M] F: CIDR subtraction for VPN routes | A: subtract
- `ui/src/colors.rs` [L] F: Seeded color scheme, pure black, accent list, picker math | R: hct, theme | A: DEFAULT_PRIMARY, STYLES, VIVID, style_label, palette, theme_source
- `ui/src/custom_import.rs` [L] F: Maps a config read by Core config.read into a custom profile | R: custom_profile, custom_proxies, icon_sets, overrides, profile, profile_refs | A: Provider, AppSide, Import, ImportError, dropped_tip, read
- `ui/src/custom_import_app.rs` [L] F: Custom profile import from URL/file | R: custom_import, custom_profile, custom_profile_app, custom_proxies, override_yaml, profile | A: URL_INPUT
- `ui/src/custom_profile.rs` [L] F: Custom profile tables: groups, rules, dialers, disabled rules keyed by profile | R: custom_proxies, dialers, overrides, profile_refs, profile_rules, providers | A: KIND, ProfileOverrides, ProxyGroupRow, ProfileRule, ProxyDialer, DisabledRule
- `ui/src/custom_profile_app.rs` [M] F: Custom profile page and rename dialog | R: custom_import_app, custom_profile | A: page_id
- `ui/src/custom_proxies.rs` [L] F: App-owned custom proxies kept as raw mappings; field definitions per type, on-demand options, PEM fields, digits-only numbers | R: overrides, profile, proxies | A: CustomProxy, Draft, Kind, Section, Field, FIELDS, EASYTIER, pem_value, number_value | S: a unit test reads ../concord's proxy parsers when the submodule is checked out
- `ui/src/custom_proxies_app.rs` [L] F: Custom proxies list, search/sort, form (lists, maps, PEM in the tools editor; every edit settles the untouched options), Core validate.proxies verdicts | R: core_caps, custom_import, custom_profile, custom_proxies, proxy_groups, reorder | A: LIST, FORM, page_meta, list_sections, editor_sections, editor_issue
- `ui/src/dash_app.rs` [L] F: Dashboard cards: service status, stats, LAN IP, IP quality, card editor | R: bridge, dash_table, dashboard, drag, on_demand_app, reorder | A: ServiceState, Services, DashTable
- `ui/src/dash_table.rs` [L] F: Wide dashboard tables of connections/requests/DNS with column widths and sort | R: dns_queries, requests, requests_view | A: MID_WIDTH, WIDE_WIDTH, MAX_ROWS, Feed, Col, columns
- `ui/src/dashboard.rs` [L] F: Dashboard widgets, order, services and figures | R: items, profile | A: WIDGETS, widget_label, widget_description, removable, normalize, REQUESTS_WIDGET
- `ui/src/dav_auth.rs` [M] F: WebDAV Digest auth (MD5); the crate's one MD5 | R: update | A: md5, md5_hex, Challenge, random_bytes, cnonce, covers_whole
- `ui/src/dialers.rs` [L] F: Dialer-proxy chains for custom proxies and loop detection | R: custom_profile, custom_proxies, proxy_groups, store | A: dialer_loop, DialLoops, dial_loops, issues, by_name, rows
- `ui/src/dns_queries.rs` [M] F: DNS queries from dns.watch | R: requests | A: MAX_QUERIES, HELD_MAX_QUERIES, FIELDS, Query, initiator_label, Log
- `ui/src/drag.rs` [S] F: Drop target among cards of unequal heights | A: tops, target, offset
- `ui/src/editor.rs` [M] F: Text editor find/replace on UTF-8 offsets | A: Hit, find_all, find, replace_at, replace_all, hit_label
- `ui/src/editor_app.rs` [M] F: Editor wiring and per-page history | R: editor, editor_complete, editor_history, settings_app, store | A: show_style
- `ui/src/editor_complete.rs` [L] F: YAML-path completion against editor_schema | R: editor_schema | A: Suggestion, Completion, Source, source_of, words, score
- `ui/src/editor_history.rs` [M] F: Editor undo/redo stack | A: History
- `ui/src/editor_schema.rs` [M] F: Clash config schema tree for completion, generated from FlClash pre clash_schema.dart at Concord t0/t1 | A: Kind, Scalar, Fields, Node, NODES, CONFIG
- `ui/src/ext_providers.rs` [M] F: Profile sheet external providers from provider.list | R: icon_sets | A: Subscription, is_rule, ExtProvider, ProviderFile, PROBE_LENGTH, probe, menu
- `ui/src/ext_providers_app.rs` [L] F: External providers rows, update, upload, preview | R: ext_providers, icon_sets, items_app
- `ui/src/extend.rs` [L] F: Profile extensions: own rules, disabled global rules, custom exit targets | R: custom_profile, profile_rules, rules, store | A: to_rule, own_rules, set_own_rules, disabled_ids, set_disabled, enabled_global
- `ui/src/extend_app.rs` [L] F: Extend page: global rules, added rules, exit picker, apply, MITM module exits | R: bridge, custom_profile, extend, mitm, mitm_network, profile_rules | A: exit_section, global_view, added_rule_row, added_rule_issue, main_view
- `ui/src/flags.rs` [M] F: Country flag SVG rendering off UI thread | R: app_icons, net_images | A: SIDE, svg, flag
- `ui/src/flclash_config.rs` [L] F: Imports FlClash config.json onto settings | R: access, dashboard, flclash_db, overrides, profile, resources | A: Patch, MIXED_PORT, settings_patch, apply
- `ui/src/flclash_db.rs` [L] F: Reads FlClash backup database.sqlite (rusqlite) | R: dav_auth, rule_sets, rules, store, update | A: SCHEMA_VERSION, Tables, read, tests
- `ui/src/fonts.rs` [M] F: Font families and text scale | A: MIN_SCALE, MAX_SCALE, STEP, system_families, resolve, mono
- `ui/src/hct.rs` [L] F: HCT colour space and dynamic scheme roles (Apache-2.0 port) | A: sanitize_degrees, y_from_lstar, lstar_from_argb, Hct, TonalPalette, Variant
- `ui/src/http_body.rs` [L] F: Captured body rendering: JSON, protobuf, images, binary | R: backup | A: Kind, Language, Raw, Content, BINARY, TRUNCATED
- `ui/src/http_capture.rs` [L] F: HTTP capture via mitm.query/exchange/body | R: http_body, requests, store | A: PAGE_LIMIT, CAPTURE_OPTIONS, DEFAULT_CAPTURE_ENTRIES, capturing, limit, options
- `ui/src/http_export.rs` [L] F: Export capture as cURL, raw HTTP, HAR, or module rule | R: http_body | A: URL_REWRITE, MAP_LOCAL, CLEARED, PRIVATE_TITLE, PRIVATE, STASH_COPIED
- `ui/src/http_export_app.rs` [M] F: Captured request menu wiring | R: bridge, http_body, http_capture, http_export
- `ui/src/icon_picker.rs` [M] F: Group icon picker: recommendations, recent, search | R: icon_sets, proxies, rule_sets, store | A: RECOMMENDED, IconRecord, put_record, recent, record_icon, label
- `ui/src/icon_sets.rs` [M] F: Icon set galleries (QX/Loon format) | R: proxies, rule_sets | A: IconSetIcon, IconSet, is_http_url, url_file_name, parse, name_of
- `ui/src/icon_sets_app.rs` [L] F: Icon sets page | R: icon_sets, profile, reorder, rule_sets | A: page_meta, sections, tiles
- `ui/src/items.rs` [M] F: Filters and scripts as stored, with form checks | R: store | A: Filter, Script, filter_issue, script_name_issue, ScriptSave, script_dirty
- `ui/src/items_app.rs` [L] F: Filters and scripts pages | R: custom_proxies_app, items, proxies, reorder, rule_sets_app | A: page_meta, sections, profile_editor_opened, set_profile_editor_opened, editor_load
- `ui/src/kernel.rs` [L] F: In-app kernel update: bundled vs koko123as/concord-kite releases, schema verdict | A: REPOSITORY, LIBRARY, MANIFEST, API, BUNDLED_COMMIT, BUNDLED_TIME | S: kernel-methods.txt must list every Core method ui/src calls; a unit test scans the sources
- `ui/src/kernel_app.rs` [L] F: Kernel page: check, download, verify to files/kernel/pending, restart | R: kernel, mitm, profile, settings_view, update, update_app
- `ui/src/keyed_rows.rs` [L] F: Keyed VecModel patch (FlClash ConnectionRows.update): removes, inserts and changed rows by key, reset past 128 changes or on reorder | R: logs_app, proxies, requests_app | A: diff, patch, Op, Change, PATCH_MAX
- `ui/src/link_receiver.rs` [M] F: LAN one-page form so a phone can send a link to a TV | R: profile, qr_import | A: TITLE, LinkReceiver, lan_address
- `ui/src/live_app.rs` [M] F: Live status deck wiring | R: live_status, requests_app | A: Live, card_model
- `ui/src/live_status.rs` [L] F: Live status button/deck ordering of what needs the user | R: tailscale | A: Warning, warnings_of, Core, Status, Tailnet, Sources
- `ui/src/logs.rs` [L] F: Logs: routing line, search, level filters, export, minute groups | A: LEVELS, MAX_LOGS, Record, Route, Payload, visible, minute_heads
- `ui/src/logs_app.rs` [L] F: Logs page wiring; each record parsed once, the list patched only while the page shows, minute headers kept in step | R: keyed_rows, logs, settings_app | A: LogsState, log_item, log_heads, logs_page_shown
- `ui/src/mitm.rs` [L] F: MITM config: CA, hostnames, modules (mitm.readModule), resources | R: http_capture, icon_sets, mitm_network, proxies, rule_sets, store | A: LISTS, CERT_FILE, MODULE_INVALID, list_label, MitmModule, MAX_RESOURCE_SIZE
- `ui/src/mitm_app.rs` [L] F: MITM pages: options, hostnames, modules, module page | R: ca_trust, custom_profile, http_export, mitm, mitm_network, profile | A: PAGES, LoadingJob, release_editor, Trust, certificate_rows, options_sections
- `ui/src/mitm_network.rs` [L] F: DNS/TUN/system-proxy changes from enabled MITM modules | A: Key, ListEdit, Network, Change, UserNetwork, change_states
- `ui/src/net_images.rs` [L] F: Remote image disk cache and decode (PNG/JPEG/SVG) | R: app_icons, backup, icon_sets, profile | A: MAX_SIDE, Cache, cache, is_data_url, is_image_src, Format
- `ui/src/on_demand.rs` [S] F: On-demand rules and suspend logic | A: SSID_MAX, Permission, suspended, reads_ssid, shown_state, ssid_issue
- `ui/src/on_demand_app.rs` [L] F: On-demand page: SSID, permissions, battery, parked runs | R: on_demand, reorder, streams_app | A: page_meta, parked
- `ui/src/override_yaml.rs` [L] F: Override quick edit as YAML, read back via Core config.read | R: custom_profile, overrides, proxy_groups, tun_sniffer_ntp | A: section_of, document_key, override_json, emit, document, apply_document
- `ui/src/override_yaml_app.rs` [M] F: Override quick edit wiring | R: override_yaml, overrides, profile_more_app, settings_app
- `ui/src/overrides.rs` [L] F: Override specs: keys a page may write over profile config (DNS, general) | R: profile, settings_view, tun_sniffer_ntp | A: Check, Kind, Key, Spec, OverrideState, fn
- `ui/src/profile.rs` [L] F: Subscription download, URL/share-link input parsing, config.apply arguments | R: backup, cidr, custom_profile, mitm, mitm_network, on_demand_app | A: USER_AGENT, DEFAULT_TEST_URL, Download, AGE_ARMOR_HEADER, is_share_link, is_url
- `ui/src/profile_more_app.rs` [L] F: Custom profile extra pages: providers, more, dialers, DNS/NTP/sniffer/TUN overrides | R: custom_profile, custom_profile_app, custom_proxies, dialers, extend_app, override_yaml | A: spec, state_of, dialer_issue_text, view
- `ui/src/profile_refs.rs` [L] F: References from custom profile DNS/NTP/sniffer to proxies and rule sets; renames | R: custom_profile, overrides, profile_rules, tun_sniffer_ntp | A: dns_server_proxies, renamed_dns_server, dns_proxies, ntp_proxy, rename_proxies, rename_rule_sets
- `ui/src/profile_rules.rs` [L] F: Custom profile rules: parse, checks, rule-set refs, quick edit encode/decode | R: custom_profile, custom_proxies, profile_refs, proxy_groups, rule_sets, rules | A: ACTIONS, TARGETS, name, is_action, has_params, new_rule
- `ui/src/profile_rules_app.rs` [L] F: Custom profile rules page: list, presets, quick edit, form | R: custom_profile, custom_profile_app, profile_rules, proxy_groups, rules_app, store | A: Draft, rule_rows, form_sections, preset_sections
- `ui/src/provider_paths.rs` [M] F: Confines provider files under profiles/providers/<id> | R: dav_auth | A: Move, file_path, confine, migrate
- `ui/src/providers.rs` [L] F: Custom profile proxy providers and rule sets, options in overrides | R: custom_profile, profile, profile_rules, proxy_groups, store | A: POpt, POPTS, IP_VERSIONS, PKind, set, stored
- `ui/src/proxies.rs` [L] F: Proxies page model from proxy.groups, delay keys, targets; patches the shown group/node models in place by name | R: custom_proxies, keyed_rows, net_images, store | A: DELAY_RUNNING, DELAY_QUEUED, Group, Groups, patch, delay_key, key_name
- `ui/src/proxy_groups.rs` [L] F: Custom profile proxy groups: types, options, config definition, issues, loops | R: custom_profile, dialers, profile_refs, profile_rules, proxies, store | A: RESERVED, DEFAULT_EMPTY_FALLBACK, GLOBAL, TYPES, STRATEGIES, type_value
- `ui/src/proxy_groups_app.rs` [L] F: Proxy groups section and edit form, icon view, member picker | R: custom_profile, custom_profile_app, custom_proxies_app, icon_picker, icon_sets, net_images | A: Draft, shown_in, group_rows, member_items, form_sections, IconView
- `ui/src/qr_decode.rs` [L] F: Pure-Rust QR decoder (ISO/IEC 18004) | A: decode
- `ui/src/qr_import.rs` [S] F: Profile URL from QR codes and install-config links | R: profile | A: profile_url_from_qr_codes, install_config_url
- `ui/src/qr_import_app.rs` [M] F: QR add menu and send-from-phone on TV | R: colors, link_receiver, qr_decode, qr_import, theme, theme_app | A: qr_picture
- `ui/src/reorder.rs` [T] F: Reorderable list move | A: move_item
- `ui/src/requests.rs` [L] F: Connections log from connection.watch: search, filters, rows, details, the service mark of a host | R: dns_queries | A: MAX_CLOSED, terms, matches_terms, Record, Condition, conditions_match, service_of | S: Hot path; keep allocation low
- `ui/src/requests_app.rs` [L] F: Requests/resources pages: Core streams and calls, publish rows (throttled, keyed, figures four a frame; header and detail only when changed); resource files read off the UI thread | R: app_icons, bridge, core_feeds_app, dash_table, http_export, icon_sets, keyed_rows | A: utc_offset, set_rows, same_model | S: Hot path; update only changed rows
- `ui/src/requests_view.rs` [L] F: Requests page state: connections/HTTP/DNS segments, filters, selection | R: app_icons, core_caps, dns_queries, http_body, http_capture, http_export | A: CONNECTIONS, HTTP, DNS, OPERATORS, Draft, ReqState | S: Hot path
- `ui/src/resources.rs` [M] F: Resources page: geo files, auto update, remote sets/scripts/modules | R: icon_sets, items, mitm, profile, rule_sets | A: Remote, remote_icon_sets, remote_rule_sets, is_due, remote_scripts, remote_modules
- `ui/src/route_app.rs` [M] F: Outbound IP and service probes wiring | R: bridge, route_probe | A: IP, RouteProbes
- `ui/src/route_probe.rs` [M] F: Route tracker for outbound IP/service probes, re-asks on route change | A: SETTLE, MOVE_SETTLE, CONFIRM, RECHECK, Hit, Stamp
- `ui/src/rule_sets.rs` [M] F: Rule sets in settings; files compiled by Core ruleSet.compile | R: items, mitm | A: NAME_LIMIT, RuleSet, label_issue, editor_save, url_issue, unique_label
- `ui/src/rule_sets_app.rs` [L] F: Rule sets page | R: custom_profile, items, items_app, mitm, mitm_app, profile_rules | A: rule_sets_page_shown, release_editor, page_meta, modified_secs, sections
- `ui/src/rules.rs` [M] F: Global added rules placed before every profile's rules | A: ACTIONS, TARGETS, Rule, has_params, payload_error, parse
- `ui/src/rules_app.rs` [L] F: Added rules pages: list, delete, form, presets | R: extend, proxies, reorder, rules, tailscale | A: PAGES, scope, selected, PRESETS, page_meta, sections
- `ui/src/script/console.rs` [T] F: console object for scripts | A: install | S: Without it the first log aborts the profile
- `ui/src/script/mod.rs` [M] F: Profile scripts on QuickJS (rquickjs) | A: evaluate, handle_evaluate, match_lines
- `ui/src/script_app.rs` [T] F: Profile scripts wiring | R: bridge
- `ui/src/settings_app.rs` [L] F: Tools/settings pages behaviour: what taps change, save and apply | R: activity, backup, bridge, custom_proxies_app, http_capture, icon_sets_app | A: PAGES, list_get, override_state, set_targets, page_meta, Effect, sections_model | S: Section models change in place while the same page shows
- `ui/src/settings_view.rs` [L] F: Tools and settings pages as section rows | R: core_caps, http_capture, mitm, overrides, store, update | A: open_row, tools, general_with, app_icon, map
- `ui/src/share_links.rs` [L] F: Share-link quick edit via Core convert.encodeLinks/decodeLinks | R: custom_proxies, profile | A: line_issue, INVALID, SINGLE_ONLY, with_unlinked_fields, Line, ShareLinkEdit
- `ui/src/share_links_app.rs` [M] F: Share-link menu and quick edit wiring | R: custom_proxies, custom_proxies_app, items_app, rule_sets_app, share_links
- `ui/src/tailscale.rs` [L] F: Tailscale under mesh.tailscale and tailnet status | R: tun_sniffer_ntp | A: OUTBOUND, params, Tailscale, Login, apply, default_hostname, set_device_names
- `ui/src/tailscale_app.rs` [L] F: Tailscale pages: settings, mesh.watch, mesh.login sign-in, mesh.* calls | R: bridge, live_status, requests, requests_app, settings_app, store | A: page_meta, check
- `ui/src/theme.rs` [M] F: Generated theme palettes | A: ACCENTS, Palette | S: Generated by gen_theme; do not hand edit
- `ui/src/theme_app.rs` [L] F: Theme and custom colour pages | R: colors, theme | A: dark_palette, apply, show_color_page
- `ui/src/tun_sniffer_ntp.rs` [L] F: Custom profile TUN, sniffer and NTP override specs | R: overrides, settings_view, store | A: PROFILE_DESC, TUN_KEYS, TUN, SNIFFER_KEYS, SNIFFER, NTP_KEYS
- `ui/src/update.rs` [L] F: App self-update: release asset, version, checksum | R: mitm | A: REPOSITORY, STARTED, READY, FAILED, DOWNLOAD_FAILED, NOT_VERIFIED
- `ui/src/update_app.rs` [L] F: Self-update download/install flow | R: live_status, mitm, settings_app, store, update | A: Download, agent, get
## Slint markup

- `ui/ui/app.slint` [L] F: AppWindow only: window properties and callbacks, page routing, back handling | R: editor, requests, settings, profiles, proxies, dashboard, widgets, theme, types | A: AppWindow, re-exports the Rust-facing structs and globals | S: Entry file build.rs compiles; property/callback names must match lib.rs bindings; UI text Chinese only
- `ui/ui/dashboard.slint` [L] F: Dashboard page, its cards and edit frame, live deck, dash/snap sheets, IP quality sheet, service list | R: widgets, theme, types | A: Dashboard, LiveDeck, DashSheet, SnapSheet, IpQualitySheet, ServiceManageList, ServiceBadge
- `ui/ui/editor.slint` [L] F: Text editor page with find bar, anchored menu and action sheet | R: widgets, theme, types | A: EditorPage, AnchorMenu, ActionSheet | S: Menu and sheet rows take their icon from `Glyphs.of` by the name Rust gives
- `ui/ui/profiles.slint` [L] F: Profiles page, custom profile and proxy-group editors, member/icon pickers, extend and rule pages | R: widgets, theme, types | A: Profiles, CustomProfilePage, EditProfilePage, EditProxyGroupPage, MemberPickerPage, IconPickerPage, ExtendPage, ProfileRulesPage, ProfileFormPage, Field
- `ui/ui/proxies.slint` [L] F: Proxies page: group headers, node grid, node cards and delay badges | R: widgets, theme, types | A: Proxies
- `ui/ui/requests.slint` [L] F: Requests page with header, list (app icon / service mark / letter wells), detail and hex views; access, resources and logs pages | R: widgets, theme, types | A: RequestsPage, DetailView, HexPage, AccessPage, ResourcesPage, Logs
- `ui/ui/settings.slint` [L] F: Tools and settings pages, on-demand body, about, icon sets, theme/colour/font pages and their previews | R: widgets, theme, types | A: SettingsPage, Tools, AboutPage, OnDemandBody, IconSetPage, ThemePage, ColorPage, FontPage
- `ui/ui/theme.slint` [L] F: Every Slint global: type scale tokens (caption..display), radius tokens, theme colours, icon paths, sheet/menu/anchor state, editor and image hooks | R: types | A: Type, Radius, Theme, Icons, Glyphs, Dock, Anchor, MenuAnchor, MenuPlace, EditorKit, Suspend, SearchMotion, TabMotion | S: Each global is declared only here; font sizes and corner radii come from Type and Radius; Rust-facing ones are re-exported from app.slint
- `ui/ui/types.slint` [L] F: Every Slint struct: rows, dashboard cards, requests, settings, editor and picker models | A: Scheme, ProfileItem, NodeItem, ProxyGroup, DashStatus, RecordRow, SetRow, SetSection, PageMeta, ActionItem | S: Imports nothing; Rust-facing structs are re-exported from app.slint, field names must match the Rust code
- `ui/ui/widgets.slint` [L] F: Shared building blocks: icons, buttons, AppBar, Switch, Chip, settings rows, search and segment bars, reorder list, dialogs, sheet grab, nav items, scroll watch | R: theme, types | A: Icon, TextButton, IconButton, AppBar, Switch, Chip, NullStatus, Sections, SearchBar, SegmentBar, ReorderList, Dialog, NavSidebar, ScrollWatch | S: Imports only theme and types
## UI build, examples and tests

- `ui/build.rs` [T] F: Compiles app.slint; embeds concord submodule commit/time as bundled kernel id
- `ui/examples/gen_theme.rs` [T] F: Generates src/theme.rs
- `ui/examples/snapshot.rs` [L] F: Renders every page with sample data to PNG for CI snapshots | S: New App fields/pages usually need sample data here too
- `ui/tests/entries.rs` [M] F: Every settings row reached from Tools does something when tapped
- `ui/tests/menu_place.rs` [T] F: MenuPlace positioning
- `ui/tests/navigation.rs` [S] F: Sheet/page stack and back order; search, sheet and tab motion timing
- `ui/tests/unsaved.rs` [T] F: Unsaved-change prompt on profile edit and editor
## Android app shell (android/app)

- `android/app/src/main/kotlin/com/follow/clash/CrashActivity.kt` [T] F: Separate-process screen showing why the Slint UI failed last launch, then forwards the opening link | A: CrashActivity
- `android/app/src/main/kotlin/com/follow/clash/Ext.kt` [T] F: Application extensions and legacy preference names | R: SharedState | A: Application | S: Keeps names older releases wrote so an update keeps the tile quick start
- `android/app/src/main/kotlin/com/follow/clash/FlClashApplication.kt` [T] F: Application class: GlobalState init and KernelLoader start | R: GlobalState, KernelLoader | A: FlClashApplication
- `android/app/src/main/kotlin/com/follow/clash/OnDemandHost.kt` [M] F: Wi-Fi SSID, location permission and battery exemption for on-demand rules | R: GlobalState | A: OnDemandHost, currentSsid, normalize, registerWifiCallback, unregisterWifiCallback, refreshWifiCallback
- `android/app/src/main/kotlin/com/follow/clash/QrImage.kt` [T] F: Writes the grayscale luma picture the Rust QR decoder reads | R: GlobalState | A: QrImage, writeLuma
- `android/app/src/main/kotlin/com/follow/clash/QrScanActivity.kt` [L] F: Camera QR scanner activity and its result delivery to the UI | A: QrScanner, Outcome, Codes, Closed, Colors, request
- `android/app/src/main/kotlin/com/follow/clash/QuickActionActivity.kt` [S] F: Runs tile/shortcut quick actions, holding the action until VPN consent answers | R: GlobalState, QuickAction | A: QuickActionActivity, handle, askConsent, dispatch, consentIntent, nextTrigger
- `android/app/src/main/kotlin/com/follow/clash/QuickShortcuts.kt` [T] F: Registers launcher quick shortcuts | R: GlobalState, QuickAction | A: initQuickShortcuts | S: Plain circle icons: adaptive icons get square-masked on many launchers
- `android/app/src/main/kotlin/com/follow/clash/RestartActivity.kt` [T] F: Separate-process activity that kills and reopens the app to load another kernel | A: RestartActivity, restart | S: A process keeps the first libconcord.so it opened until it exits
- `android/app/src/main/kotlin/com/follow/clash/ServiceBroadcastReceiver.kt` [T] F: Receives service broadcast actions under a BroadcastLease | R: BroadcastAction, BroadcastLease, GlobalState | A: ServiceBroadcastReceiver
- `android/app/src/main/kotlin/com/follow/clash/ServiceController.kt` [S] F: Android side of ServiceRunner: binds VpnService or ProxyService, stops system-started ones, Core listener; quick setup | R: Core, GlobalState, ManagedService, NetworkObserver, ProxyService, ServiceRunner | A: ServiceController, quickSetup, createAndroidServiceSystem, ManagedServiceBinding
- `android/app/src/main/kotlin/com/follow/clash/ServiceRunner.kt` [S] F: One record per service run shared by the VPN and Core services: bind by mode, start under a RunId, commit, tear down | R: ManagedService, RunId, VpnOptions | A: ServiceMode, ServiceSystem, ServiceBinding, ServiceRunner, start, holds | S: The Core listens exactly while a run exists; a lost binding stays lost even if Android reconnects it
- `android/app/src/main/kotlin/com/follow/clash/ServiceState.kt` [T] F: Facade for start/restart/stop requests, broadcasts and shared-state sync; asks tile redraw on change | R: BroadcastAction, GlobalState, RunObservation, SharedState, VpnOptions | A: ServiceState, requestStart, requestRestart, requestStop, syncSharedState, handleBroadcast | S: Flyme skips onStartListening on shade pull
- `android/app/src/main/kotlin/com/follow/clash/ServiceStateHost.kt` [S] F: Android-only side of the service state machine (runner, toasts, notification, tile, VPN permission) and one start's VPN consent request | R: GlobalState, NotificationParams, ServiceConfig, ServiceRunner, SharedState | A: ServiceStateHost, TileGateway, VpnConsentRequest, AndroidServiceStateHost | S: Split out so the machine is unit-testable on a plain JVM
- `android/app/src/main/kotlin/com/follow/clash/ServiceStateMachine.kt` [M] F: Owns run-state arbitration and start/restart/stop transitions; adopts or commits the run that answers each request | R: BroadcastAction, NotificationParams, RunId, RunIntentArbiter, RunObservation, ServiceRunner, SharedState, VpnOptions | A: RunState, ServiceRuntime, StartKind, StartFailure, ServiceStateMachine, requestStart | S: Sole owner of service intent arbitration; the UI asks for VPN consent before it starts, any other start reads the permission; decided under a short run lock; a revoke takes back only the run it names; native toasts are Chinese only
- `android/app/src/main/kotlin/com/follow/clash/SlintActivity.kt` [M] F: Launcher NativeActivity hosting libseasoncat_ui.so; VPN consent (VpnConsent), permissions (a finishing/destroyed activity answers false at once), links, insets, surface recreate | R: VpnConsent | A: SlintActivity, back, resurface, recreateSurface, barsDark, receiveLink | S: Only does what Rust must not; everything else goes through UiBridge
- `android/app/src/main/kotlin/com/follow/clash/SystemCaStore.kt` [S] F: Root-based system CA install via a mounted module (assets/mitm_ca) | A: SystemCaStore, locate, trusts, install, remove, hasRootAccess
- `android/app/src/main/kotlin/com/follow/clash/SystemFont.kt` [S] F: Exports the device's real system font files so Slint's fontique uses them | A: SystemFont, export, shaped, fontOf, faceOf, readable | S: fontique otherwise assumes Roboto
- `android/app/src/main/kotlin/com/follow/clash/TileLook.kt` [T] F: Quick Settings tile appearance per run state | A: TileLook, tileLook | S: Transition state is STATE_UNAVAILABLE so taps cannot queue during slow start
- `android/app/src/main/kotlin/com/follow/clash/TileService.kt` [T] F: Quick Settings tile; always routes taps through QuickActionActivity | R: QuickAction | A: TileService, updateTile, openQuickAction, requestUpdate | S: startActivityAndCollapse is what closes the shade
- `android/app/src/main/kotlin/com/follow/clash/UiBridge.kt` [L] F: Local-socket server for the Rust UI: forwards Core JSON-RPC and serves shell ops (vpn.*, packages.*, ca.*, wifi.*, battery.*, qr.*, file.*, clipboard.*, url.open, update.*, app.*, window.bars) | R: Core, DefaultNetworkWatcher, GlobalState, NativeCore, NetworkObserver, PackageResolver | A: UiBridge, cancelPendingStart, link, requestStart, reportStopped, takeLinks | S: Frame format must match ui/src/bridge.rs; adding an op needs both sides; a ch0 request the Core refuses is answered with a JSON-RPC error for its id; a shell op that could not act answers an error, so the UI falls back
- `android/app/src/main/kotlin/com/follow/clash/WindowEdges.kt` [T] F: Window insets including bottom the system hides (Flyme small window) | A: WindowEdges, of
- `android/app/src/main/kotlin/com/follow/clash/models/InstalledPackage.kt` [T] F: Installed package data model | A: InstalledPackage
- `android/app/src/main/kotlin/com/follow/clash/models/State.kt` [T] F: SharedState: Core setup params as the UI wrote them; RunObservation of an adopted run | R: VpnOptions | A: SharedState, RunObservation | S: JSON field spelling is a cross-language contract (SharedStateTest)
- `android/app/src/main/kotlin/com/follow/clash/packages/ChinaPackageMatcher.kt` [T] F: Matches China app packages by prefix for access control | A: ChinaPackageMatcher, isSkipped, matchesKnownPrefix, classNameOf | S: Prefixes match without trailing dot on purpose (com.qihoo -> com.qihoo360)
- `android/app/src/main/kotlin/com/follow/clash/packages/PackageResolver.kt` [S] F: Lists installed packages, china packages and package info | R: InstalledPackage | A: PackageResolver, hasInstalledAppsPermission, invalidate, getChinaPackageNames, loadPackages, isChinaPackage
- `android/app/src/main/kotlin/com/follow/clash/plugins/DefaultNetworkWatcher.kt` [T] F: Watches the default network and reports only a changed path (network, addresses, wifi, vpn) or a newly validated one | R: GlobalState, NetworkObserver | A: NetworkLink, NetworkPath, linkOf, NetworkReports, DefaultNetworkWatcher, start, stop | S: activeNetwork can lag the callbacks by seconds; capabilities repeat for signal and bandwidth
- `android/app/src/main/kotlin/com/follow/clash/plugins/VpnConsent.kt` [T] F: One system VPN consent dialog at a time; its answer goes to the request that opened it | R: VpnConsentRequest | A: VpnPreparation, VpnConsent, request, onResult, cancelAll | S: Main thread only
## Android common (android/common)

- `android/common/src/main/java/com/follow/clash/common/BroadcastLease.kt` [T] F: Single-release guard for goAsync PendingResult | A: BroadcastLease, release | S: Finishing twice throws; completion and watchdog race
- `android/common/src/main/java/com/follow/clash/common/Components.kt` [T] F: Component names (notification opens the Slint launcher) | A: Components
- `android/common/src/main/java/com/follow/clash/common/Enums.kt` [T] F: QuickAction, BroadcastAction, AccessControlMode enums | A: QuickAction, BroadcastAction, AccessControlMode | S: Serialized spelling is a contract with the Slint UI (EnumsTest)
- `android/common/src/main/java/com/follow/clash/common/Ext.kt` [S] F: Context/Service helpers: broadcasts (with RunId extras), receivers, intents | R: RunId | A: BroadcastAction, RunId, runIdOf, Intent, Context, Service
- `android/common/src/main/java/com/follow/clash/common/GlobalState.kt` [T] F: Process-wide app context, logging and last exit info | A: GlobalState, init, log, lastExitInfo
- `android/common/src/main/java/com/follow/clash/common/PendingCallback.kt` [T] F: Holds only the newest pending callback; superseded ones are settled | A: PendingCallback, replace, resolve, cancel | S: Slot cleared before callback runs
- `android/common/src/main/java/com/follow/clash/common/RunId.kt` [T] F: One run of a managed service: process generation plus serial | A: RunId | S: A broadcast the previous process queued cannot name a run of this one
- `android/common/src/main/java/com/follow/clash/common/RunIntentArbiter.kt` [T] F: Token per run request; stale work checks isCurrent and rolls back | A: RunIntentArbiter, Token, current, request, isCurrent, resetToStopped
## Android Core bridge (android/core)

- `android/core/jni/build.rs` [T] F: Build script for the JNI crate
- `android/core/jni/src/concord.rs` [S] F: Concord C ABI resolved from the loaded libconcord.so (bundled or updated) | A: Callback, PlatformHost, Deliver, Api, api, LoadError
- `android/core/jni/src/lib.rs` [M] F: JNI natives of core.mobile.Mobile over Concord's C ABI | A: start_core, open_session, send_frame, close_session, set_platform_host, adopt_fd | S: Each callback context is a leaked Box released only by Concord's release; start_core maps an error/panic to 4 (StartFailed), never 0
- `android/core/jni/src/logcat.rs` [T] F: logcat warn/error helpers | A: warn, error
- `android/core/src/main/java/com/follow/clash/core/Core.kt` [S] F: Kotlin Core facade: TUN, listener, DNS, GC, MITM pressure, traffic watch, quick setup | A: TunOptions, params, Core, load, forceGC, setMitmPressure | S: startTun closes a tun descriptor the Core never adopted; minSdk 24 without desugaring, so no Java 9+ library calls
- `android/core/src/main/java/com/follow/clash/core/CoreClient.kt` [M] F: JSON-RPC client over a Core session: calls, watches, errors (CoreCallException kind); each session settles only its own calls, a timed-out call is withdrawn with $/cancel, a throwing frame handler is logged and the frame still answers true | A: CoreCallException, Pending, Call, Watch, Session, CoreClient, callAsync
- `android/core/src/main/java/com/follow/clash/core/Engine.kt` [T] F: CoreClient engine extensions | A: CoreClient, CoreClient
- `android/core/src/main/java/com/follow/clash/core/KernelLoader.kt` [S] F: Picks which libconcord.so to load: files/kernel pending->active, else APK's | R: Mobile | A: KernelLoader, start, readUnsettled, promote, writeLoaded, settleLater | S: Falls back to bundled after two unsettled boots
- `android/core/src/main/java/com/follow/clash/core/MitmTrust.kt` [T] F: Marks MITM CA as trusted in Core setup when the device trusts it | A: withTrustedCa
- `android/core/src/main/java/com/follow/clash/core/NativeCore.kt` [T] F: Native frame transport and platform host (protect, uid/package resolve, adopt fd) | R: Mobile | A: interface, onFrame, PlatformHost, protect, resolveUid, resolvePackage | S: Loading Mobile starts the Core via JNI_OnLoad
- `android/core/src/main/java/com/follow/clash/core/Traffic.kt` [T] F: Traffic watch that sends samples only on change | A: CoreClient
- `android/core/src/main/java/com/follow/clash/core/mobile/Mobile.kt` [T] F: JNI declarations for the native Core library | R: FrameReceiver, KernelLoader, PlatformHost | A: Mobile, touch
## Android services (android/service)

- `android/service/src/main/java/com/follow/clash/service/FilesProvider.kt` [S] F: DocumentsProvider exposing app files, hiding the MITM CA, host state, kernel/ and ui/host_credential | A: FilesProvider, canonicalMode, includeFile, filesRoot, resolveFile, isProtectedFilesProviderPath
- `android/service/src/main/java/com/follow/clash/service/ManagedService.kt` [T] F: Base for VPN/proxy services: start a RunId with options, holds, stop, revoke broadcast, memory trim to Core | R: BroadcastAction, Core, GlobalState, RunId, VpnOptions | A: ManagedService, start, holds, stop, Service, Service
- `android/service/src/main/java/com/follow/clash/service/ManagedRuns.kt` [T] F: A service's current run: modules and tunnel taken under a lock, released only by what took them | R: RunId, VpnOptions | A: RunResources, Tunnel, ManagedRuns, start, holds, end | S: end never waits for a start in flight; a tunnel the run lost before handover is discarded
- `android/service/src/main/java/com/follow/clash/service/MitmPressure.kt` [T] F: Maps Android memory signals to Core core.setPressure levels | R: Core | A: MitmPressure, onTrimMemory, onLowMemory, onMemoryInfo, report
- `android/service/src/main/java/com/follow/clash/service/NetworkObserver.kt` [S] F: Tracks networks and pushes system DNS to the Core; the physical network and its dialable addresses for listeners | R: Core, GlobalState | A: NetworkInfo, PhysicalNetwork, AssignedAddress, dialableAddresses, NetworkObserver, addListener, removeListener, scheduleUpdateDns, start, networkPriority, updateDns | S: Outlives service runs; system nameserver needs DNS from here
- `android/service/src/main/java/com/follow/clash/service/ProxyService.kt` [T] F: Non-VPN proxy foreground service | R: ManagedRuns, ServiceModules | A: ProxyService, start, holds, stop
- `android/service/src/main/java/com/follow/clash/service/ServiceConfig.kt` [T] F: Holds notification params and MITM config for services | R: NotificationParams | A: ServiceConfig, updateNotificationParams, updateMitm
- `android/service/src/main/java/com/follow/clash/service/TrafficMeter.kt` [T] F: Speed text flow from Core traffic, emits only on change | R: Core, GlobalState, Traffic | A: WatchLost, speedTexts
- `android/service/src/main/java/com/follow/clash/service/VpnService.kt` [M] F: Android VpnService: builds TUN (routes, apps, MTU) as a run's Tunnel and hands fd to Core | R: AccessControlMode, CIDR, Core, GlobalState, ManagedRuns, ServiceModules, TunOptions | A: VpnService, resolveUid, resolvePackage, openTunnel, Builder, Builder | S: onRevoke broadcasts the run it ended
- `android/service/src/main/java/com/follow/clash/service/models/NotificationParams.kt` [T] F: Notification params model | A: NotificationParams
- `android/service/src/main/java/com/follow/clash/service/models/Traffic.kt` [T] F: Traffic model and speed text | A: Traffic
- `android/service/src/main/java/com/follow/clash/service/models/VpnOptions.kt` [T] F: VPN options, access control props, CIDR helpers | R: AccessControlMode | A: AccessControlProps, VpnOptions, CIDR, VpnOptions, VpnOptions, String | S: MTU must be 1280..65535
- `android/service/src/main/java/com/follow/clash/service/modules/MemoryPressureModule.kt` [T] F: Polls memory to replace trim levels Android 14 stopped sending | R: MitmPressure, ServiceConfig | A: MemoryPressureModule
- `android/service/src/main/java/com/follow/clash/service/modules/NotificationModule.kt` [S] F: Foreground notification with speed and quick actions | R: Components, GlobalState, NotificationParams, QuickAction, R, ServiceConfig | A: ExtendedNotificationParams, NotificationParams, NotificationModule, isScreenOn
- `android/service/src/main/java/com/follow/clash/service/modules/ServiceModules.kt` [T] F: Start/stop lifecycle for service modules | A: ServiceModule, start, stop, ServiceModules, start, stop
## Android unit tests (android/tests)

- `android/tests/app/ChinaPackageMatcherTest.kt` [S] F: Unit tests for ChinaPackageMatcher
- `android/tests/app/NetworkReportsTest.kt` [T] F: Unit tests for NetworkReports, linkOf and dialableAddresses | R: AssignedAddress, NetworkPath, dialableAddresses
- `android/tests/app/ServiceStateMachineTest.kt` [L] F: Unit tests for ServiceStateMachine, ServiceRunner and the run record | R: AccessControlMode, AccessControlProps, ManagedRuns, NotificationParams, SharedState, VpnOptions
- `android/tests/app/SharedStateTest.kt` [S] F: Unit tests for SharedState | R: AccessControlMode
- `android/tests/app/TileLookTest.kt` [T] F: Unit tests for TileLook
- `android/tests/app/VpnConsentTest.kt` [S] F: Unit tests for VpnConsent | R: VpnConsentRequest
- `android/tests/common/BroadcastLeaseTest.kt` [S] F: Unit tests for BroadcastLease
- `android/tests/common/EnumsTest.kt` [T] F: Unit tests for Enums
- `android/tests/common/PendingCallbackTest.kt` [S] F: Unit tests for PendingCallback
- `android/tests/common/RunIdExtrasTest.kt` [T] F: Unit tests for RunId broadcast extras
- `android/tests/common/RunIntentArbiterTest.kt` [S] F: Unit tests for RunIntentArbiter
- `android/tests/core/CoreClientTest.kt` [M] F: Unit tests for CoreClient
- `android/tests/core/MitmTrustTest.kt` [T] F: Unit tests for MitmTrust
- `android/tests/service/CoreMemoryTest.kt` [T] F: Unit tests for CoreMemory
- `android/tests/service/FilesProviderTest.kt` [T] F: Unit tests for FilesProvider's protected paths | R: isProtectedFilesProviderPath
- `android/tests/service/ManagedRunsTest.kt` [S] F: Unit tests for ManagedRuns | R: AccessControlMode, AccessControlProps, VpnOptions
- `android/tests/service/MemoryPressureModuleTest.kt` [T] F: Unit tests for MemoryPressureModule | R: MEMORY_POLL_INTERVAL_MS
- `android/tests/service/ServiceConfigTest.kt` [T] F: Unit tests for ServiceConfig | R: NotificationParams
- `android/tests/service/TrafficMeterTest.kt` [T] F: Unit tests for TrafficMeter | R: Traffic
- `android/tests/service/TrafficTest.kt` [T] F: Unit tests for Traffic
- `android/tests/service/VpnOptionsTest.kt` [S] F: Unit tests for VpnOptions | R: AccessControlMode
## Desktop helper (services/helper)

- `services/helper/build.rs` [T] F: Helper build script
- `services/helper/src/main.rs` [T] F: Desktop helper entry | A: main, main
- `services/helper/src/service/hub.rs` [L] F: Desktop helper service hub: start/stop params and request handling | A: StartParams, StopParams, run_service | S: Desktop-only, kept for a future desktop client
- `services/helper/src/service/linux.rs` [L] F: Linux helper service entry | A: main
- `services/helper/src/service/mod.rs` [T] F: Helper service module list | A: hub, linux, owner, peer, windows
- `services/helper/src/service/owner.rs` [M] F: Windows service owner SID binding and client pid check | A: ServiceCommand, service_command, owner_sid_arguments, same_sid, TcpConnection, client_pid | S: Starting without an owner fails
- `services/helper/src/service/peer.rs` [M] F: Windows peer process SID and port reservation handling | A: process_sid
- `services/helper/src/service/windows.rs` [M] F: Windows helper service entry | A: main
