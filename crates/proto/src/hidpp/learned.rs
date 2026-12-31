//! The description of a mouse without a device file, from its own memory. Only reads.
//!
//! The factory profile says what each button does. It is in read-only memory, so what a person has
//! stored in the mouse with another program changes nothing here.
use super::codec;
use super::feature as f;
use super::link::Call;
use super::mouse::HidppMouse;
use crate::Result;
use ratonera_model::device::{ButtonSpec, DeviceSpec, Factory, Family, Match, Status};
use ratonera_model::{Bus, ButtonId, Mouse, MouseButton, MouseId};

/// The first factory profile. Source: libratbag `hidpp20.c`, `HIDPP20_ROM_PROFILES_G402`.
const FACTORY_PROFILE: u16 = 0x0101;
/// Where the buttons begin in a profile, four bytes each, and how many there is room for.
/// Source: Solaar `hidpp20.py`, `OnboardProfile.from_bytes`.
const BUTTONS_AT: usize = 32;
const MOST_BUTTONS: usize = 16;

impl HidppMouse {
    /// `None` when any button does something that we do not know: in host mode it would stop working,
    /// and nobody could say which one it was.
    pub(super) fn learn(&mut self) -> Result<Option<DeviceSpec>> {
        let Some(info) = self.try_call(Call::new(f::ONBOARD, 0, &[]))? else {
            return Ok(None);
        };
        let count = self.try_call(Call::new(f::BUTTON_SPY, 0, &[]))?;
        // The slots of the button table are the buttons of the profile only if there are as many.
        let Some(count) = count.map(|r| r[0]).filter(|count| *count == info[5]) else {
            return Ok(None);
        };
        let Some(size) = codec::profile_size(&info) else {
            return Ok(None);
        };
        let Some(profile) = self.stored_sector(FACTORY_PROFILE, size)? else {
            return Ok(None);
        };
        let (id, name) = (self.mouse.id, &self.mouse.name);
        Ok(codec::intact(&profile).and_then(|profile| describe(id, name, profile, count)))
    }
}

fn describe(id: MouseId, name: &str, profile: &[u8], count: u8) -> Option<DeviceSpec> {
    let count = usize::from(count);
    if !(1..=MOST_BUTTONS).contains(&count) {
        return None;
    }
    let bindings = profile.get(BUTTONS_AT..)?.as_chunks::<4>().0.get(..count)?;
    let mut buttons: Vec<ButtonSpec> = vec![];
    for (slot, binding) in bindings.iter().enumerate() {
        let (id, label, work, at) = meaning(*binding)?;
        // Several buttons may do the same work, but no two send the same click: `check` refuses that.
        let same = buttons
            .iter()
            .filter(|b| b.label.starts_with(label))
            .count();
        let (id, label) = match same {
            0 => (id.to_owned(), label.to_owned()),
            n => (format!("{id}_{}", n + 1), format!("{label} {}", n + 1)),
        };
        let (native, factory) = match work {
            Work::Sends(native) => (Some(native), None),
            Work::Does(factory) => (None, Some(factory)),
        };
        buttons.push(ButtonSpec {
            id: ButtonId::Named(id),
            label,
            hint: None,
            native,
            linux_code: None,
            factory,
            spy_bit: Some(slot as u8),
            at,
        });
    }
    let number = format!("{:04x}:{:04x}", id.vendor, id.child.unwrap_or(id.product));
    let mut matches = Match::default();
    match (id.bus, id.child) {
        (Bus::Bluetooth, _) => matches.bluetooth.push(number),
        (Bus::Usb, Some(_)) => matches.receiver.push(number),
        (Bus::Usb, None) => matches.usb.push(number),
    }
    // Its settings stay where they were while nobody had described it.
    let unnamed = Mouse {
        id,
        name: String::new(),
        spec: None,
        capabilities: Default::default(),
    };
    let spec = DeviceSpec {
        schema: 1,
        id: unnamed.model(),
        name: name.into(),
        status: Status::Untested,
        family: Some(Family::Hidpp),
        matches,
        dpi: None,
        report_rates_hz: vec![],
        factory_button_map: None,
        buttons,
        leds: vec![],
    };
    spec.check().is_ok().then_some(spec)
}

enum Work {
    Sends(MouseButton),
    Does(Factory),
}

/// What a button does, a name for it, and where such a button usually is.
/// Source: libratbag `hidpp20.h`, `HIDPP20_BUTTON_*`, and Solaar `hidpp20.py`, `ButtonFunctions`.
fn meaning(binding: [u8; 4]) -> Option<(&'static str, &'static str, Work, [f32; 2])> {
    use Work::{Does, Sends};
    Some(match binding {
        [0x80, 1, 0, 0x01] => ("left", "Left click", Sends(MouseButton::Left), [0.33, 0.16]),
        [0x80, 1, 0, 0x02] => (
            "right",
            "Right click",
            Sends(MouseButton::Right),
            [0.70, 0.16],
        ),
        [0x80, 1, 0, 0x04] => (
            "middle",
            "Wheel click",
            Sends(MouseButton::Middle),
            [0.52, 0.17],
        ),
        [0x80, 1, 0, 0x08] => ("back", "Back", Sends(MouseButton::Back), [0.13, 0.50]),
        [0x80, 1, 0, 0x10] => (
            "forward",
            "Forward",
            Sends(MouseButton::Forward),
            [0.13, 0.39],
        ),
        [0x90, 0x01, ..] => (
            "wheel_left",
            "Wheel left",
            Sends(MouseButton::ScrollLeft),
            [0.46, 0.17],
        ),
        [0x90, 0x02, ..] => (
            "wheel_right",
            "Wheel right",
            Sends(MouseButton::ScrollRight),
            [0.58, 0.17],
        ),
        [0x90, 0x03, ..] => ("dpi_up", "DPI up", Does(Factory::DpiUp), [0.27, 0.22]),
        [0x90, 0x04, ..] => ("dpi_down", "DPI down", Does(Factory::DpiDown), [0.27, 0.29]),
        [0x90, 0x05, ..] => ("dpi_cycle", "DPI", Does(Factory::DpiCycle), [0.52, 0.32]),
        [0x90, 0x07, ..] => (
            "dpi_shift",
            "DPI shift",
            Does(Factory::DpiShift),
            [0.08, 0.32],
        ),
        [0x90, 0x08 | 0x0A, ..] => (
            "next_profile",
            "Next profile",
            Does(Factory::NextProfile),
            [0.52, 0.40],
        ),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEFT: [u8; 4] = [0x80, 1, 0, 1];
    const RIGHT: [u8; 4] = [0x80, 1, 0, 2];
    const DPI_CYCLE: [u8; 4] = [0x90, 5, 0xFF, 0];

    fn found(bindings: &[[u8; 4]]) -> Option<DeviceSpec> {
        let id = MouseId {
            bus: Bus::Usb,
            vendor: 0x046D,
            product: 0xC08B,
            child: None,
        };
        let mut profile = vec![0; BUTTONS_AT];
        profile.extend(bindings.as_flattened());
        profile.resize(253, 0xFF);
        describe(id, "Logitech G502 HERO", &profile, bindings.len() as u8)
    }

    #[test]
    fn the_buttons_of_the_factory_profile() {
        let spec = found(&[LEFT, RIGHT, DPI_CYCLE, DPI_CYCLE]).unwrap();
        assert_eq!(spec.id, "usb-046d-c08b");
        let ids: Vec<_> = spec.buttons.iter().map(|b| b.id.to_string()).collect();
        assert_eq!(ids, ["left", "right", "dpi_cycle", "dpi_cycle_2"]);
        assert_eq!(spec.buttons[3].spy_bit, Some(3));
    }

    /// In host mode an unknown button would stop working.
    #[test]
    fn one_unknown_button_is_enough_to_leave_the_mouse_alone() {
        for unknown in [[0x80, 2, 0, 4], [0x90, 0x0B, 0, 0], [0, 1, 0, 0], [0xFF; 4]] {
            assert_eq!(found(&[LEFT, RIGHT, unknown]), None, "{unknown:?}");
        }
        assert_eq!(found(&[RIGHT]), None, "without a left click");
        assert_eq!(found(&[LEFT, RIGHT, RIGHT]), None);
        assert_eq!(found(&[]), None);
        assert_eq!(found(&[LEFT; 17]), None);
    }
}
