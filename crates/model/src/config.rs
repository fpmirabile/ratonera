//! The configuration of one mouse, which is what the engine and the drivers get. It is worked out from
//! the settings (`Settings::config_of`), where profiles and macros are shared by all mice. What
//! concerns no mouse, such as the programs of a profile, is not in it. Unknown names are errors
//! everywhere in it: a misspelled one would be a setting that silently does nothing.
use crate::{
    ButtonId, DESKTOP, HoldKey, Lifetime, Lighting, Mouse, MouseButton, Problems, ProfileId,
};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_DPI_STAGES: usize = 5;
pub const MAX_MACRO_STEPS: usize = 500;
/// For all the delays of one round together.
pub const MAX_MACRO_MS: u64 = 60_000;
pub const MAX_MACRO_TIMES: u16 = 1000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    /// What the button does out of the box; see `Mouse::stock`.
    #[default]
    #[serde(deserialize_with = "no_fields")]
    Default,
    #[serde(deserialize_with = "no_fields")]
    Disabled,
    Mouse {
        button: MouseButton,
    },
    /// `key` is a Linux key code, a `BTN_` one included; modifiers are codes held around it.
    Key {
        key: u16,
        #[serde(default)]
        modifiers: Vec<u16>,
    },
    Macro {
        id: String,
    },
    /// The shift layer (`Profile::shift_buttons`) while held.
    #[serde(deserialize_with = "no_fields")]
    GShift,
    #[serde(deserialize_with = "no_fields")]
    DpiUp,
    #[serde(deserialize_with = "no_fields")]
    DpiDown,
    #[serde(deserialize_with = "no_fields")]
    DpiCycle,
    /// Uses `DpiSettings::shift` while held.
    #[serde(deserialize_with = "no_fields")]
    DpiShift,
    #[serde(deserialize_with = "no_fields")]
    NextProfile,
    SelectProfile {
        id: ProfileId,
    },
    /// Held and moved, the mouse scrolls in both directions and the pointer stands still. Pressed and
    /// let go without moving, it is what the button does out of the box (`Mouse::stock`).
    #[serde(deserialize_with = "no_fields")]
    MoveToScroll,
    Launch {
        program: String,
        #[serde(default)]
        args: Vec<String>,
    },
}

impl Action {
    /// It needs steps to change between: `Profile::dpi`.
    pub fn changes_dpi(&self) -> bool {
        match self {
            Action::DpiUp | Action::DpiDown | Action::DpiCycle | Action::DpiShift => true,
            Action::Default
            | Action::Disabled
            | Action::Mouse { .. }
            | Action::Key { .. }
            | Action::Macro { .. }
            | Action::GShift
            | Action::NextProfile
            | Action::SelectProfile { .. }
            | Action::MoveToScroll
            | Action::Launch { .. } => false,
        }
    }
}

/// Any number of buttons can play it, in every profile. It plays once at a time: they share it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Macro {
    pub id: String,
    /// For the person.
    pub name: String,
    pub mode: MacroMode,
    pub steps: Vec<MacroStep>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MacroMode {
    /// To its end, also when the button is released or the profile changes.
    Once,
    /// Again and again until the button is released.
    WhileHeld,
    /// Again and again until the button is pressed once more.
    Toggle,
    /// So many times, up to `MAX_MACRO_TIMES`. Pressing the button once more ends it sooner.
    Times(u16),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum MacroStep {
    KeyDown { key: u16 },
    KeyUp { key: u16 },
    MouseDown { button: MouseButton },
    MouseUp { button: MouseButton },
    Delay { ms: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DpiSettings {
    pub stages: Vec<u16>,
    pub active: usize,
    pub shift: u16,
}

/// The DPI step that a button chose last in a profile. It is no setting: the settings only say with
/// which step the profile begins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastStep {
    pub stage: usize,
    pub dpi: u16,
    /// The step that the settings had in use then. `None`: they had none, so it is one of the
    /// mouse's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instead_of: Option<u16>,
}

/// By the id of the profile.
pub type LastSteps = BTreeMap<ProfileId, LastStep>;

impl LastStep {
    /// Where it is now. `None` once the person has chosen another one in the settings, or when there
    /// is no such step any more. `set` is what the profile has, and `own` what the mouse has.
    pub fn stage(&self, set: Option<&DpiSettings>, own: Option<&DpiSettings>) -> Option<usize> {
        if !self.is_after(set) {
            return None;
        }
        let stages = &set.or(own)?.stages;
        // Two steps can have the same speed.
        let is_there = stages.get(self.stage) == Some(&self.dpi);
        let elsewhere = || stages.iter().position(|dpi| *dpi == self.dpi);
        is_there.then_some(self.stage).or_else(elsewhere)
    }

    /// With these settings of its profile it can still be the last word. Of the steps of the mouse
    /// itself nobody knows without asking it.
    pub fn counts(&self, set: Option<&DpiSettings>) -> bool {
        self.is_after(set) && set.is_none_or(|set| set.stages.contains(&self.dpi))
    }

    fn is_after(&self, set: Option<&DpiSettings>) -> bool {
        set.and_then(|set| set.stages.get(set.active)).copied() == self.instead_of
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub id: ProfileId,
    /// For the person.
    pub name: String,
    /// `None`: the mouse's own DPI and steps, as they were before it was taken over
    /// (`NativeMouse::own_dpi`), so its DPI buttons go on as before and the DPI of another profile
    /// does not stay behind. The same holds for the next two.
    #[serde(default)]
    pub dpi: Option<DpiSettings>,
    #[serde(default)]
    pub report_rate_hz: Option<u16>,
    /// If this mouse cannot do them, the profile is used without them:
    /// `Config::lights_left_out`.
    #[serde(default)]
    pub lighting: Option<Lighting>,
    #[serde(default)]
    pub buttons: BTreeMap<ButtonId, Action>,
    /// The shift layer, in force while a `GShift` button or `hold_key` is held. A button missing here
    /// does what `buttons` says; an explicit `Default` is the stock function.
    #[serde(default)]
    pub shift_buttons: BTreeMap<ButtonId, Action>,
    /// The code of a key of the keyboard that opens the shift layer too: one of `HOLD_KEYS`. The
    /// desktop tells when it is held, where it can.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold_key: Option<u16>,
}

/// Two are equal if a mouse has the same to do in both. The names of profiles and macros are only for
/// what the person reads, and another one is no reason to tell a mouse anything.
#[derive(Debug, Clone, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub default_profile: ProfileId,
    pub profiles: Vec<Profile>,
    #[serde(default)]
    pub macros: Vec<Macro>,
}

impl PartialEq for Config {
    fn eq(&self, other: &Self) -> bool {
        let without_names = |config: &Config| {
            let mut config = config.clone();
            config.profiles.iter_mut().for_each(|p| p.name.clear());
            config.macros.iter_mut().for_each(|m| m.name.clear());
            (config.default_profile, config.profiles, config.macros)
        };
        without_names(self) == without_names(other)
    }
}

/// Valid for every mouse, and assigns and sets nothing.
impl Default for Config {
    fn default() -> Self {
        Config {
            default_profile: DESKTOP,
            profiles: vec![Profile {
                id: DESKTOP,
                name: "Desktop".into(),
                dpi: None,
                report_rate_hz: None,
                lighting: None,
                buttons: BTreeMap::new(),
                shift_buttons: BTreeMap::new(),
                hold_key: None,
            }],
            macros: vec![],
        }
    }
}

impl Config {
    pub fn profile(&self, id: &ProfileId) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.id == *id)
    }

    /// The profiles whose lights this mouse cannot do, by name, and why. They are used without
    /// them, because nothing else in them depends on the lights.
    pub fn lights_left_out(&self, mouse: &Mouse) -> Vec<(&str, String)> {
        let why = |p: &Profile| mouse.cannot_light(p.lighting.as_ref()?);
        let profiles = self.profiles.iter();
        profiles
            .filter_map(|p| Some((p.name.as_str(), why(p)?)))
            .collect()
    }

    /// Rejects anything that could reach the mouse or the engine in a broken state.
    pub fn validate(&self, mouse: &Mouse) -> Result<(), Problems> {
        let mut bad = vec![];
        if self.profile(&self.default_profile).is_none() {
            bad.push(format!(
                "default profile '{}' does not exist",
                self.default_profile
            ));
        }
        check_shared(self.profiles.iter().map(|p| &p.id), &self.macros, &mut bad);
        for m in &self.macros {
            m.check_keys(mouse, &mut bad);
        }
        for p in &self.profiles {
            self.check_profile(p, mouse, &mut bad);
        }
        Problems::none_or(bad)
    }

    fn check_profile(&self, p: &Profile, mouse: &Mouse, bad: &mut Vec<String>) {
        let n = &p.name;
        let can = &mouse.capabilities;
        if let Some(dpi) = &p.dpi {
            if dpi.stages.is_empty() || dpi.stages.len() > MAX_DPI_STAGES {
                bad.push(format!("{n}: needs 1 to {MAX_DPI_STAGES} DPI stages"));
            } else if dpi.active >= dpi.stages.len() {
                bad.push(format!("{n}: active DPI stage out of range"));
            }
            match &can.dpi {
                None => bad.push(format!("{n}: the DPI of this mouse cannot be changed")),
                Some(s) if s.lifetime == Lifetime::Stored => bad.push(format!(
                    "{n}: this mouse stores its DPI, so it cannot change with the profile"
                )),
                Some(s) => {
                    for d in dpi.stages.iter().chain([&dpi.shift]) {
                        if !s.values.iter().any(|r| r.accepts(*d)) {
                            bad.push(format!("{n}: this mouse does not offer {d} DPI"));
                        }
                    }
                }
            }
        }
        if let Some(rate) = p.report_rate_hz {
            match &can.report_rates_hz {
                None => bad.push(format!(
                    "{n}: the polling rate of this mouse cannot be changed"
                )),
                Some(s) if s.lifetime == Lifetime::Stored => bad.push(format!(
                    "{n}: this mouse stores its polling rate, so it cannot change with the profile"
                )),
                Some(s) if !s.values.contains(&rate) => {
                    bad.push(format!("{n}: polling rate must be one of {:?}", s.values))
                }
                Some(_) => {}
            }
        }
        if let Some(lighting) = &p.lighting {
            lighting.check(n, bad);
        }
        if let Some(key) = p.hold_key.filter(|key| HoldKey::of(*key).is_none()) {
            bad.push(format!(
                "{n}: key code {key} cannot be held for the second actions"
            ));
        }
        for layer in [&p.buttons, &p.shift_buttons] {
            if !unique(layer.keys().map(|id| mouse.canonical(id))) {
                bad.push(format!("{n}: the same button is named in two ways"));
            }
            for (id, action) in layer {
                self.check_button(p, mouse, id, action, bad);
            }
        }
        if p.shift_buttons.values().any(|a| *a == Action::GShift) {
            bad.push(format!(
                "{n}: the button that is held for the second actions cannot be one of them"
            ));
        }
    }

    fn check_button(
        &self,
        p: &Profile,
        mouse: &Mouse,
        id: &ButtonId,
        action: &Action,
        bad: &mut Vec<String>,
    ) {
        let n = &p.name;
        if mouse.is_left(id) {
            if *action != Action::Default {
                bad.push(format!("{n}: the left click cannot be reassigned"));
            }
            return;
        }
        match &mouse.capabilities.buttons {
            None => bad.push(format!(
                "{n}: the buttons of this mouse cannot be reassigned"
            )),
            Some(b) if !b.remappable.contains(&mouse.canonical(id)) => bad.push(format!(
                "{n}: this mouse has no button '{id}' that can be reassigned"
            )),
            Some(_) => {}
        }
        match action {
            Action::Key { key, modifiers } => {
                for code in modifiers.iter().chain([key]) {
                    if !mouse.can_send(*code) {
                        bad.push(format!("{n}: button '{id}' cannot send key code {code}"));
                    }
                }
            }
            Action::Macro { id } if !self.macros.iter().any(|m| &m.id == id) => {
                bad.push(format!("{n}: macro '{id}' does not exist"));
            }
            Action::Launch { program, .. } if program.trim().is_empty() => {
                bad.push(format!("{n}: button '{id}' has no app to start"));
            }
            Action::SelectProfile { id } if self.profile(id).is_none() => {
                bad.push(format!("{n}: profile '{id}' does not exist"));
            }
            action if action.changes_dpi() && p.dpi.is_none() => {
                bad.push(format!(
                    "{n}: button '{id}' changes the DPI, but the profile has no DPI settings"
                ));
            }
            // Nothing more to ask of these. None left out with `_`: a new one has to be decided here.
            Action::Default
            | Action::Disabled
            | Action::Mouse { .. }
            | Action::Macro { .. }
            | Action::GShift
            | Action::DpiUp
            | Action::DpiDown
            | Action::DpiCycle
            | Action::DpiShift
            | Action::NextProfile
            | Action::SelectProfile { .. }
            | Action::MoveToScroll
            | Action::Launch { .. } => {}
        }
    }
}

/// What has nothing to do with the mouse: the ids of the profiles, and the macros.
pub(crate) fn check_shared<'a>(
    profiles: impl Iterator<Item = &'a ProfileId>,
    macros: &[Macro],
    bad: &mut Vec<String>,
) {
    if !unique(profiles) {
        bad.push("two profiles share an id".into());
    }
    if !unique(macros.iter().map(|m| &m.id)) {
        bad.push("two macros share an id".into());
    }
    for m in macros {
        m.check(bad);
    }
}

impl Macro {
    fn check_keys(&self, mouse: &Mouse, bad: &mut Vec<String>) {
        for step in &self.steps {
            if let MacroStep::KeyDown { key } | MacroStep::KeyUp { key } = step
                && !mouse.can_send(*key)
            {
                bad.push(format!("macro {}: cannot send key code {key}", self.name));
            }
        }
    }

    fn check(&self, bad: &mut Vec<String>) {
        let n = &self.name;
        if self.steps.len() > MAX_MACRO_STEPS {
            bad.push(format!(
                "macro {n}: more than {MAX_MACRO_STEPS} steps are not possible"
            ));
        }
        let ms: u64 = self
            .steps
            .iter()
            .map(|s| match s {
                MacroStep::Delay { ms } => u64::from(*ms),
                _ => 0,
            })
            .sum();
        if ms > MAX_MACRO_MS {
            bad.push(format!(
                "macro {n}: takes longer than {} seconds",
                MAX_MACRO_MS / 1000
            ));
        }
        if let MacroMode::Times(times) = self.mode
            && !(1..=MAX_MACRO_TIMES).contains(&times)
        {
            bad.push(format!("macro {n}: can play 1 to {MAX_MACRO_TIMES} times"));
        }
        let presses =
            |s: &MacroStep| matches!(s, MacroStep::KeyDown { .. } | MacroStep::MouseDown { .. });
        if self.steps.is_empty() {
            bad.push(format!("macro {n}: does nothing"));
        } else if self.mode != MacroMode::Once && !self.steps.iter().any(presses) {
            bad.push(format!("macro {n}: repeats without pressing anything"));
        }
    }
}

/// For variants without fields: there serde ignores `deny_unknown_fields` when the enum has a tag.
pub(crate) fn no_fields<'de, D: Deserializer<'de>>(input: D) -> Result<(), D::Error> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Nothing {}
    Nothing::deserialize(input).map(|Nothing {}| ())
}

pub(crate) fn unique<T: Ord>(items: impl Iterator<Item = T>) -> bool {
    let mut seen = BTreeSet::new();
    items.into_iter().all(|i| seen.insert(i))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::{self, DpiRange};
    use crate::{
        Bus, Buttons, Capabilities, LightEffect, LightKind, Lights, MouseId, Path, Rgb, Setting,
    };

    /// Any cheap mouse: nobody wrote a file for it and it has a sixth button.
    fn unknown() -> Mouse {
        Mouse {
            id: MouseId {
                bus: Bus::Bluetooth,
                vendor: 0x1234,
                product: 0x5678,
                child: None,
            },
            name: "Some mouse".into(),
            spec: None,
            capabilities: Capabilities {
                buttons: Some(Buttons {
                    path: Path::Generic,
                    remappable: (0x111..=0x115).map(ButtonId::Linux).collect(),
                }),
                ..Default::default()
            },
        }
    }

    fn g502() -> Mouse {
        let id = MouseId {
            bus: Bus::Usb,
            vendor: 0x046d,
            product: 0xc547,
            child: Some(0x4099),
        };
        let spec = device::find(&id).unwrap();
        Mouse {
            id,
            name: spec.name.clone(),
            capabilities: Capabilities {
                buttons: Some(Buttons {
                    path: Path::Native,
                    remappable: spec
                        .buttons
                        .iter()
                        .map(|b| b.id.clone())
                        .filter(|b| *b != "left".into())
                        .collect(),
                }),
                dpi: Some(Setting {
                    values: vec![DpiRange {
                        min: 100,
                        max: 25600,
                        step: 50,
                    }],
                    lifetime: Lifetime::Temporary,
                }),
                report_rates_hz: Some(Setting {
                    values: vec![500, 1000],
                    lifetime: Lifetime::Temporary,
                }),
                lights: Some(Setting {
                    values: Lights {
                        effects: [
                            LightKind::Off,
                            LightKind::Static,
                            LightKind::PerLed,
                            LightKind::Breathing,
                        ]
                        .into(),
                        each: spec.leds.iter().map(|l| l.id).collect(),
                        idle_off_from_s: None,
                    },
                    lifetime: Lifetime::Temporary,
                }),
            },
            spec: Some(spec),
        }
    }

    fn key(key: u16) -> Action {
        Action::Key {
            key,
            modifiers: vec![],
        }
    }

    fn with(f: impl FnOnce(&mut Profile)) -> Config {
        let mut c = Config::default();
        f(&mut c.profiles[0]);
        c
    }

    fn dpi() -> DpiSettings {
        DpiSettings {
            stages: vec![800, 1600],
            active: 0,
            shift: 400,
        }
    }

    fn problems(c: &Config, m: &Mouse) -> Vec<String> {
        c.validate(m).err().map_or(vec![], |p| p.0)
    }

    #[test]
    fn default_config_fits_every_mouse() {
        let mut bare = unknown();
        bare.capabilities = Capabilities::default();
        for m in [unknown(), g502(), bare] {
            Config::default().validate(&m).unwrap();
        }
    }

    #[test]
    fn round_trips_as_json_and_toml() {
        let c = with(|p| {
            p.buttons.insert("back".into(), key(30));
            p.buttons.insert(ButtonId::Linux(277), Action::Disabled);
            p.dpi = Some(dpi());
        });
        let json = serde_json::to_string(&c).unwrap();
        assert!(json.contains("\"back\"") && json.contains("\"linux:277\""));
        assert_eq!(serde_json::from_str::<Config>(&json).unwrap(), c);
        assert_eq!(
            toml::from_str::<Config>(&toml::to_string(&c).unwrap()).unwrap(),
            c
        );
    }

    #[test]
    fn one_configuration_by_linux_code_fits_known_and_unknown_mice() {
        let c = with(|p| {
            p.buttons.insert("linux:275".into(), key(30));
        });
        c.validate(&unknown()).unwrap();
        c.validate(&g502()).unwrap();
        assert_eq!(g502().canonical(&"linux:275".into()), "back".into());
        assert_eq!(
            unknown().canonical(&"linux:275".into()),
            ButtonId::Linux(275)
        );
    }

    #[test]
    fn unknown_buttons_and_double_names_are_rejected() {
        let c = with(|p| {
            p.buttons.insert("linux:275".into(), key(30));
            p.buttons.insert("back".into(), key(31));
        });
        assert_eq!(problems(&c, &g502()).len(), 1);
        // Without a device file `back` means nothing.
        assert_eq!(problems(&c, &unknown()).len(), 1);
        let c = with(|p| {
            p.buttons.insert("linux:nonsense".into(), key(30));
        });
        assert_eq!(problems(&c, &unknown()).len(), 1);
    }

    #[test]
    fn another_spelling_is_not_the_same_button() {
        let mut c = toml::Table::try_from(Config::default()).unwrap();
        let buttons = r#"
            "linux:275" = { type = "disabled" }
            "linux:0275" = { type = "g_shift" }
            "linux:+276" = { type = "disabled" }
        "#;
        let buttons = buttons.parse::<toml::Table>().unwrap();
        c["profiles"][0]["buttons"] = buttons.into();
        let c: Config = c.try_into().unwrap();
        assert_eq!(c.profiles[0].buttons.len(), 3);
        assert_eq!(problems(&c, &g502()).len(), 2);
    }

    /// A misspelled name would otherwise be a setting that silently does nothing.
    #[test]
    fn a_name_that_does_not_exist_is_an_error_everywhere() {
        let mut c = with(|p| {
            p.dpi = Some(dpi());
            p.lighting = Some(Lighting {
                effect: LightEffect::Static {
                    color: Rgb::default(),
                },
                brightness: 50,
                idle_off_s: 0,
            });
            p.buttons.insert("back".into(), key(30));
            p.shift_buttons.insert("back".into(), Action::Disabled);
        });
        c.macros.push(Macro {
            id: "m".into(),
            name: "M".into(),
            mode: MacroMode::Once,
            steps: vec![MacroStep::Delay { ms: 1 }],
        });
        let good = serde_json::to_value(&c).unwrap();
        assert_eq!(
            good["profiles"][0]["shift_buttons"]["back"]["type"],
            "disabled"
        );
        assert_eq!(serde_json::from_value::<Config>(good.clone()).unwrap(), c);
        for place in [
            "",
            "/profiles/0",
            "/profiles/0/dpi",
            "/profiles/0/lighting",
            "/profiles/0/lighting/effect",
            "/profiles/0/lighting/effect/color",
            "/profiles/0/buttons/back",
            "/profiles/0/shift_buttons/back",
            "/macros/0",
            "/macros/0/steps/0",
        ] {
            let mut bad = good.clone();
            bad.pointer_mut(place).unwrap()["shift_button"] = 1.into();
            let read = serde_json::from_value::<Config>(bad);
            assert!(read.is_err(), "in '{place}'");
        }
    }

    #[test]
    fn actions_without_fields() {
        use Action::*;
        for action in [
            Default,
            Disabled,
            GShift,
            DpiUp,
            DpiDown,
            DpiCycle,
            DpiShift,
            NextProfile,
            MoveToScroll,
        ] {
            let mut json = serde_json::to_value(&action).unwrap();
            assert_eq!(
                serde_json::from_value::<Action>(json.clone()).unwrap(),
                action
            );
            json["key"] = 30.into();
            assert!(
                serde_json::from_value::<Action>(json).is_err(),
                "{action:?}"
            );
        }
        let off = |text| serde_json::from_str::<LightEffect>(text);
        assert_eq!(off(r#"{"type":"off"}"#).unwrap(), LightEffect::Off);
        assert!(off(r#"{"type":"off","period_ms":1}"#).is_err());
        assert!(off(r#"{"type":"signature","period_ms":1}"#).is_err());
    }

    /// Files from before a wave could run the other way round, and a file with one that does not
    /// is still written as before.
    #[test]
    fn a_wave_without_a_direction() {
        let old = r#"{"type":"wave","period_ms":4000}"#;
        let wave = |reverse| LightEffect::Wave {
            period_ms: 4000,
            reverse,
        };
        assert_eq!(
            serde_json::from_str::<LightEffect>(old).unwrap(),
            wave(false)
        );
        assert_eq!(serde_json::to_string(&wave(false)).unwrap(), old);
        for effect in [wave(true), LightEffect::Signature] {
            let c = lit(effect);
            let text = toml::to_string(&c).unwrap();
            assert_eq!(toml::from_str::<Config>(&text).unwrap(), c, "{text}");
        }
    }

    #[test]
    fn left_click_cannot_be_reassigned_by_any_name_or_layer() {
        for (m, name) in [
            (g502(), "left"),
            (g502(), "linux:272"),
            (unknown(), "linux:272"),
        ] {
            for shifted in [false, true] {
                let set = |a: Action| {
                    with(|p| {
                        let layer = if shifted {
                            &mut p.shift_buttons
                        } else {
                            &mut p.buttons
                        };
                        layer.insert(name.into(), a);
                    })
                };
                assert_eq!(problems(&set(Action::Disabled), &m).len(), 1);
                set(Action::Default).validate(&m).unwrap();
            }
        }
    }

    #[test]
    fn stock_function_of_each_kind_of_button() {
        let m = g502();
        assert_eq!(
            m.stock(&"linux:275".into()),
            Action::Mouse {
                button: MouseButton::Back
            }
        );
        assert_eq!(m.stock(&"dpi_up".into()), Action::DpiUp);
        assert_eq!(unknown().stock(&ButtonId::Linux(279)), key(279));
        assert_eq!(unknown().stock(&"what".into()), Action::Disabled);
    }

    #[test]
    fn stored_and_missing_settings_stay_out_of_profiles() {
        let c = with(|p| {
            p.dpi = Some(dpi());
            p.report_rate_hz = Some(1000);
        });
        let mut m = g502();
        c.validate(&m).unwrap();
        m.capabilities.dpi.as_mut().unwrap().lifetime = Lifetime::Stored;
        m.capabilities.report_rates_hz = None;
        assert_eq!(problems(&c, &m).len(), 2);
    }

    #[test]
    fn every_problem_is_reported_at_once() {
        let mut c = with(|p| {
            p.dpi = Some(DpiSettings {
                stages: vec![99],
                active: 1,
                shift: 400,
            });
            p.report_rate_hz = Some(300);
            p.buttons
                .insert("back".into(), Action::Macro { id: "x".into() });
            p.shift_buttons.insert("back".into(), Action::GShift);
        });
        c.default_profile = "gone".into();
        c.macros.push(Macro {
            id: "m".into(),
            name: "M".into(),
            mode: MacroMode::Toggle,
            steps: vec![MacroStep::Delay { ms: 60_001 }],
        });
        assert_eq!(problems(&c, &g502()).len(), 8, "{:?}", c.validate(&g502()));
    }

    #[test]
    fn keys_that_would_do_nothing_are_rejected() {
        let c = |action| {
            with(|p| {
                p.buttons.insert("linux:275".into(), action);
            })
        };
        // The unknown mouse has 277 itself, and everyone has the side buttons.
        for good in [1, 30, 248, 272, 277, 279] {
            c(key(good)).validate(&unknown()).unwrap();
        }
        for bad in [0, 99, 116, 142, 143, 205, 249, 280, 768] {
            assert_eq!(problems(&c(key(bad)), &unknown()).len(), 1, "{bad}");
        }
        let modifiers = vec![29, 116];
        assert_eq!(
            problems(&c(Action::Key { key: 30, modifiers }), &unknown()).len(),
            1
        );
        let mut c = Config::default();
        c.macros.push(Macro {
            id: "m".into(),
            name: "M".into(),
            mode: MacroMode::Once,
            steps: vec![MacroStep::KeyDown { key: 116 }],
        });
        assert_eq!(problems(&c, &g502()).len(), 1);
    }

    #[test]
    fn settings_that_would_do_nothing_are_rejected() {
        let one = |c: Config, part: &str| {
            let found = problems(&c, &g502());
            assert!(found.len() == 1 && found[0].contains(part), "{found:?}");
        };
        let launch = |program: &str| {
            let (program, args) = (program.into(), vec![]);
            with(|p| {
                let action = Action::Launch { program, args };
                p.buttons.insert("back".into(), action);
            })
        };
        launch("sh").validate(&g502()).unwrap();
        one(launch(""), "no app");

        for mode in [MacroMode::Once, MacroMode::Toggle, MacroMode::WhileHeld] {
            let mut c = Config::default();
            c.macros.push(Macro {
                id: "m".into(),
                name: "M".into(),
                mode,
                steps: vec![],
            });
            one(c, "does nothing");
        }
    }

    fn lit(effect: LightEffect) -> Config {
        with(|p| {
            p.lighting = Some(Lighting {
                effect,
                brightness: 50,
                idle_off_s: 0,
            });
        })
    }

    /// They are no reason to do without the buttons of the profile.
    #[test]
    fn lights_that_this_mouse_cannot_do_are_left_out_and_said() {
        let colors = |n| LightEffect::PerLed {
            colors: vec![Rgb::default(); n],
        };
        let why = |c: &Config, m: &Mouse| {
            c.validate(m).unwrap();
            let left_out = c.lights_left_out(m);
            assert!(left_out.iter().all(|(name, _)| *name == "Desktop"));
            left_out.into_iter().map(|(_, why)| why).next()
        };
        for can in [LightEffect::Off, colors(8)] {
            assert_eq!(why(&lit(can), &g502()), None);
        }
        for (cannot, says) in [
            (
                LightEffect::Wave {
                    period_ms: 5000,
                    reverse: true,
                },
                "no wave",
            ),
            (LightEffect::Signature, "no animation"),
            (colors(3), "8 lights, and here are colors for 3"),
        ] {
            let why = why(&lit(cannot), &g502()).unwrap();
            assert!(why.contains(says), "{why}");
        }
        let still = lit(LightEffect::Static {
            color: Rgb::default(),
        });
        assert!(why(&still, &unknown()).is_some());
        let mut stores = g502();
        stores.capabilities.lights.as_mut().unwrap().lifetime = Lifetime::Stored;
        assert!(why(&still, &stores).unwrap().contains("stores"));
        assert_eq!(why(&Config::default(), &unknown()), None);
    }

    #[test]
    fn lights_that_no_mouse_can_do_are_mistakes() {
        for period_ms in [0, 999, 20_001] {
            let c = lit(LightEffect::Breathing {
                color: Rgb::default(),
                period_ms,
            });
            assert_eq!(problems(&c, &g502()).len(), 1);
            // Also where they would be left out.
            assert_eq!(problems(&c, &unknown()).len(), 1);
        }
        let mut c = lit(LightEffect::Off);
        c.profiles[0].lighting.as_mut().unwrap().brightness = 101;
        assert_eq!(problems(&c, &g502()).len(), 1);
    }

    #[test]
    fn a_macro_that_plays_a_number_of_times() {
        let mut c = Config::default();
        c.macros.push(Macro {
            id: "m".into(),
            name: "M".into(),
            mode: MacroMode::Times(3),
            steps: vec![MacroStep::KeyDown { key: 30 }],
        });
        let text = toml::to_string(&c).unwrap();
        assert!(text.contains("times = 3"), "{text}");
        assert_eq!(toml::from_str::<Config>(&text).unwrap(), c);
        for (times, wrong) in [(0, 1), (1, 0), (1000, 0), (1001, 1)] {
            c.macros[0].mode = MacroMode::Times(times);
            assert_eq!(problems(&c, &g502()).len(), wrong, "{times}");
        }
    }

    #[test]
    fn dpi_actions_need_dpi_settings() {
        let c = with(|p| {
            p.buttons.insert("back".into(), Action::DpiUp);
        });
        assert_eq!(problems(&c, &g502()).len(), 1);
    }
}
