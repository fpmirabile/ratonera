//! What the clients see of all this, and what is said to be wrong. Only reads.
use super::{Core, Known, Look, steps};
use crate::own_files::{self, OwnFile};
use crate::speeds_before::ALL_MICE;
use crate::store::{SpeedBefore, Unusable};
use ratonera_ipc::{ChangedSpeed, Fix, Link, MouseState, Revision, Speed, State, Trouble};
use ratonera_model::ipc::{MouseKey, Topic, Unavailable};
use ratonera_model::{Path, Problems, device};

/// Device files with a mistake that are named, and how much of what is wrong with each.
const FILES: usize = 10;
const MISTAKES: usize = 3;

impl Core {
    pub fn state(&self) -> State {
        let mut troubles = vec![];
        let mut mice = self.mice.values();
        if !self.rivals.is_empty() && mice.any(|m| self.config(m).is_some()) {
            let names = self.rivals.join(" and ");
            let is = if self.rivals.len() == 1 { "is" } else { "are" };
            troubles.push(Trouble {
                found: format!("{names} {is} also running"),
                advice: "Both may change the same settings.".into(),
                fix: Some(Fix::LookAgain),
            });
        }
        troubles.extend(self.saved.trouble.clone());
        let mut left_out = self.own_files.iter().filter_map(left_out);
        troubles.extend(left_out.by_ref().take(FILES));
        let others = left_out.count();
        if others > 0 {
            troubles.push(Trouble {
                found: format!("{others} more device files are not used"),
                advice: "'ratonera check' says why.".into(),
                fix: Some(Fix::LookAgain),
            });
        }
        // Those of a mouse that is there are with it.
        let is_away = |model: &str| self.mice.values().all(|m| m.id != model);
        let unusable = self.saved.mice.iter().filter(|(model, _)| is_away(model));
        troubles.extend(unusable.map(|(_, u)| u.trouble.clone()));
        troubles.extend(self.not_started.iter().map(|(_, why)| Trouble {
            found: why.clone(),
            advice: String::new(),
            fix: Some(Fix::Close),
        }));
        let before = self.speeds_before.of(ALL_MICE);
        if is_not_restored(before.as_ref(), self.one_speed) {
            troubles.push(not_restored());
        }
        let (starts_with_system, start_by_hand) = match self.starts.clone() {
            None => (None, None),
            Some(Ok(starts)) => (Some(starts), None),
            Some(Err(by_hand)) => (None, Some(by_hand)),
        };
        State {
            revision: Revision::of(&self.saved.settings),
            profile: self.profile(),
            paused: self.is_paused,
            plays_macro: self.mice.values().any(|m| m.status.plays_macro),
            mice: self.mice.iter().map(|(k, m)| self.show(*k, m)).collect(),
            starts_with_system,
            start_by_hand,
            is_new: self.is_new,
            is_looking: self.look != Look::Done,
            changed_speed: self.changed_speed(),
            no_automatic_profiles: self.no_automatic_profiles.clone(),
            key_to_hold: self.keys.state(),
            touchpads: self.touchpads.state(),
            no_touchpads: self.touchpads.why_none().map(Into::into),
            troubles,
        }
    }

    fn changed_speed(&self) -> ChangedSpeed {
        let is_known = |m: &Known| self.speeds_before.of(&m.id).is_some();
        if self.speeds_before.of(ALL_MICE).is_some() {
            ChangedSpeed::OfAll
        } else if self.speeds_before.has_changed() || self.mice.values().any(is_known) {
            ChangedSpeed::OfSome
        } else {
            ChangedSpeed::None
        }
    }

    fn show(&self, key: MouseKey, mouse: &Known) -> MouseState {
        let link = self.link(mouse);
        let mut unavailable = mouse.limits.clone();
        if mouse.mouse.capabilities.dpi.is_none() {
            unavailable.extend(self.no_desktop_speed.iter().map(|why| Unavailable {
                about: Topic::Speed,
                why: why.clone(),
            }));
        }
        let may_have_rule = link == Link::NoPermission && mouse.seen.is_left_out;
        let mut troubles = troubles(key, mouse, link, self.saved.mice.get(&mouse.id));
        if mouse.can_tell() {
            let config = self.config(mouse);
            troubles.extend(config.and_then(|c| Trouble::lights_left_out(&c, &mouse.mouse)));
        }
        let buttons = mouse.mouse.capabilities.buttons.as_ref();
        let is_native = buttons.is_some_and(|b| b.path == Path::Native);
        let has_profiles = is_native && mouse.mouse.has_profile_button();
        let is_for_all = self.speeds_before.keeper().is_for_all();
        let speed = self.offered_speed(mouse);
        let before = match is_for_all {
            true => speed.and(self.speeds_before.of(ALL_MICE)),
            false => self.speeds_before.of(&mouse.id),
        };
        // The one of all mice is among those of `State`.
        if !is_for_all && is_not_restored(before.as_ref(), speed) {
            troubles.push(not_restored());
        }
        MouseState {
            key,
            mouse: mouse.mouse.clone(),
            link,
            battery: mouse.battery(),
            simulated: mouse.seen.simulated,
            described_by: self.described_by(mouse),
            rule: may_have_rule.then(|| {
                let id = &mouse.mouse.id;
                let product = id.child.unwrap_or(id.product);
                device::rule(&format!("{:04x}:{product:04x}", id.vendor))
            }),
            configured: self.config_in(&self.saved.settings, mouse).is_some(),
            in_use: mouse.status.in_use.filter(|_| link == Link::Connected),
            own_profiles: self.config(mouse).is_none() && has_profiles,
            unavailable,
            own_dpi: mouse.status.own_dpi.clone(),
            speed: Speed {
                dpi: mouse.status.dpi,
                desktop: speed.map(steps),
                desktop_before: before.map(|b| steps(b.speed)),
                is_for_all,
            },
            report_rate_hz: mouse.status.report_rate_hz,
            lighting: mouse.status.lighting.clone(),
            troubles,
        }
    }
}

/// The desktop has something else than it was told to have again.
fn is_not_restored(before: Option<&SpeedBefore>, now: Option<f64>) -> bool {
    before
        .as_ref()
        .is_some_and(|b| b.is_owed && now.is_some_and(|now| now != b.speed))
}

fn not_restored() -> Trouble {
    Trouble {
        found: "The original pointer speed was not restored".into(),
        advice: "The desktop did not accept it.".into(),
        fix: Some(Fix::LookAgain),
    }
}

fn left_out(file: &OwnFile) -> Option<Trouble> {
    let Problems(problems) = file.spec.as_ref().err()?;
    let more = if problems.len() > MISTAKES {
        "; and more"
    } else {
        ""
    };
    let first = &problems[..problems.len().min(MISTAKES)];
    Some(Trouble {
        found: format!(
            "The device file {} is not used",
            own_files::name(&file.path)
        ),
        advice: format!("It has mistakes: {}{more}.", first.join("; ")),
        fix: Some(Fix::LookAgain),
    })
}

fn troubles(
    key: MouseKey,
    mouse: &Known,
    link: Link,
    in_the_file: Option<&Unusable>,
) -> Vec<Trouble> {
    let again = Some(Fix::Reconnect(key));
    let mut found = vec![];
    match link {
        Link::NoPermission if mouse.seen.is_left_out => found.push(Trouble {
            found: "This mouse is also a keyboard".into(),
            advice: "It needs its own permission: 'ratonera status' shows the command.".into(),
            fix: None,
        }),
        Link::NoPermission => found.push(Trouble {
            found: "Ratonera needs permission to use this mouse".into(),
            advice: "Your system asks for your password once.".into(),
            fix: Some(Fix::GivePermission),
        }),
        Link::AsksFirst if mouse.seen.is_left_out => found.push(Trouble {
            found: "This mouse is also a keyboard".into(),
            advice: "Enable it only if you do not type on it: your other apps could read that."
                .into(),
            fix: Some(Fix::UseWithKeys(key)),
        }),
        Link::AsksFirst => found.push(Trouble {
            found: "Use this mouse with Ratonera?".into(),
            advice: "It also has keys. What you type is never stored.".into(),
            fix: Some(Fix::UseWithKeys(key)),
        }),
        Link::Connected | Link::Away => {}
    }
    found.extend(in_the_file.map(|unusable| unusable.trouble.clone()));
    if let Some(why) = &mouse.ended {
        found.push(Trouble {
            found: "This mouse does not respond".into(),
            advice: format!("The reason: {why}."),
            fix: again,
        });
    }
    if let Some(why) = &mouse.stopped {
        found.push(Trouble {
            found: "This mouse uses its own settings".into(),
            advice: format!("The reason: {why}."),
            fix: again,
        });
    }
    found.extend(mouse.problems.iter().map(|what| Trouble {
        found: "Not every setting was applied".into(),
        advice: format!("The reason: {what}."),
        fix: again,
    }));
    found
}
