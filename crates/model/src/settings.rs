//! The settings: one document for all mice. The profiles, the programs that ask for them and the
//! macros are shared, and inside each profile every model of mouse has a part of its own. What the
//! engine and the drivers get is the [`Config`] of one mouse, from [`Settings::config_of`].
//!
//! As in a `Config`, unknown names are errors everywhere.
use crate::config::check_shared;
use crate::device::{OF_AN_ID, is_id};
use crate::mistakes::quoted;
use crate::{Action, ButtonId, Config, DESKTOP, DpiSettings, Lighting, Macro, Mouse};
use crate::{Problems, Profile, ProfileId};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// 1 was one configuration for each mouse, in a file of its own.
pub const SETTINGS_VERSION: u32 = 2;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub version: u32,
    /// When false the profile only changes by hand.
    pub auto_switch: bool,
    /// What a button of the mouse changes, the speed or the profile, is on the screen for a moment.
    /// Only in the file when it is switched off, so that a file without it says what is usual.
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub on_screen: bool,
    /// In the order in which they are shown and `NextProfile` goes through them. [`DESKTOP`] is
    /// always among them.
    pub profiles: Vec<SharedProfile>,
    #[serde(default)]
    pub macros: Vec<Macro>,
    /// By `Mouse::model`. Parts of mice that are not connected are kept as they are, right or wrong,
    /// and checked when the mouse is there.
    #[serde(default)]
    pub mice: BTreeMap<String, MousePart>,
}

/// What one model of mouse has, by the id of the profile. A profile that is missing is followed: see
/// [`Settings::follows`].
pub type MousePart = BTreeMap<ProfileId, MouseProfile>;

/// What a profile is for all mice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SharedProfile {
    pub id: ProfileId,
    pub name: String,
    /// Case-insensitive matches on the focused window's class, desktop file or process name.
    #[serde(default)]
    pub apps: Vec<String>,
}

/// What one model of mouse has in one profile. The fields are those of [`Profile`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MouseProfile {
    #[serde(default)]
    pub dpi: Option<DpiSettings>,
    #[serde(default)]
    pub report_rate_hz: Option<u16>,
    #[serde(default)]
    pub lighting: Option<Lighting>,
    #[serde(default)]
    pub buttons: BTreeMap<ButtonId, Action>,
    #[serde(default)]
    pub shift_buttons: BTreeMap<ButtonId, Action>,
    /// Only in the file when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold_key: Option<u16>,
}

/// What is wrong with such a name in [`Settings::mice`].
pub fn not_a_model(name: &str) -> String {
    let name = quoted(name);
    format!("'{name}' cannot be the name of a mouse, which has only {OF_AN_ID}")
}

fn yes() -> bool {
    true
}

fn is_yes(on: &bool) -> bool {
    *on
}

/// Only "Desktop", and nothing for any mouse.
impl Default for Settings {
    fn default() -> Self {
        Settings {
            version: SETTINGS_VERSION,
            auto_switch: true,
            on_screen: true,
            profiles: vec![SharedProfile {
                id: DESKTOP,
                name: "Desktop".into(),
                apps: vec![],
            }],
            macros: vec![],
            mice: BTreeMap::new(),
        }
    }
}

impl MouseProfile {
    /// The mouse does in it what it does without us.
    pub fn is_untouched(&self) -> bool {
        // Without `..`: a new setting that is forgotten here would be saved and do nothing.
        let MouseProfile {
            dpi,
            report_rate_hz,
            lighting,
            buttons,
            shift_buttons,
            hold_key,
        } = self;
        let mut actions = buttons.values().chain(shift_buttons.values());
        dpi.is_none()
            && report_rate_hz.is_none()
            && lighting.is_none()
            && hold_key.is_none()
            && actions.all(|a| *a == Action::Default)
    }

    fn forget(&mut self, gone: &Action) {
        self.buttons.retain(|_, a| a != gone);
        self.shift_buttons.retain(|_, a| a != gone);
    }
}

impl Settings {
    pub fn profile(&self, id: &ProfileId) -> Option<&SharedProfile> {
        self.profiles.iter().find(|p| p.id == *id)
    }

    // One mouse in one profile

    /// What this mouse uses in this profile: its own, or what it has in "Desktop".
    pub fn mouse_profile(&self, model: &str, profile: &ProfileId) -> MouseProfile {
        let mouse = self.mice.get(model);
        let part = mouse.and_then(|m| m.get(profile).or_else(|| m.get(&DESKTOP)));
        part.cloned().unwrap_or_default()
    }

    /// The mouse has nothing of its own in this profile: it uses what it has in "Desktop", also when
    /// that changes. "Desktop" itself follows nothing.
    pub fn follows(&self, model: &str, profile: &ProfileId) -> bool {
        let has_own = |m: &MousePart| m.contains_key(profile);
        *profile != DESKTOP && !self.mice.get(model).is_some_and(has_own)
    }

    /// To change what this mouse has in this profile. If it followed "Desktop" it gets a copy, and is
    /// independent from now on.
    pub fn change(&mut self, model: &str, profile: &ProfileId) -> &mut MouseProfile {
        let copy = self.mouse_profile(model, profile);
        let mouse = self.mice.entry(model.into()).or_default();
        mouse.entry(profile.clone()).or_insert(copy)
    }

    /// Back to following "Desktop". Nothing happens for "Desktop" itself.
    pub fn follow(&mut self, model: &str, profile: &ProfileId) {
        if let Some(mouse) = self.mice.get_mut(model).filter(|_| *profile != DESKTOP) {
            mouse.remove(profile);
        }
    }

    // What concerns every mouse, connected or not

    /// With whatever the mice have in it. The buttons that choose it do their normal job again.
    /// "Desktop" stays.
    pub fn remove_profile(&mut self, id: &ProfileId) {
        if *id == DESKTOP {
            return;
        }
        self.profiles.retain(|p| p.id != *id);
        for mouse in self.mice.values_mut() {
            mouse.remove(id);
        }
        self.forget(&Action::SelectProfile { id: id.clone() });
    }

    /// The buttons that play it do their normal job again.
    pub fn remove_macro(&mut self, id: &str) {
        self.macros.retain(|m| m.id != id);
        self.forget(&Action::Macro { id: id.into() });
    }

    fn forget(&mut self, gone: &Action) {
        let parts = self.mice.values_mut().flat_map(|m| m.values_mut());
        parts.for_each(|p| p.forget(gone));
    }

    // For the engine and the drivers

    /// The configuration of one mouse. `None`: nothing was changed for it, in any profile, so it is
    /// only looked at. That is also so when the last change is taken back.
    ///
    /// Of the macros it has only those that its buttons play. So a change of another one does not
    /// interrupt this mouse, and one with a key that only another mouse has is no mistake here.
    pub fn config_of(&self, model: &str) -> Option<Config> {
        let mut parts = self.mice.get(model)?.values();
        if parts.all(MouseProfile::is_untouched) {
            return None;
        }
        Some(self.config_anyway(model))
    }

    /// Nothing may be changed for this mouse, but it has a button for the next profile and there is
    /// one. Without us the button would go through other profiles, which are stored in the mouse.
    pub fn has_work_for(&self, mouse: &Mouse) -> bool {
        self.profiles.len() > 1 && mouse.has_profile_button()
    }

    /// As `config_of`, also if nothing was changed.
    pub fn config_anyway(&self, model: &str) -> Config {
        let profile = |shared: &SharedProfile| {
            let own = self.mouse_profile(model, &shared.id);
            Profile {
                id: shared.id.clone(),
                name: shared.name.clone(),
                dpi: own.dpi,
                report_rate_hz: own.report_rate_hz,
                lighting: own.lighting,
                buttons: own.buttons,
                shift_buttons: own.shift_buttons,
                hold_key: own.hold_key,
            }
        };
        let profiles: Vec<_> = self.profiles.iter().map(profile).collect();
        let layers = profiles.iter().flat_map(|p| [&p.buttons, &p.shift_buttons]);
        let played: BTreeSet<_> = layers
            .flat_map(|layer| layer.values())
            .filter_map(|a| match a {
                Action::Macro { id } => Some(id),
                _ => None,
            })
            .collect();
        let is_played = |m: &&Macro| played.contains(&m.id);
        let macros = self.macros.iter().filter(is_played).cloned().collect();
        Config {
            default_profile: DESKTOP,
            macros,
            profiles,
        }
    }

    // Checks

    /// Of what is shared, and of the names of the mice. A mistake in it is one for every mouse. Those
    /// in the part of one mouse are found by [`Settings::check_mouse`] and do not concern the others.
    pub fn check(&self) -> Result<(), Problems> {
        let mut bad = vec![];
        if self.version != SETTINGS_VERSION {
            bad.push(format!("version must be {SETTINGS_VERSION}"));
        }
        if self.profile(&DESKTOP).is_none() {
            bad.push(format!("the profile '{DESKTOP}' does not exist"));
        }
        check_shared(self.profiles.iter().map(|p| &p.id), &self.macros, &mut bad);
        let mut owner = BTreeMap::new();
        for SharedProfile { id, name, apps } in &self.profiles {
            for app in apps {
                if app.trim().is_empty() {
                    bad.push(format!("{name}: an app without a name"));
                }
                if *owner.entry(app.to_lowercase()).or_insert(id) != id {
                    bad.push(format!("the app '{app}' is in two profiles"));
                }
            }
        }
        let odd = self.mice.keys().filter(|model| !is_id(model));
        bad.extend(odd.map(|model| not_a_model(model)));
        Problems::none_or(bad)
    }

    /// Whether this mouse can be used with its part.
    pub fn check_mouse(&self, mouse: &Mouse) -> Result<(), Problems> {
        let model = mouse.model();
        let mut bad = vec![];
        for id in self.mice.get(&model).into_iter().flat_map(|m| m.keys()) {
            if self.profile(id).is_none() {
                bad.push(format!("profile '{id}' does not exist"));
            }
        }
        if let Some(Err(Problems(found))) = self.config_of(&model).map(|c| c.validate(mouse)) {
            bad.extend(found);
        }
        Problems::none_or(bad)
    }

    /// Whether these may take the place of `before` while these mice are connected. What was wrong
    /// already is no reason to refuse a change of something else. That includes all that a mouse has
    /// if nobody could ask it yet what it can do.
    pub fn check_change<'a>(
        &self,
        before: &Settings,
        mice: impl IntoIterator<Item = &'a Mouse>,
    ) -> Result<(), Problems> {
        self.check()?;
        let mut bad = vec![];
        for mouse in mice {
            let model = mouse.model();
            let problems = |of: &Settings| of.check_mouse(mouse).err().map_or(vec![], |p| p.0);
            let (old, new) = (problems(before), problems(self));
            // The name of a profile is in the words, and may be what was changed.
            let is_worse = match self.mice.get(&model) == before.mice.get(&model) {
                true => new.len() > old.len(),
                false => new.iter().any(|p| !old.contains(p)),
            };
            if is_worse {
                bad.extend(new);
            }
        }
        Problems::none_or(bad)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Bus, Buttons, Capabilities, MacroMode, MacroStep, MouseId, Path};

    fn mouse(product: u16, last_button: u16) -> Mouse {
        let id = MouseId {
            bus: Bus::Usb,
            vendor: 0x1234,
            product,
            child: None,
        };
        let buttons = Buttons {
            path: Path::Generic,
            remappable: (0x111..=last_button).map(ButtonId::Linux).collect(),
        };
        Mouse {
            id,
            name: "Some mouse".into(),
            spec: None,
            capabilities: Capabilities {
                buttons: Some(buttons),
                ..Capabilities::default()
            },
        }
    }

    const MOUSE: &str = "usb-1234-0001";
    const OTHER: &str = "usb-1234-0002";

    fn back() -> ButtonId {
        ButtonId::Linux(0x113)
    }

    fn plays(id: &str) -> Action {
        Action::Macro { id: id.into() }
    }

    fn a_macro(id: &str, key: u16) -> Macro {
        Macro {
            id: id.into(),
            name: id.into(),
            mode: MacroMode::Once,
            steps: vec![MacroStep::KeyDown { key }],
        }
    }

    /// "Desktop" and "Game", and the back button of `MOUSE` is switched off in the first.
    fn with_a_game() -> Settings {
        let mut settings = Settings::default();
        settings.profiles.push(SharedProfile {
            id: "game".into(),
            name: "Game".into(),
            apps: vec!["game".into()],
        });
        let desktop = settings.change(MOUSE, &DESKTOP);
        desktop.buttons.insert(back(), Action::Disabled);
        settings
    }

    fn problems(result: Result<(), Problems>) -> Vec<String> {
        result.err().map_or(vec![], |p| p.0)
    }

    #[test]
    fn the_name_of_a_model() {
        assert_eq!(mouse(1, 0x114).model(), MOUSE);
        let spec = crate::device::named("g502-x-plus").unwrap();
        let known = Mouse {
            spec: Some(spec),
            ..mouse(1, 0x114)
        };
        assert_eq!(known.model(), "g502-x-plus");
    }

    #[test]
    fn it_reads_what_it_writes_and_nothing_misspelled() {
        let mut settings = with_a_game();
        settings.macros.push(a_macro("m", 30));
        let game = settings.change(MOUSE, &"game".into());
        game.report_rate_hz = Some(1000);
        game.dpi = Some(DpiSettings {
            stages: vec![800],
            active: 0,
            shift: 400,
        });
        let text = toml::to_string(&settings).unwrap();
        assert!(text.contains("[mice.usb-1234-0001.game.dpi]"), "{text}");
        assert_eq!(toml::from_str::<Settings>(&text).unwrap(), settings);
        let good = serde_json::to_value(&settings).unwrap();
        for place in ["", "/profiles/0", "/mice/usb-1234-0001/game"] {
            let mut bad = good.clone();
            bad.pointer_mut(place).unwrap()["button"] = 1.into();
            assert!(serde_json::from_value::<Settings>(bad).is_err(), "{place}");
        }
    }

    #[test]
    fn a_mouse_for_which_nothing_was_changed_has_no_configuration() {
        let mut settings = with_a_game();
        assert_eq!(settings.config_of(OTHER), None);
        assert!(settings.config_of(MOUSE).is_some());
        // It has a part, with nothing in it.
        settings.change(OTHER, &"game".into());
        settings.change(OTHER, &DESKTOP);
        assert_eq!(settings.config_of(OTHER), None);
        let desktop = settings.change(MOUSE, &DESKTOP);
        desktop.buttons.insert(back(), Action::Default);
        assert_eq!(settings.config_of(MOUSE), None);
        // In any profile.
        settings.change(MOUSE, &"game".into()).report_rate_hz = Some(500);
        assert!(settings.config_of(MOUSE).is_some());
    }

    #[test]
    fn a_profile_without_its_own_follows_desktop_until_it_is_changed() {
        let mut settings = with_a_game();
        let buttons = |s: &Settings, id: ProfileId| {
            let config = s.config_of(MOUSE).unwrap();
            config.profile(&id).unwrap().buttons.clone()
        };
        assert!(settings.follows(MOUSE, &"game".into()) && !settings.follows(MOUSE, &DESKTOP));
        assert_eq!(buttons(&settings, "game".into())[&back()], Action::Disabled);
        let desktop = settings.change(MOUSE, &DESKTOP);
        desktop.buttons.insert(back(), Action::GShift);
        assert_eq!(buttons(&settings, "game".into())[&back()], Action::GShift);

        let right = ButtonId::Linux(0x111);
        let game = settings.change(MOUSE, &"game".into());
        assert_eq!(game.buttons[&back()], Action::GShift, "it begins as a copy");
        game.buttons.insert(right.clone(), Action::Disabled);
        assert!(!settings.follows(MOUSE, &"game".into()));
        settings.change(MOUSE, &DESKTOP).buttons.clear();
        assert_eq!(buttons(&settings, "game".into()).len(), 2);
        assert_eq!(buttons(&settings, DESKTOP).len(), 0);

        settings.follow(MOUSE, &DESKTOP);
        assert!(settings.mice[MOUSE].contains_key(&DESKTOP));
        settings.follow(MOUSE, &"game".into());
        assert!(settings.follows(MOUSE, &"game".into()));
        assert_eq!(settings.config_of(MOUSE), None);
    }

    /// The key that opens the second actions belongs to each profile, as the button for them does.
    #[test]
    fn a_key_to_hold() {
        let mut settings = with_a_game();
        let old = toml::to_string(&settings).unwrap();
        assert!(!old.contains("hold_key"), "{old}");
        assert_eq!(toml::from_str::<Settings>(&old).unwrap(), settings);

        settings.change(MOUSE, &"game".into()).hold_key = Some(66);
        let text = toml::to_string(&settings).unwrap();
        assert_eq!(toml::from_str::<Settings>(&text).unwrap(), settings);
        let config = settings.config_of(MOUSE).unwrap();
        let key = |id: ProfileId| config.profile(&id).unwrap().hold_key;
        assert_eq!((key(DESKTOP), key("game".into())), (None, Some(66)));
        settings.check_mouse(&mouse(1, 0x114)).unwrap();
        // A, Shift, Caps Lock, and none at all.
        for wrong in [30, 42, 58, 0] {
            settings.change(MOUSE, &"game".into()).hold_key = Some(wrong);
            assert_eq!(problems(settings.check_mouse(&mouse(1, 0x114))).len(), 1);
        }
        // Alone it is a change, as a button to hold is: the desktop is asked at once.
        settings = Settings::default();
        settings.change(MOUSE, &DESKTOP).hold_key = Some(66);
        assert!(settings.config_of(MOUSE).is_some());
    }

    #[test]
    fn what_is_shared_is_in_every_configuration() {
        let mut settings = with_a_game();
        settings.macros = vec![a_macro("used", 30), a_macro("not used", 31)];
        let game = settings.change(MOUSE, &"game".into());
        game.shift_buttons.insert(back(), plays("used"));
        let config = settings.config_of(MOUSE).unwrap();
        assert_eq!(config.default_profile, DESKTOP);
        assert_eq!(config.macros, [a_macro("used", 30)]);
        let profiles: Vec<_> = config.profiles.iter().map(|p| (&p.id, &p.name)).collect();
        let wanted: Vec<_> = settings.profiles.iter().map(|p| (&p.id, &p.name)).collect();
        assert_eq!(profiles, wanted);
        config.validate(&mouse(1, 0x114)).unwrap();
    }

    /// Whoever compares two of them decides whether a mouse is told, which ends its macros.
    #[test]
    fn what_concerns_no_mouse_is_no_other_configuration() {
        let mut settings = with_a_game();
        settings.macros = vec![a_macro("used", 30)];
        let game = settings.change(MOUSE, &"game".into());
        game.shift_buttons.insert(back(), plays("used"));
        let config = settings.config_of(MOUSE);
        settings.auto_switch = false;
        settings.on_screen = false;
        settings.profiles[1].name = "Work".into();
        settings.profiles[1].apps.push("mail".into());
        settings.macros[0].name = "Other".into();
        assert_eq!(settings.config_of(MOUSE), config);
        let mut other = settings.clone();
        other.macros[0].mode = MacroMode::Toggle;
        assert_ne!(other.config_of(MOUSE), config);
        settings.profiles.swap(0, 1);
        assert_ne!(settings.config_of(MOUSE), config, "the next profile");
    }

    #[test]
    fn what_is_removed_is_gone_for_every_mouse() {
        let mut settings = with_a_game();
        settings.macros.push(a_macro("m", 30));
        let chooses = Action::SelectProfile { id: "game".into() };
        for model in [MOUSE, OTHER] {
            settings.change(model, &"game".into());
            let desktop = settings.change(model, &DESKTOP);
            desktop.buttons.insert(back(), chooses.clone());
            desktop.shift_buttons.insert(back(), plays("m"));
        }
        settings.remove_macro("m");
        settings.remove_profile(&"game".into());
        settings.remove_profile(&DESKTOP);
        assert_eq!(settings.profiles, Settings::default().profiles);
        assert!(settings.macros.is_empty());
        for model in [MOUSE, OTHER] {
            let part = BTreeMap::from([(DESKTOP.to_owned(), MouseProfile::default())]);
            assert_eq!(settings.mice[model], part);
        }
    }

    #[test]
    fn mistakes_in_what_is_shared() {
        let wrong = |change: fn(&mut Settings)| {
            let mut settings = with_a_game();
            settings.check().unwrap();
            change(&mut settings);
            let found = problems(settings.check());
            assert_eq!(found.len(), 1, "{found:?}");
            assert!(settings.check_change(&with_a_game(), []).is_err());
        };
        wrong(|s| s.version = 1);
        wrong(|s| drop(s.profiles.remove(0)));
        wrong(|s| s.profiles[1].id = DESKTOP);
        wrong(|s| s.profiles[0].apps.push("GAME".into()));
        wrong(|s| s.profiles[0].apps.push(" ".into()));
        wrong(|s| s.macros = vec![a_macro("m", 30), a_macro("m", 31)]);
        // They become names of files.
        wrong(|s| s.change("../../x", &DESKTOP).report_rate_hz = Some(500));
        wrong(|s| s.change("/x", &DESKTOP).report_rate_hz = Some(500));
        wrong(|s| s.change("", &DESKTOP).report_rate_hz = Some(500));
        wrong(|s| s.change(&"x".repeat(201), &DESKTOP).report_rate_hz = Some(500));
        wrong(|s| {
            let steps = vec![];
            s.macros = vec![Macro {
                steps,
                ..a_macro("m", 30)
            }];
        });
    }

    #[test]
    fn a_mistake_in_one_mouse_does_not_concern_the_others() {
        let mice = [mouse(1, 0x114), mouse(2, 0x114)];
        let good = with_a_game();
        let mut wrong = good.clone();
        wrong.change(MOUSE, &"gone".into());
        let left = ButtonId::Linux(0x110);
        let game = wrong.change(MOUSE, &"game".into());
        game.buttons.insert(left, Action::Disabled);
        wrong.check().unwrap();
        assert_eq!(problems(wrong.check_mouse(&mice[0])).len(), 2);
        wrong.check_mouse(&mice[1]).unwrap();

        // It cannot be brought in while the mouse is there to say so.
        assert!(wrong.check_change(&good, &mice).is_err());
        wrong.check_change(&good, &mice[1..]).unwrap();
        // Once it is there, by hand, everything else can be changed, and it can be taken away.
        let mut other = wrong.clone();
        other.profiles[1].name = "Another name".into();
        let part = other.change(OTHER, &DESKTOP);
        part.buttons.insert(back(), Action::Disabled);
        other.check_change(&wrong, &mice).unwrap();
        good.check_change(&wrong, &mice).unwrap();
        other.change(MOUSE, &DESKTOP).report_rate_hz = Some(1);
        assert!(other.check_change(&wrong, &mice).is_err());
        // One mistake in the place of two others.
        let mut other = wrong.clone();
        other.mice.remove(MOUSE);
        other.change(MOUSE, &DESKTOP).report_rate_hz = Some(1);
        assert!(other.check_change(&wrong, &mice).is_err());
    }

    /// Such as one that has slept since the computer was started.
    #[test]
    fn a_mouse_that_nobody_could_ask_does_not_stand_in_the_way() {
        let asleep = Mouse {
            capabilities: Capabilities::default(),
            ..mouse(1, 0x114)
        };
        let mut before = with_a_game();
        before.change(MOUSE, &"game".into());
        let mut after = before.clone();
        after.remove_profile(&"game".into());
        after.check_change(&before, [&asleep]).unwrap();
        // But nothing begins without knowing.
        let nothing = Settings::default();
        assert!(after.check_change(&nothing, [&asleep]).is_err());
    }

    /// Its key is one that only the mouse with the sixth button has.
    #[test]
    fn a_shared_macro_is_checked_where_it_is_played() {
        let mice = [mouse(1, 0x11a), mouse(2, 0x114)];
        let mut settings = with_a_game();
        settings.macros.push(a_macro("m", 30));
        for model in [MOUSE, OTHER] {
            let desktop = settings.change(model, &DESKTOP);
            desktop.buttons.insert(back(), plays("m"));
        }
        let mut changed = settings.clone();
        changed.macros[0] = a_macro("m", 0x11a);
        assert_eq!(problems(changed.check_change(&settings, &mice)).len(), 1);
        changed.mice.remove(OTHER);
        changed.check_change(&settings, &mice).unwrap();
    }
}
