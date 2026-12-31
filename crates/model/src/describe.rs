//! "Set up buttons": the device file of a mouse that nobody has described yet, from what the person
//! says and what the mouse has shown. The service and the simulated host of `ratonera-ipc` both use
//! it, so that they make the same file.
use crate::device::{ButtonSpec, Match, Status};
use crate::{BTN_LEFT, Bus, ButtonId, DeviceSpec, Mouse, MouseButton, MouseId, Problems, Settings};
use serde::{Deserialize, Serialize};

/// What the person says about a mouse. Which mouse it is and what its buttons send is not in here:
/// Linux knows that, and nobody has to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Description {
    pub name: String,
    /// Those that were found by pressing them, the left one among them.
    pub buttons: Vec<DescribedButton>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DescribedButton {
    /// As it was told when it was pressed.
    pub button: ButtonId,
    pub label: String,
    /// See `ButtonSpec::hint`.
    #[serde(default)]
    pub hint: Option<String>,
    /// See `ButtonSpec::at`.
    pub at: [f32; 2],
}

impl Description {
    /// The device file. If `mouse` has one already, this one takes its place: it has the same id, and
    /// what only that file can know stays.
    pub fn file(&self, mouse: &Mouse) -> Result<DeviceSpec, Problems> {
        let mut bad = vec![];
        let mut buttons = vec![];
        let can = mouse.capabilities.buttons.iter();
        let can: Vec<_> = can.flat_map(|b| &b.remappable).collect();
        for described in &self.buttons {
            let id = mouse.canonical(&described.button);
            let old = mouse.spec.as_ref().and_then(|s| s.button(&id));
            let code = match id {
                ButtonId::Linux(code) => Some(code),
                ButtonId::Named(_) => old.and_then(ButtonSpec::code),
            };
            let is_there = can.contains(&&id) || mouse.is_left(&id);
            let Some(code) = code.filter(|_| is_there) else {
                bad.push(format!("this mouse has no button '{}'", described.button));
                continue;
            };
            let native = plain(code);
            let new = ButtonSpec {
                id: name(code),
                label: String::new(),
                hint: None,
                native,
                linux_code: native.is_none().then_some(code),
                factory: None,
                spy_bit: None,
                at: [0.0; 2],
            };
            let hint = described.hint.as_ref().map(|hint| hint.trim().to_owned());
            buttons.push(ButtonSpec {
                label: described.label.trim().into(),
                hint: hint.filter(|hint| !hint.is_empty()),
                at: described.at,
                ..old.cloned().unwrap_or(new)
            });
        }
        let old = mouse.spec.clone().unwrap_or_else(|| DeviceSpec {
            schema: 1,
            id: mouse.model(),
            name: String::new(),
            status: Status::Untested,
            family: None,
            matches: matches(&mouse.id),
            dpi: None,
            report_rates_hz: vec![],
            factory_button_map: None,
            buttons: vec![],
            leds: vec![],
        });
        // Those that never reach Linux cannot be found by pressing them.
        let hidden = old.buttons.iter().filter(|b| b.code().is_none());
        buttons.extend(hidden.cloned());
        let file = DeviceSpec {
            name: self.name.trim().into(),
            buttons,
            ..old
        };
        bad.extend(file.check().err().map_or(vec![], |more| more.0));
        Problems::none_or(bad).map(|()| file)
    }
}

/// Only with the ids that every mouse of this model has, never with a serial number.
fn matches(id: &MouseId) -> Match {
    let mut matches = Match::default();
    let list = match (id.child, id.bus) {
        (Some(_), _) => &mut matches.receiver,
        (None, Bus::Usb) => &mut matches.usb,
        (None, Bus::Bluetooth) => &mut matches.bluetooth,
    };
    let product = id.child.unwrap_or(id.product);
    list.push(format!("{:04x}:{product:04x}", id.vendor));
    matches
}

/// Of the five that every program knows.
fn plain(code: u16) -> Option<MouseButton> {
    use MouseButton::{Back, Forward, Left, Middle, Right};
    let all = [Left, Right, Middle, Back, Forward];
    all.into_iter().find(|b| b.code() == Some(code))
}

/// The same button always gets the same id, or its settings would be lost when the mouse is added
/// once more.
fn name(code: u16) -> ButtonId {
    let name = match plain(code) {
        Some(MouseButton::Left) => "left".into(),
        Some(MouseButton::Right) => "right".into(),
        Some(MouseButton::Middle) => "middle".into(),
        Some(MouseButton::Back) => "back".into(),
        Some(_) => "forward".into(),
        // As people count them: the left one is the first.
        None if code >= BTN_LEFT => format!("button_{}", code - BTN_LEFT + 1),
        None => format!("key_{code}"),
    };
    ButtonId::Named(name)
}

impl DeviceSpec {
    /// The file. Comments that somebody wrote into it are not in here.
    pub fn text(&self) -> String {
        toml::to_string(self).expect("a device file is valid TOML")
    }

    /// For the folder `devices/` of the project, where a file has the name of its mouse and not
    /// numbers. Nobody has tried it with the checklist there.
    pub fn to_share(&self) -> Self {
        let mut id = String::new();
        for c in self.name.to_lowercase().chars() {
            match c {
                'a'..='z' | '0'..='9' => id.push(c),
                _ if id.is_empty() || id.ends_with('-') => {}
                _ => id.push('-'),
            }
        }
        let id = id.trim_end_matches('-');
        let mut shared = DeviceSpec {
            id: if id.is_empty() { &self.id } else { id }.into(),
            status: Status::Untested,
            ..self.clone()
        };
        if shared.has_anothers_id() {
            for number in self.matches.ids().take(1) {
                shared.id = format!("{}-{}", shared.id, number.replace(':', "-"));
            }
        }
        shared
    }
}

impl Settings {
    /// Calls the buttons of this mouse by what they send, and not by the names in `file`, which is
    /// about to change or to go. Those that never reach Linux keep theirs.
    pub fn without_names(&mut self, file: &DeviceSpec) {
        let parts = self.mice.get_mut(&file.id).into_iter();
        for part in parts.flat_map(|m| m.values_mut()) {
            for layer in [&mut part.buttons, &mut part.shift_buttons] {
                let by_code = std::mem::take(layer).into_iter().map(|(id, action)| {
                    let code = file.button(&id).and_then(ButtonSpec::code);
                    (code.map_or(id, ButtonId::Linux), action)
                });
                *layer = by_code.collect();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Action, Buttons, Capabilities, DESKTOP, Path};

    fn mouse(codes: std::ops::RangeInclusive<u16>) -> Mouse {
        Mouse {
            id: MouseId {
                bus: Bus::Usb,
                vendor: 0x1234,
                product: 0x5678,
                child: None,
            },
            name: "ACME USB Mouse".into(),
            spec: None,
            capabilities: Capabilities {
                buttons: Some(Buttons {
                    path: Path::Generic,
                    remappable: codes.map(ButtonId::Linux).collect(),
                }),
                ..Capabilities::default()
            },
        }
    }

    /// The left one, and these.
    fn described(name: &str, codes: &[u16]) -> Description {
        let button = |code: &u16| DescribedButton {
            button: ButtonId::Linux(*code),
            label: format!("Button {code}"),
            hint: (*code == 0x115).then(|| " under the wheel ".into()),
            at: [0.3, 0.123],
        };
        Description {
            name: name.into(),
            buttons: [BTN_LEFT].iter().chain(codes).map(button).collect(),
        }
    }

    fn with(spec: &DeviceSpec, mouse: &Mouse) -> Mouse {
        let mut mouse = Mouse {
            spec: Some(spec.clone()),
            ..mouse.clone()
        };
        let mut buttons = mouse.capabilities.buttons.take().unwrap();
        buttons.remappable = { buttons.remappable.iter() }
            .map(|id| mouse.canonical(id))
            .collect();
        mouse.capabilities.buttons = Some(buttons);
        mouse
    }

    #[test]
    fn the_file_is_right_and_fits_the_mouse() {
        let mouse = mouse(0x111..=0x117);
        let file = described(" ACME One ", &[0x111, 0x112, 0x113, 0x114, 0x115]);
        let file = file.file(&mouse).unwrap();
        assert_eq!(DeviceSpec::parse(&file.text()), Ok(file.clone()));
        assert!(file.matches.accepts(&mouse.id));
        // What was set before counts for it as well.
        assert_eq!(file.id, mouse.model());
        assert_eq!(file.name, "ACME One");
        let ids: Vec<_> = file.buttons.iter().map(|b| b.id.to_string()).collect();
        let all = ["left", "right", "middle", "back", "forward", "button_6"];
        assert_eq!(ids, all);
        assert_eq!(file.buttons[5].hint.as_deref(), Some("under the wheel"));
        assert_eq!(file.buttons[5].linux_code, Some(0x115));
        // Nothing that says nothing.
        assert!(!file.text().contains("[]"), "{}", file.text());
    }

    #[test]
    fn adding_it_once_more_changes_only_what_the_person_said() {
        let bare = mouse(0x111..=0x115);
        let first = described("One", &[0x111, 0x113]).file(&bare).unwrap();
        let mut by_hand = first.clone();
        by_hand.id = "acme-one".into();
        by_hand.buttons[2].id = "thumb".into();
        by_hand.buttons.push(ButtonSpec {
            id: "faster".into(),
            linux_code: None,
            native: None,
            factory: Some(crate::device::Factory::DpiUp),
            ..first.buttons[0].clone()
        });
        let mut again = described("Two", &[0x115]);
        again.buttons.push(DescribedButton {
            button: "thumb".into(),
            ..again.buttons[0].clone()
        });
        let file = again.file(&with(&by_hand, &bare)).unwrap();
        assert_eq!((file.id.as_str(), file.name.as_str()), ("acme-one", "Two"));
        let ids: Vec<_> = file.buttons.iter().map(|b| b.id.to_string()).collect();
        assert_eq!(ids, ["left", "button_6", "thumb", "faster"]);
    }

    #[test]
    fn what_cannot_be_is_refused() {
        let mouse = mouse(0x111..=0x113);
        let refused = |d: Description| d.file(&mouse).unwrap_err().0;
        assert_eq!(refused(described("One", &[0x114])).len(), 1);
        assert_eq!(refused(described("  ", &[0x111])).len(), 1);
        // Twice the same one, which then has the same id too.
        assert_eq!(refused(described("One", &[0x111, 0x111])).len(), 2);
        let mut without_left = described("One", &[0x111]);
        without_left.buttons.remove(0);
        assert_eq!(refused(without_left).len(), 1);
        let mut outside = described("One\ntwo", &[0x111]);
        outside.buttons[1].at = [f32::NAN, 0.5];
        outside.buttons[0].label = "x".repeat(81);
        assert_eq!(refused(outside).len(), 3);
    }

    #[test]
    fn a_mouse_behind_a_receiver_is_known_by_its_own_number() {
        let mut mouse = mouse(0x111..=0x112);
        mouse.id.child = Some(0x4099);
        let file = described("One", &[0x111]).file(&mouse).unwrap();
        assert_eq!(file.matches.receiver, ["1234:4099"]);
        assert!(file.matches.usb.is_empty());
        mouse.id.product = 1;
        assert!(file.matches.accepts(&mouse.id), "whatever the receiver");
    }

    #[test]
    fn a_shared_file_has_the_name_of_its_mouse() {
        let mouse = mouse(0x111..=0x112);
        for (name, id) in [
            ("ACME One (2nd)", "acme-one-2nd"),
            ("  --Mäuse!", "m-use"),
            ("鼠标", "usb-1234-5678"),
        ] {
            let mut file = described(name, &[0x111]).file(&mouse).unwrap();
            file.status = Status::Verified;
            let shared = file.to_share();
            assert_eq!((shared.id.as_str(), shared.status), (id, Status::Untested));
            assert_eq!(DeviceSpec::parse(&shared.text()), Ok(shared));
        }
    }

    #[test]
    fn a_shared_file_takes_no_name_of_another_mouse() {
        let mouse = mouse(0x111..=0x112);
        for (name, id) in [
            ("G502 X PLUS", "g502-x-plus-1234-5678"),
            ("USB 1234 9999", "usb-1234-9999-1234-5678"),
            ("USB 1234 5678", "usb-1234-5678"),
        ] {
            let file = described(name, &[0x111]).file(&mouse).unwrap();
            assert_eq!(file.to_share().id, id);
        }
        // Another file for the same mouse.
        let mut ours = crate::device::named("g502-x-plus").unwrap();
        ours.id = "mine".into();
        ours.name = "G502 X PLUS".into();
        assert_eq!(ours.to_share().id, "g502-x-plus");
    }

    #[test]
    fn settings_survive_a_file_that_goes() {
        let mouse = mouse(0x111..=0x113);
        let mut file = described("One", &[0x111, 0x113]).file(&mouse).unwrap();
        file.id = "one".into();
        let mut settings = Settings::default();
        let part = settings.change("one", &DESKTOP);
        for id in ["back", "linux:273", "faster"] {
            part.buttons.insert(id.into(), Action::Disabled);
        }
        part.shift_buttons.insert("back".into(), Action::GShift);
        settings.without_names(&file);
        let part = &settings.mice["one"][&DESKTOP];
        let ids: Vec<_> = part.buttons.keys().map(ToString::to_string).collect();
        assert_eq!(ids, ["faster", "linux:273", "linux:275"]);
        assert_eq!(part.shift_buttons[&ButtonId::Linux(0x113)], Action::GShift);
    }
}
