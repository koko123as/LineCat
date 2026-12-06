//! Override quick edit on `App`'s side: the bar's compose on the DNS page and on a custom
//! profile's DNS, NTP and sniffer pages opens the picked keys as YAML; saving reads the
//! text back through the Core's `config.read`.

use crate::override_yaml as oy;
use crate::overrides::{OverrideState, Spec};
use crate::panics::LockExt;
use crate::settings_app::Effect;
use crate::{profile_ref, App, CALL};
use serde_json::{json, Value};
use slint::SharedString;
use std::sync::{Arc, Mutex};

#[derive(Clone, PartialEq)]
enum Open {
    /// The DNS page in 工具, else a custom profile's page.
    Global,
    Profile(String),
}

static OPEN: Mutex<Option<(Open, String)>> = Mutex::new(None);

impl App {
    /// Opens the page's quick edit; false when the page has none.
    pub(crate) fn open_override_yaml(self: &Arc<Self>, page: &str, profile: bool) -> bool {
        let found = if profile {
            crate::profile_more_app::spec(page).map(|spec| {
                let o = self.overrides_now();
                (spec, crate::profile_more_app::state_of(&o, page).clone())
            })
        } else {
            let s = self.store.locked().state.settings.clone();
            crate::overrides::spec(page).zip(crate::settings_app::override_state(&s, page).cloned())
        };
        let Some((spec, state)) = found.filter(|(spec, _)| oy::section_of(spec).is_some()) else {
            return false;
        };
        let text = oy::override_yaml(spec, &state);
        let open = if profile {
            Open::Profile(page.to_string())
        } else {
            Open::Global
        };
        *OPEN.locked() = Some((open, text.clone()));
        let schema = oy::document_key(spec);
        if profile {
            let (title, text): (SharedString, SharedString) = (spec.title.into(), text.into());
            self.ui(move |ui| {
                ui.set_editor_title(title);
                ui.set_editor_text(text);
                ui.set_editor_readonly(false);
                ui.set_editor_schema(schema.into());
                ui.set_editor_parent("pmore".into());
                ui.set_profiles_page("editor".into());
            });
        } else {
            self.open_tools_editor(spec.title, &text, page);
            self.ui(move |ui| {
                ui.set_tools_editor_schema(schema.into());
                ui.set_tools_editor_guard(true);
            });
        }
        true
    }

    pub(crate) fn override_yaml_closed(&self) {
        *OPEN.locked() = None;
    }

    /// The tools page moved off the editor (`global`), or the profile editor was left.
    pub(crate) fn override_yaml_left(&self, global: bool) {
        let mut open = OPEN.locked();
        if open
            .as_ref()
            .is_some_and(|(o, _)| (*o == Open::Global) == global)
        {
            *open = None;
        }
    }

    /// The mapping `config.read` gives for an empty config: the defaults the Core fills a
    /// section it reads with, read once.
    pub(crate) fn config_defaults(&self) -> Option<Value> {
        static DEFAULTS: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
        if let Some(d) = DEFAULTS.get() {
            return Some(d.clone());
        }
        let path = self.store.locked().dir.join("defaults.yaml");
        let read = std::fs::write(&path, "")
            .map_err(|e| e.to_string())
            .and_then(|_| self.bridge())
            .and_then(|b| b.call("config.read", json!({"profile": profile_ref(&path)}), CALL));
        let _ = std::fs::remove_file(&path);
        let config = read.ok()?.get("config").cloned()?;
        Some(DEFAULTS.get_or_init(|| config).clone())
    }

    fn read_override(
        &self,
        spec: &Spec,
        state: &OverrideState,
        text: &str,
    ) -> Result<OverrideState, String> {
        let path = self.store.locked().dir.join("quick-edit.yaml");
        let parsed = std::fs::write(&path, oy::document(spec, text))
            .map_err(|e| e.to_string())
            .and_then(|_| self.bridge())
            .and_then(|b| b.call("config.read", json!({"profile": profile_ref(&path)}), CALL));
        let _ = std::fs::remove_file(&path);
        let key = oy::document_key(spec);
        let doc = match parsed?.get("config").and_then(|c| c.get(key)) {
            Some(Value::Object(m)) => {
                let written = oy::written_keys(&oy::document(spec, text), key);
                let defaults = self.config_defaults();
                let defaults = defaults
                    .as_ref()
                    .and_then(|d| d.get(key))
                    .and_then(Value::as_object);
                Value::Object(oy::unfilled(m, defaults, written.as_ref(), ""))
            }
            Some(v) => v.clone(),
            None => Value::Null,
        };
        if doc.is_null() && !text.trim().is_empty() {
            return Err("无法读取内容".into());
        }
        oy::quick_edit(spec, state, &doc)
    }

    /// The editor's save while a quick edit is open; false otherwise.
    pub(crate) fn override_yaml_save(self: &Arc<Self>, text: &str, profile: bool) -> bool {
        let Some((open, original)) = OPEN.locked().clone() else {
            return false;
        };
        if matches!(open, Open::Global) == profile {
            return false;
        }
        let text = text.to_string();
        self.spawn(move |app| {
            if text != original {
                if let Err(e) = app.apply_override_yaml(&open, &text) {
                    return app.alert("无法保存", e);
                }
            }
            app.leave_override_yaml(profile);
        });
        true
    }

    /// `_handleQuickEditPop`: leaving saves a changed text; one that cannot be read asks
    /// whether to drop it. False when no quick edit of this kind is open.
    pub(crate) fn override_yaml_back(self: &Arc<Self>, text: &str, profile: bool) -> bool {
        let open = OPEN
            .locked()
            .clone()
            .filter(|(o, _)| (*o == Open::Global) != profile);
        let Some((open, original)) = open else {
            if profile {
                self.leave_override_yaml(true);
            }
            return profile;
        };
        let text = text.to_string();
        self.spawn(move |app| {
            if text != original {
                if let Err(e) = app.apply_override_yaml(&open, &text) {
                    let arg = if profile { "profile" } else { "global" };
                    return app.confirm_labeled(
                        "提示",
                        format!("{e}\n\n是否放弃更改？"),
                        "quick-edit-discard",
                        arg.into(),
                        ("", "", true),
                    );
                }
            }
            app.leave_override_yaml(profile);
        });
        true
    }

    pub(crate) fn quick_edit_discard(self: &Arc<Self>, which: &str) {
        match which {
            "rules" => self.close_rules_yaml(),
            "group" => self.close_group_yaml(),
            "profile" => self.leave_override_yaml(true),
            _ => self.leave_override_yaml(false),
        }
    }

    fn leave_override_yaml(self: &Arc<Self>, profile: bool) {
        self.override_yaml_closed();
        if profile {
            self.publish_pm();
            self.ui(|ui| {
                ui.set_editor_parent("".into());
                ui.set_profiles_page("pmore".into());
            });
        } else {
            self.ui(|ui| ui.set_tools_page("dns".into()));
        }
    }

    fn apply_override_yaml(self: &Arc<Self>, open: &Open, text: &str) -> Result<(), String> {
        match open {
            Open::Global => {
                let s = self.store.locked().state.settings.clone();
                let spec = &crate::overrides::DNS;
                let state = crate::settings_app::override_state(&s, "dns")
                    .cloned()
                    .unwrap_or_default();
                let next = self.read_override(spec, &state, text)?;
                self.update_settings(Effect::Reapply, move |s| s.dns_override = next);
            }
            Open::Profile(page) => {
                let spec = crate::profile_more_app::spec(page).ok_or_else(String::new)?;
                let o = self.overrides_now();
                let state = crate::profile_more_app::state_of(&o, page).clone();
                let next = self.read_override(spec, &state, text)?;
                self.edit_spec(page, move |_, st| *st = next);
            }
        }
        Ok(())
    }
}
