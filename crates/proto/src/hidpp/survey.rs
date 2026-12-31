//! What a mouse is and what it can do, found out by reading only.
use super::baseline::{self, Marker};
use super::codec::{self, BatterySource, Dpi, Rate};
use super::feature as f;
use super::guard::Layout;
use super::lights::{Leds, Maker, Proven, SIMULATED};
use super::link::{BUSY, Call};
use super::message::Params;
use super::mouse::{HidppMouse, Host, is_left, needs_us, silences_a_click, slot};
use crate::{Error, Result};
use ratonera_model::device::{ButtonSpec, DeviceSpec, DpiRange, Factory};
use ratonera_model::ipc::{Topic, Unavailable};
use ratonera_model::{Buttons, Capabilities, DpiSettings, Lifetime, Path, Setting};

/// 0x0005 function 2. Source: Solaar `hidpp20_constants.py`, `DEVICE_KIND`.
const KIND_MOUSE: u8 = 3;

impl HidppMouse {
    pub(super) fn survey(&mut self) -> Result<()> {
        self.limits.clear();
        let kind = self.link.call(f::NAME, 2, &[])?[0];
        if kind != KIND_MOUSE {
            return Err(Error::Unsupported("devices other than mice".into()));
        }
        // Only a mouse without the feature has no identity. With any other failure we would look
        // for what is owed to this mouse in the wrong place, and find nothing.
        let identity = match self.link.call(f::FIRMWARE, 0, &[]) {
            Ok(reply) => Some(reply),
            Err(Error::Unsupported(_)) => None,
            Err(e) => return Err(e),
        };
        let key = self.hash_identity(identity.as_ref());
        self.key = Some(key);
        self.known.same_mouse = true;
        self.marker = Marker::new(&self.state_dir, key);
        if self.mouse.spec.is_none() {
            self.mouse.name = self.name()?;
            if self.may_learn {
                self.mouse.spec = self.learn()?;
            }
        }
        if let Some(spec) = &self.mouse.spec {
            self.mouse.name = spec.name.clone();
        }
        self.battery_source = self.find_battery()?;
        if let Some(source) = self.battery_source {
            let reply = self.try_call(source.read())?;
            self.battery = reply.map(|r| source.decode(&r));
        }
        self.host = self.find_host()?;
        self.offer()
    }

    /// `None` when the mouse does not have it or answers with an error. Being busy and an answer
    /// that got lost say nothing about what it can do, so those fail.
    pub(super) fn try_call(&mut self, call: Call) -> Result<Option<Params>> {
        match self.link.call(call.feature, call.function, &call.params) {
            Ok(reply) => Ok(Some(reply)),
            Err(e @ Error::Device { code: BUSY, .. }) => Err(e),
            Err(Error::Unsupported(_) | Error::Device { .. }) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Unit id at 1..5, model id at 7..13. Source: Solaar `hidpp20.py`, `get_ids`.
    pub(super) fn hash_identity(&self, reply: Option<&Params>) -> u64 {
        let identity = reply.map(|r| [&r[1..5], &r[7..13]].concat());
        baseline::key(identity.as_deref(), &self.mouse.id)
    }

    fn name(&mut self) -> Result<String> {
        let length = usize::from(self.link.call(f::NAME, 0, &[])?[0]);
        let mut name = vec![];
        while name.len() < length {
            let part = self.link.call(f::NAME, 1, &[name.len() as u8])?;
            name.extend_from_slice(&part[..part.len().min(length - name.len())]);
        }
        let name = String::from_utf8_lossy(&name);
        let name = name.trim_matches(['\0', ' ']);
        Ok(if name.is_empty() {
            "Logitech mouse".into()
        } else {
            name.into()
        })
    }

    fn find_battery(&mut self) -> Result<Option<BatterySource>> {
        if let Some(r) = self.try_call(Call::new(f::BATTERY, 0, &[]))? {
            let has_percent = r[1] & 2 != 0;
            return Ok(Some(BatterySource::Unified { has_percent }));
        }
        for source in [BatterySource::Status, BatterySource::Voltage] {
            if self.try_call(source.read())?.is_some() {
                return Ok(Some(source));
            }
        }
        Ok(None)
    }

    fn limit(&mut self, about: Topic, why: impl Into<String>) {
        let why = why.into();
        self.limits.push(Unavailable { about, why });
    }

    fn find_host(&mut self) -> Result<Host> {
        let Some(onboard) = self.try_call(Call::new(f::ONBOARD, 0, &[]))? else {
            // Without 0x8100 nobody can say whether a changed DPI would stay in the mouse.
            self.limit(Topic::Buttons, "this mouse cannot be changed temporarily");
            return Ok(Host::No);
        };
        let Some(spec) = self.mouse.spec.clone() else {
            self.limit(
                Topic::Buttons,
                "nobody has described the buttons of this mouse yet",
            );
            return Ok(Host::No);
        };
        // In host mode only plain clicks go on by themselves. A code of Linux proves nothing: the
        // file may have a guess for a button that Linux never sees.
        let harmless =
            spec.buttons.len() >= usize::from(onboard[5]) && spec.buttons.iter().all(is_a_click);
        Ok(match self.find_buttons(&spec)? {
            Host::No if harmless => Host::WithoutButtons,
            host => host,
        })
    }

    fn find_buttons(&mut self, spec: &DeviceSpec) -> Result<Host> {
        let Some(count) = self.try_call(Call::new(f::BUTTON_SPY, 0, &[]))? else {
            self.limit(
                Topic::Buttons,
                "this mouse does not let programs take over its buttons",
            );
            self.slots = Some(0);
            return Ok(Host::No);
        };
        let count = count[0];
        self.slots = Some(count);
        let table = match self.try_call(Call::new(f::BUTTON_SPY, 3, &[]))? {
            Some(table) if (1..=16).contains(&count) => table[..count.into()].to_vec(),
            _ => {
                self.limit(
                    Topic::Buttons,
                    "the button table of this mouse is not readable",
                );
                return Ok(Host::No);
            }
        };
        let left = spec.buttons.iter().find(|b| is_left(b));
        let Some(left) = left.and_then(|b| b.spy_bit) else {
            self.limit(
                Topic::Buttons,
                "the device file does not say which button is the left one",
            );
            return Ok(Host::No);
        };
        let heard = |b: &ButtonSpec| !needs_us(b) || slot(b, count).is_some();
        if !spec.buttons.iter().all(heard) {
            self.limit(
                Topic::Buttons,
                "the device file does not say how to hear all special buttons",
            );
            return Ok(Host::No);
        }
        // After a crash the mouse still has our table; the saved one is the real one.
        let saved = match self.owed() {
            Ok(saved) => saved.and_then(|b| b.table),
            Err(Error::Invalid(_)) => None,
            Err(e) => return Err(e),
        };
        let saved = saved.filter(|saved| self.fits(Some(saved), count));
        let table = saved.unwrap_or(table);
        if table.iter().all(|sends| *sends == 0) {
            self.limit(
                Topic::Buttons,
                "this mouse does not say what its buttons do",
            );
            return Ok(Host::No);
        }
        if silences_a_click(&spec.buttons, &table) {
            self.limit(
                Topic::Buttons,
                "an app silenced buttons of this mouse; switch the mouse off and on",
            );
            return Ok(Host::No);
        }
        match Layout::confirm(&table, count, left) {
            Ok(layout) => Ok(Host::WithButtons(layout, table)),
            Err(e) => {
                self.limit(Topic::Buttons, e.to_string());
                Ok(Host::No)
            }
        }
    }

    /// Turns what was found into capabilities.
    fn offer(&mut self) -> Result<()> {
        let mut capabilities = Capabilities::default();
        self.dpi = None;
        self.rate = None;
        self.leds = None;
        // Outside host mode the stored profile would replace our DPI and polling rate
        // (agents/logitech.md).
        if matches!(self.host, Host::WithoutButtons | Host::WithButtons(..)) {
            let found = self.find_dpi()?;
            // A stored DPI must not change with every press of a button: it could wear out.
            let lifetime = found.as_ref().map(|(dpi, _)| dpi.lifetime());
            let mut buttons = self.mouse.spec.iter().flat_map(|s| &s.buttons);
            if lifetime != Some(Lifetime::Temporary) && buttons.any(changes_dpi) {
                self.host = Host::No;
                self.limit(
                    Topic::Buttons,
                    match lifetime {
                        Some(_) => {
                            "nobody has measured yet whether this mouse stores every change of its \
                         DPI. If it does, we must not do the work of its DPI buttons, so it is \
                         left as it is"
                        }
                        None => "its DPI buttons would stop working, and we could not replace them",
                    },
                );
                self.mouse.capabilities = capabilities;
                return Ok(());
            }
            if let Some((dpi, ranges)) = found {
                self.dpi = Some(dpi);
                capabilities.dpi = Some(Setting {
                    values: ranges,
                    lifetime: dpi.lifetime(),
                });
            }
            if let Some((rate, hz)) = self.find_rate()? {
                self.rate = Some(rate);
                capabilities.report_rates_hz = Some(Setting {
                    values: hz,
                    lifetime: rate.lifetime(),
                });
            }
            self.offer_lights(&mut capabilities)?;
        }
        if let (Host::WithButtons(layout, _), Some(spec)) = (&self.host, &self.mouse.spec) {
            let can = |b: &&ButtonSpec| !is_left(b) && slot(b, layout.count).is_some();
            let ids = spec.buttons.iter().filter(can).map(|b| b.id.clone());
            capabilities.buttons = Some(Buttons {
                path: Path::Native,
                remappable: ids.collect(),
            });
        }
        self.mouse.capabilities = capabilities;
        Ok(())
    }

    fn offer_lights(&mut self, capabilities: &mut Capabilities) -> Result<()> {
        let proven = match self.link.guard.is_simulated() {
            true => SIMULATED,
            false => Proven::of(&self.mouse.id),
        };
        // Before the mouse is asked some twenty times for nothing.
        for maker in Maker::ALL {
            match self.link.find(maker.feature()) {
                Ok(()) if proven.effects_of(maker) => break,
                Ok(()) => {
                    let why =
                        "not tested yet whether this mouse forgets a color when it is switched off";
                    self.limit(Topic::Lights, why);
                    return Ok(());
                }
                Err(Error::Unsupported(_)) => {}
                Err(e) => return Err(e),
            }
        }
        let Some(leds) = self.find_leds()?.and_then(|leds| leds.only(proven)) else {
            return Ok(());
        };
        if leds.can_store() {
            let why = "this mouse says that it can keep a light effect for good, and nobody has tested \
                       yet whether it forgets ours";
            self.limit(Topic::Lights, why);
            return Ok(());
        }
        match leds.offer() {
            Some(lights) => {
                capabilities.lights = Some(Setting {
                    values: lights,
                    lifetime: Lifetime::Temporary,
                });
                self.leds = Some(leds);
            }
            None => self.limit(Topic::Lights, "this mouse has no light effect that we know"),
        }
        Ok(())
    }

    fn find_leds(&mut self) -> Result<Option<Leds>> {
        let mut leds = Leds::find(|call| self.try_call(call))?;
        if let (Some(leds), Some(spec)) = (&mut leds, &self.mouse.spec) {
            let order: Vec<_> = spec.leds.iter().map(|led| led.id).collect();
            leds.sort(&order);
        }
        Ok(leds)
    }

    fn find_dpi(&mut self) -> Result<Option<(Dpi, Vec<DpiRange>)>> {
        let mut dpi = match self.try_call(Call::new(f::DPI_EXTENDED, 1, &[]))? {
            Some(r) => Dpi::Extended {
                separate_y: r[2] & 1 != 0,
                lift_off: 0,
            },
            None => Dpi::Plain,
        };
        let mut list = vec![];
        // A mouse that never ends its list must not keep us here.
        for page in 0..32 {
            let (call, start) = dpi.list(page);
            let Some(reply) = self.try_call(call)? else {
                return Ok(None);
            };
            // An item may be split between two pages, as Solaar's reading of long lists shows
            // (`settings_templates.py:1035-1047`).
            list.extend_from_slice(&reply[start..]);
            if list.ends_with(&[0, 0]) {
                break;
            }
        }
        let Ok(ranges) = codec::dpi_ranges(&list) else {
            self.limit(
                Topic::Speed,
                "the DPI values of this mouse are not readable",
            );
            return Ok(None);
        };
        // Learns the lift-off distance, which has to be sent back with every change.
        let Some(reply) = self.try_call(dpi.read())? else {
            return Ok(None);
        };
        dpi.decode(&reply);
        Ok(Some((dpi, ranges)))
    }

    /// Which of its stored profiles the mouse uses. `None` in host mode, in which a G502 X PLUS says 0: that
    /// is the list of the profiles and none of them.
    pub(super) fn current_profile(&mut self) -> Result<Option<u16>> {
        let current = self.try_call(Call::new(f::ONBOARD, 4, &[]))?;
        let profile = current.map(|r| u16::from_be_bytes([r[0], r[1]]));
        Ok(profile.filter(|profile| *profile != 0))
    }

    /// The steps in this stored profile. `None` when they cannot be read.
    pub(super) fn stored_dpi(
        &mut self,
        profile: Option<u16>,
        found: u16,
        ranges: &[DpiRange],
    ) -> Result<Option<DpiSettings>> {
        let info = self.try_call(Call::new(f::ONBOARD, 0, &[]))?;
        let size = info.and_then(|info| codec::profile_size(&info));
        let (Some(sector), Some(size)) = (profile, size) else {
            return Ok(None);
        };
        let profile = self.stored_sector(sector, size)?;
        Ok(profile.and_then(|p| codec::profile_dpi(&p, found, ranges)))
    }

    /// `None` when the mouse does not let us read it.
    pub(super) fn stored_sector(&mut self, sector: u16, size: u16) -> Result<Option<Vec<u8>>> {
        let mut bytes = vec![];
        while bytes.len() < usize::from(size) {
            // The last part has to end with the sector, so it can repeat some of the one before.
            let next = bytes.len() as u16;
            let at = next.min(size - 16);
            let Some(part) = self.try_call(codec::read_profile(sector, at))? else {
                return Ok(None);
            };
            bytes.extend_from_slice(&part[usize::from(next - at)..]);
        }
        Ok(Some(bytes))
    }

    fn find_rate(&mut self) -> Result<Option<(Rate, Vec<u16>)>> {
        for rate in [Rate::Extended, Rate::Plain] {
            if let Some(reply) = self.try_call(rate.list())? {
                let hz = rate.decode_list(&reply);
                return Ok((!hz.is_empty()).then_some((rate, hz)));
            }
        }
        Ok(None)
    }
}

fn is_a_click(b: &ButtonSpec) -> bool {
    b.native.is_some_and(|native| native.code().is_some())
}

fn changes_dpi(b: &ButtonSpec) -> bool {
    match b.factory {
        Some(Factory::DpiShift | Factory::DpiUp | Factory::DpiDown | Factory::DpiCycle) => true,
        Some(Factory::NextProfile) | None => false,
    }
}
