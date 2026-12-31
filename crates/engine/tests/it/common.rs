use ratonera_engine::{Effect, Event};
use ratonera_model::*;
use std::collections::BTreeMap;
use std::time::Duration;

pub fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// A mouse with nine plain buttons and a DPI that can be changed, without a device file.
pub fn mouse() -> Mouse {
    Mouse {
        id: MouseId {
            bus: Bus::Usb,
            vendor: 0x1234,
            product: 0x5678,
            child: None,
        },
        name: "Some mouse".into(),
        spec: None,
        capabilities: Capabilities {
            buttons: Some(Buttons {
                path: Path::Native,
                remappable: (BTN_RIGHT..=0x118).map(ButtonId::Linux).collect(),
            }),
            dpi: Some(Setting {
                values: vec![device::DpiRange {
                    min: 100,
                    max: 3200,
                    step: 50,
                }],
                lifetime: Lifetime::Temporary,
            }),
            report_rates_hz: None,
            lights: None,
        },
    }
}

pub type Layer = Vec<(u16, Action)>;

pub fn profile(id: &str, dpi: Option<DpiSettings>, base: Layer, shifted: Layer) -> Profile {
    let layer = |l: Layer| -> BTreeMap<ButtonId, Action> {
        l.into_iter()
            .map(|(b, a)| (ButtonId::Linux(b), a))
            .collect()
    };
    Profile {
        id: id.into(),
        name: id.into(),
        dpi,
        report_rate_hz: None,
        lighting: None,
        buttons: layer(base),
        shift_buttons: layer(shifted),
        hold_key: None,
    }
}

pub fn dpi(stages: &[u16], shift: u16) -> Option<DpiSettings> {
    Some(DpiSettings {
        stages: stages.to_vec(),
        active: 0,
        shift,
    })
}

pub fn config(profiles: Vec<Profile>, macros: Vec<Macro>) -> Config {
    Config {
        default_profile: profiles[0].id.clone(),
        profiles,
        macros,
    }
}

pub fn key(key: u16, modifiers: &[u16]) -> Action {
    Action::Key {
        key,
        modifiers: modifiers.to_vec(),
    }
}

pub fn play(id: &str) -> Action {
    Action::Macro { id: id.into() }
}

pub fn a_macro(id: &str, mode: MacroMode, steps: Vec<MacroStep>) -> Macro {
    Macro {
        id: id.into(),
        name: id.into(),
        mode,
        steps,
    }
}

pub fn button(code: u16, down: bool) -> Event {
    Event::Button(ButtonEvent {
        button: ButtonId::Linux(code),
        down,
    })
}

pub fn select(id: &str) -> Event {
    Event::SelectProfile(id.into())
}

pub fn down(code: u16) -> Effect {
    Effect::Key { code, down: true }
}

pub fn up(code: u16) -> Effect {
    Effect::Key { code, down: false }
}
