//! Profiles: a name and the programs that it belongs to, for all mice. One is active, and the page
//! of a mouse always shows that one, so there is no second one to mix it up with.
use super::memory::Thing;
use super::news::Service;
use super::{Line, Panel, Place, Request, View, own_name, short};
use ratonera_ipc::{Program, Why};
use ratonera_model::{DESKTOP, ProfileId, SharedProfile};

/// One line of the page, or of the menu.
#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    pub name: String,
    /// On its tile.
    pub letter: String,
    /// Which of `TILES` colours the tile has. It says nothing, and is only the same every time.
    pub tile: u8,
    pub is_now: bool,
    /// The one for all other apps, which is always there.
    pub is_first: bool,
    /// Every mouse has in it what it has in the first one.
    pub follows: bool,
    /// The names of those that it is used with.
    pub apps: Vec<String>,
}

pub const TILES: u8 = 8;

/// By the name and not by the place: the others keep theirs when one goes. FNV-1a, 32 bits.
fn tile(name: &str) -> u8 {
    let hash = name.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    ((hash >> 16) % u32::from(TILES)) as u8
}

impl View {
    /// The one that is active, or about to be.
    pub fn profile_id(&self) -> ProfileId {
        let wanted = self.wanted.iter().find_map(|w| match &w.thing {
            Thing::Profile(id) => id.as_ref(),
            _ => None,
        });
        let id = wanted.unwrap_or(&self.state.profile.id);
        let known = self.settings().profile(id);
        known.map_or(DESKTOP, |p| p.id.clone())
    }

    pub(super) fn profile(&self) -> Option<&SharedProfile> {
        self.settings().profile(&self.profile_id())
    }

    pub fn profile_name(&self) -> &str {
        self.profile().map_or("", |p| &p.name)
    }

    /// Whether the profile follows the program in front. `None` while there is only one. One that was
    /// chosen by hand changes nothing here: the next program with another profile still gets its own.
    pub fn is_automatic(&self) -> Option<bool> {
        let settings = self.settings();
        let is_on = settings.auto_switch && self.only_by_hand().is_empty();
        (settings.profiles.len() > 1).then_some(is_on)
    }

    /// Why the person has to choose them; empty where they can follow the program in front.
    pub fn only_by_hand(&self) -> &str {
        self.state.no_automatic_profiles.as_deref().unwrap_or("")
    }

    pub fn switch_automatic(&mut self) {
        let Some(is) = self.is_automatic() else {
            return;
        };
        if !self.only_by_hand().is_empty() {
            return;
        }
        let mut next = self.settings().clone();
        next.auto_switch = !is;
        let mut things = vec![Thing::Settings(next)];
        // One that was chosen by hand would stay.
        things.extend((!is).then_some(Thing::Profile(None)));
        let said = match is {
            true => "Profiles no longer switch automatically",
            false => "Profiles switch automatically",
        };
        self.change(said.into(), things);
    }

    fn is_by_hand(&self) -> bool {
        let wanted = self.wanted.iter().find_map(|w| match &w.thing {
            Thing::Profile(id) => Some(id.is_some()),
            _ => None,
        });
        wanted.unwrap_or(self.state.profile.why == Why::ByHand)
    }

    pub fn profiles(&self) -> Vec<Profile> {
        let now = self.profile_id();
        let line = |p: &SharedProfile| Profile {
            letter: { p.name.trim().chars().next() }
                .map_or(String::new(), |c| c.to_uppercase().collect()),
            // The one that is always there has the green of the page.
            tile: if p.id == DESKTOP { 0 } else { tile(&p.name) },
            is_now: p.id == now,
            is_first: p.id == DESKTOP,
            follows: self.follows(&p.id),
            apps: p.apps.iter().map(|key| self.name_of_app(key)).collect(),
            name: p.name.clone(),
        };
        self.settings().profiles.iter().map(line).collect()
    }

    /// No setting changes: it is only another one that is in use, so Ctrl+Z has nothing to do with
    /// it. It stays until the person chooses again, or opens a program with another profile.
    pub fn activate_profile(&mut self, i: usize) {
        let chosen = self.settings().profiles.get(i);
        let Some((id, name)) = chosen.map(|p| (p.id.clone(), short(&p.name))) else {
            return;
        };
        self.has_profile_menu = false;
        // The one that is active because of the program in front goes on following it.
        if id != self.profile_id() {
            self.want(Thing::Profile(Some(id)));
            self.announce_when_saved(format!("{name} activated"));
        }
    }

    /// The button beside the page. With one profile there is nothing to choose.
    pub fn open_profiles(&mut self) {
        if self.service != Service::Running {
            return;
        }
        if self.settings().profiles.len() < 2 {
            return self.show_profiles();
        }
        self.has_profile_menu = !self.has_profile_menu;
    }

    pub fn show_profiles(&mut self) {
        self.has_profile_menu = false;
        self.show_of_ratonera(Place::Profiles);
        self.ask_for_programs();
    }

    // What the mice have in it

    /// Whether every mouse has in this profile what it has in "Desktop", as also that one itself.
    pub(super) fn follows(&self, id: &ProfileId) -> bool {
        let settings = self.settings();
        *id == DESKTOP
            || settings
                .mice
                .keys()
                .all(|model| settings.follows(model, id))
    }

    /// Away with what they have of their own there. The other way needs no click: the first change
    /// does it.
    pub fn reset_profile(&mut self, i: usize) {
        let Some((id, name)) = self.profile_at(i) else {
            return;
        };
        let said = format!("{name} uses the settings of {}", short(self.desktop_name()));
        self.change_settings(said, |s| {
            for model in s.mice.keys().cloned().collect::<Vec<_>>() {
                s.follow(&model, &id);
            }
        });
    }

    /// Of the profile that the others follow. It can have another name.
    pub fn desktop_name(&self) -> &str {
        super::profile_name(self.settings(), &DESKTOP)
    }

    // One of them

    /// Its id, and its name in a sentence.
    fn profile_at(&self, i: usize) -> Option<(ProfileId, String)> {
        let profile = self.settings().profiles.get(i)?;
        Some((profile.id.clone(), short(&profile.name)))
    }

    fn change_profile(&mut self, i: usize, said: String, edit: impl FnOnce(&mut SharedProfile)) {
        self.change_settings(said, |s| {
            if let Some(profile) = s.profiles.get_mut(i) {
                edit(profile);
            }
        });
    }

    fn name_of_app(&self, key: &str) -> String {
        let known = self.programs.iter().find(|p| is_key(key, p));
        known.map_or_else(|| readable(key), |p| p.name.clone())
    }

    pub fn remove_app(&mut self, i: usize, app: usize) {
        let Some((_, name)) = self.profile_at(i) else {
            return;
        };
        let Some(gone) = self.settings().profiles[i].apps.get(app) else {
            return;
        };
        let said = format!("{} removed from {name}", short(&self.name_of_app(gone)));
        self.change_profile(i, said, |p| drop(p.apps.remove(app)));
    }

    pub fn rename_profile(&mut self, i: usize, name: &str) {
        self.words.stop_explaining();
        let name = own_name(name);
        let Some((_, old)) = self.profile_at(i).filter(|_| !name.is_empty()) else {
            return;
        };
        let said = format!("{old} renamed to {}", short(&name));
        self.change_profile(i, said, |p| p.name = name);
    }

    pub fn remove_profile(&mut self, i: usize) {
        let Some((id, name)) = self.profile_at(i).filter(|(id, _)| *id != DESKTOP) else {
            return;
        };
        let is_chosen = self.is_by_hand() && self.profile_id() == id;
        let mut next = self.settings().clone();
        next.remove_profile(&id);
        let mut things = vec![Thing::Settings(next)];
        // The choice goes with it, and has to come back with it.
        things.extend(is_chosen.then_some(Thing::Profile(None)));
        self.change(format!("{name} removed"), things);
    }

    // Programs

    pub fn new_profile(&mut self) {
        self.open_panel(Panel::AddProgram(None));
    }

    pub fn add_app(&mut self, i: usize) {
        if let Some((id, _)) = self.profile_at(i) {
            self.open_panel(Panel::AddProgram(Some(id)));
        }
    }

    /// While the page of the profiles is open, each time that they may be others: the person has
    /// started the game and comes back. A profile takes the names of its programs from there.
    pub(super) fn ask_for_programs(&mut self) {
        if self.place == Place::Profiles {
            self.requests.push(Request::Programs);
        }
    }

    /// Those without a profile that match the search, as the service sorts them: the one that was
    /// in front last comes first.
    fn found_programs(&self) -> impl Iterator<Item = &Program> {
        let text = self.find.trim().to_lowercase();
        let programs = self.programs.iter().filter(|p| !self.has_profile(p));
        programs.filter(move |p| p.name.to_lowercase().contains(&text))
    }

    fn has_profile(&self, program: &Program) -> bool {
        let mut apps = self.settings().profiles.iter().flat_map(|p| &p.apps);
        apps.any(|key| is_key(key, program))
    }

    pub fn programs(&self) -> Vec<Line> {
        let last = { self.programs.iter() }.find(|p| p.recent).map(|p| &p.key);
        let line = |p: &Program| Line {
            hint: match p.recent {
                true if Some(&p.key) == last => "Last used",
                true => "Recent",
                false => "",
            }
            .into(),
            ..Line::new(&p.name, false)
        };
        self.found_programs().map(line).collect()
    }

    /// Instead of an empty list.
    pub fn no_programs(&self) -> String {
        let text = self.find.trim().to_lowercase();
        let has = |p: &&Program| !text.is_empty() && p.name.to_lowercase().contains(&text);
        let owned = self.programs.iter().filter(has);
        match { owned }.find(|p| self.has_profile(p)) {
            Some(p) => format!("{} has a profile already", short(&p.name)),
            None if !self.only_by_hand().is_empty() => {
                "No apps found. Choose another one and rename its profile.".into()
            }
            None => "No apps found. Start the app once to see it here.".into(),
        }
    }

    pub fn add_program(&mut self, i: usize) {
        let Panel::AddProgram(of) = self.panel.clone() else {
            return;
        };
        let Some(Program { key, name, .. }) = self.found_programs().nth(i).cloned() else {
            return;
        };
        let known = short(&name);
        let settings = self.settings();
        let is_free = |id: &ProfileId| settings.profile(id).is_none();
        let new = (1..)
            .map(|n| ProfileId::from(format!("game-{n}")))
            .find(is_free);
        let new = new.expect("there are more numbers than profiles");
        let (id, said) = match of {
            Some(id) => {
                let profile = short(super::profile_name(settings, &id));
                (id, format!("{known} added to {profile}"))
            }
            None => (new, format!("Profile {known} added")),
        };
        self.close_panel();
        self.change_settings(said, |s| match s.profiles.iter_mut().find(|p| p.id == id) {
            Some(profile) => profile.apps.push(key),
            None => s.profiles.push(SharedProfile {
                id,
                name,
                apps: vec![key],
            }),
        });
    }

    /// What the panel is about may have gone with Ctrl+Z, or because of somebody else.
    pub(super) fn leave_lost_panel(&mut self) {
        self.has_profile_menu &= self.settings().profiles.len() > 1;
        let is_lost = match &self.panel {
            Panel::AddProgram(Some(id)) => self.settings().profile(id).is_none(),
            Panel::Timing => !self.has_timing(),
            _ => false,
        };
        if is_lost {
            self.close_panel();
        }
    }
}

/// For one that is not among the programs now: "org.kde.kate" is Kate.
fn readable(key: &str) -> String {
    let known_ends = [".exe", ".desktop"];
    let name = { known_ends.iter() }.find_map(|end| key.strip_suffix(end));
    let name = name.unwrap_or(key);
    let last = name.rsplit('.').next().filter(|last| !last.is_empty());
    let name = match name.matches('.').count() {
        0 | 1 => name,
        _ => last.unwrap_or(name),
    };
    let name = name.replace(['_', '-'], " ");
    let mut letters = name.chars();
    let first = letters.next().into_iter().flat_map(char::to_uppercase);
    first.chain(letters).collect()
}

fn is_key(key: &str, program: &Program) -> bool {
    key.to_lowercase() == program.key.to_lowercase()
}
