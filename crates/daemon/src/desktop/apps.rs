//! Which program a window belongs to, under the names that a profile can have, and which games are
//! installed. Everything comes from files that say it by themselves, read when somebody asks.
//!
//! The environment of a game would have its Steam id too. It is not read, because it is full of
//! other people's business and the command line of Steam's own starter says the same
//! (agents/desktops.md).
use super::Window;
use crate::linux::folder;
use crate::orders::App;
use ratonera_ipc::Program;
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

/// Of every game that runs through Steam or through umu, which Lutris and Heroic use. Proton gives
/// it to the window as its class.
const STEAM: &str = "steam_app_";
/// Classes that many games share, so they say nothing. Sources: agents/desktops.md.
const NO_NAMES: &[&str] = &[
    "steam_proton",
    "steam_app_default",
    "steam_app_0",
    "gamescope",
    "wine",
];
/// Programs of Wine and of gamescope that run beside every game.
const HELPERS: &[&str] = &[
    "wineserver",
    "services.exe",
    "explorer.exe",
    "winedevice.exe",
    "plugplay.exe",
    "svchost.exe",
    "rpcss.exe",
    "conhost.exe",
    "tabtip.exe",
    "steam.exe",
    "start.exe",
    "gamescope",
    "gamescopereaper",
    "gamescope-wl",
    "xwayland",
    "sh",
    "bash",
    "env",
    "python3",
];
/// The window of Ratonera, by its class, desktop file or process.
const OURS: &[&str] = &["io.github.ratonera", "ratonera", "ratonera-ui"];
/// Games by their category, but not something to play.
const LAUNCHERS: &[&str] = &[
    "steam",
    "lutris",
    "net.lutris.lutris",
    "heroic",
    "com.heroicgameslauncher.hgl",
    "bottles",
    "com.usebottles.bottles",
    "protonup-qt",
    "net.davidotek.pupgui2",
];
/// More than any file that is read here needs.
const LONGEST: u64 = 256 * 1024;
/// Between a window and the program that Steam started. More would be a circle.
const DEEPEST: usize = 32;

/// Where the answers are. Tests have folders of their own.
#[derive(Debug, Clone)]
pub struct Places {
    /// `/proc`
    pub proc: PathBuf,
    /// Those with `applications` in them, the most important first.
    pub data: Vec<PathBuf>,
    /// Where Steam may be.
    pub steam: Vec<PathBuf>,
}

impl Places {
    pub fn of_this_computer() -> Self {
        let home = folder("HOME").unwrap_or_default();
        let own = folder("XDG_DATA_HOME").unwrap_or_else(|| home.join(".local/share"));
        let shared = std::env::var("XDG_DATA_DIRS").unwrap_or_default();
        let shared = if shared.is_empty() {
            "/usr/local/share:/usr/share"
        } else {
            &shared
        };
        let shared = shared.split(':').map(PathBuf::from);
        Places {
            proc: "/proc".into(),
            steam: vec![
                own.join("Steam"),
                home.join(".steam/steam"),
                home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"),
            ],
            data: [own]
                .into_iter()
                .chain(shared)
                .filter(|p| p.is_absolute())
                .collect(),
        }
    }

    pub fn app_of(&self, window: &Window) -> App {
        let class = window.class.trim();
        let desktop_file = window.desktop_file.trim().trim_end_matches(".desktop");
        // With a path when a program names its file like this.
        let desktop_file = desktop_file.rsplit('/').next().unwrap_or_default();
        let is_gamescope = class.eq_ignore_ascii_case("gamescope");
        let mut names = vec![];
        let has_id = |name: &&str| steam_id(&name.to_lowercase()).is_some();
        match ([class, desktop_file].into_iter().find(has_id), window.pid) {
            (Some(name), _) => names.push(name.to_owned()),
            (None, Some(pid)) => names.extend(self.started_by_steam(pid)),
            (None, None) => {}
        }
        names.extend([desktop_file.to_owned(), class.to_owned()]);
        match window.pid {
            Some(pid) if is_gamescope => names.extend(self.inside(pid)),
            Some(pid) => names.extend(self.process(pid)),
            None => {}
        }
        let mut keys: Vec<String> = vec![];
        for name in names {
            let key = name.to_lowercase();
            if !key.is_empty() && !NO_NAMES.contains(&key.as_str()) && !keys.contains(&key) {
                keys.push(key);
            }
        }
        if keys.is_empty() {
            keys.push(if class.is_empty() {
                "unknown".into()
            } else {
                class.to_lowercase()
            });
        }
        App {
            name: self.name_of(&keys, desktop_file, class),
            is_ours: keys.iter().any(|key| OURS.contains(&key.as_str())),
            keys,
        }
    }

    /// For a person. Never the title of the window, which can say what somebody is reading.
    fn name_of(&self, keys: &[String], desktop_file: &str, class: &str) -> String {
        let steam = || steam_id(&keys[0]).and_then(|id| self.steam_game(id));
        // The files are found by their exact names, so first those that are not in lowercase.
        let names = [desktop_file, class].into_iter();
        let mut entries = { names.chain(keys.iter().map(String::as_str)) }
            .filter(|name| !name.is_empty() && !name.contains('/'))
            .flat_map(|name| self.data.iter().map(move |data| (data, name)))
            .filter_map(|(data, name)| {
                Entry::read(&data.join("applications").join(format!("{name}.desktop")))
            });
        let entry = || entries.next().map(|e| e.name);
        let plain = || {
            if class.is_empty() {
                keys[0].clone()
            } else {
                class.to_owned()
            }
        };
        steam().or_else(entry).unwrap_or_else(plain)
    }

    /// Steam starts every game as `reaper SteamLaunch AppId=<id> -- ...`, native ones too. Source:
    /// agents/desktops.md [assumption].
    fn started_by_steam(&self, pid: u32) -> Option<String> {
        let mut pid = pid;
        for _ in 0..DEEPEST {
            let line = self.command_line(pid);
            if line.iter().any(|word| word == "SteamLaunch") {
                let id = line.iter().find_map(|word| word.strip_prefix("AppId="))?;
                let name = format!("{STEAM}{id}");
                return steam_id(&name).is_some().then_some(name);
            }
            pid = self.parent(pid).filter(|parent| *parent > 1)?;
        }
        None
    }

    fn command_line(&self, pid: u32) -> Vec<String> {
        let line = read(&self.proc.join(pid.to_string()).join("cmdline")).unwrap_or_default();
        let words = line.trim_end_matches('\0').split('\0');
        words.map(str::to_owned).collect()
    }

    fn parent(&self, pid: u32) -> Option<u32> {
        let status = read(&self.proc.join(pid.to_string()).join("status"))?;
        let line = status.lines().find_map(|l| l.strip_prefix("PPid:"))?;
        line.trim().parse().ok()
    }

    /// The name of the program, also of one for Windows: `Z:\games\Game.exe`.
    fn process(&self, pid: u32) -> Option<String> {
        let line = self.command_line(pid);
        let program = line.first()?.rsplit(['/', '\\']).next()?.trim();
        (!program.is_empty()).then(|| program.to_owned())
    }

    /// What runs in a gamescope, the innermost first.
    fn inside(&self, pid: u32) -> Vec<String> {
        let mut layer = vec![pid];
        let mut names = vec![];
        for _ in 0..DEEPEST {
            layer = layer
                .into_iter()
                .flat_map(|pid| self.children(pid))
                .collect();
            if layer.is_empty() {
                break;
            }
            names.extend(layer.iter().filter_map(|pid| self.process(*pid)));
        }
        names.retain(|name| !HELPERS.contains(&name.to_lowercase().as_str()));
        names.reverse();
        names
    }

    fn children(&self, pid: u32) -> Vec<u32> {
        let threads = fs::read_dir(self.proc.join(pid.to_string()).join("task"));
        let lists = { threads.into_iter().flatten().flatten() }
            .filter_map(|thread| read(&thread.path().join("children")));
        let numbers = |list: String| {
            let numbers = list.split_whitespace().filter_map(|n| n.parse().ok());
            numbers.collect::<Vec<_>>()
        };
        lists.flat_map(numbers).collect()
    }

    /// `steamapps` of every disk on which Steam has games.
    fn libraries(&self) -> BTreeSet<PathBuf> {
        let mut found = BTreeSet::new();
        for steam in &self.steam {
            let apps = steam.join("steamapps");
            // Links often lead to the same one.
            found.extend(fs::canonicalize(&apps));
            let list = read(&apps.join("libraryfolders.vdf")).unwrap_or_default();
            let others = values(&list, "path").map(|path| PathBuf::from(path).join("steamapps"));
            found.extend(others.filter_map(|path| fs::canonicalize(path).ok()));
        }
        found
    }

    fn steam_game(&self, id: u64) -> Option<String> {
        let file = format!("appmanifest_{id}.acf");
        let mut manifests = { self.libraries().into_iter() }.filter_map(|l| read(&l.join(&file)));
        manifests.find_map(|text| values(&text, "name").next().map(str::to_owned))
    }

    /// Games for the person to choose from, by name. Those that only Lutris or Heroic know are
    /// offered once they were in front.
    pub fn installed(&self) -> Vec<Program> {
        let mut games: Vec<Program> = vec![];
        let mut add = |key: String, name: String| {
            if games.iter().all(|g| g.key != key) {
                let recent = false;
                games.push(Program { key, name, recent });
            }
        };
        for file in self
            .libraries()
            .iter()
            .flat_map(|library| files(library, "acf"))
        {
            let text = read(&file).unwrap_or_default();
            let (id, name) = (values(&text, "appid").next(), values(&text, "name").next());
            if let (Some(id), Some(name)) = (id, name)
                && !is_part_of_steam(name)
            {
                add(format!("{STEAM}{id}"), name.to_owned());
            }
        }
        // The person's own folder comes first. A file there takes the place of the one with the same
        // name, also if it only hides it.
        let mut seen = BTreeSet::new();
        for data in &self.data {
            for file in files(&data.join("applications"), "desktop") {
                if !seen.insert(file.file_name().map(ToOwned::to_owned)) {
                    continue;
                }
                let id = file.file_stem().unwrap_or_default().to_string_lossy();
                let Some(entry) = Entry::read(&file).filter(|e| e.is_game) else {
                    continue;
                };
                let key = entry.key.unwrap_or_else(|| id.to_lowercase());
                if !LAUNCHERS.contains(&id.to_lowercase().as_str()) {
                    add(key, entry.name);
                }
            }
        }
        games.sort_by_key(|g| g.name.to_lowercase());
        games
    }
}

fn steam_id(key: &str) -> Option<u64> {
    let id = key.strip_prefix(STEAM)?.parse().ok()?;
    (id != 0).then_some(id)
}

fn is_part_of_steam(name: &str) -> bool {
    ["Proton", "Steam Linux Runtime", "Steamworks Common"]
        .iter()
        .any(|start| name.starts_with(start))
}

pub(super) fn read(file: &Path) -> Option<String> {
    let mut bytes = vec![];
    File::open(file)
        .ok()?
        .take(LONGEST)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// In the order of their names, so that the answer is always the same.
fn files(folder: &Path, ending: &str) -> Vec<PathBuf> {
    let files = fs::read_dir(folder).into_iter().flatten().flatten();
    let mut files: Vec<_> = { files.map(|f| f.path()) }
        .filter(|path| path.extension().is_some_and(|e| e == ending))
        .collect();
    files.sort();
    files
}

/// Of the lines `"key"  "value"` in a file of Steam.
fn values<'a>(text: &'a str, key: &'a str) -> impl Iterator<Item = &'a str> {
    text.lines().filter_map(move |line| {
        let rest = line.trim().strip_prefix('"')?.strip_prefix(key)?;
        rest.strip_prefix('"')?
            .trim()
            .strip_prefix('"')?
            .strip_suffix('"')
    })
}

/// What a `.desktop` file says for this key, in its main group. Before that there can be comments and
/// empty lines.
pub(super) fn in_entry<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let mut lines = text.lines().map(str::trim_end);
    lines.find(|line| *line == "[Desktop Entry]")?;
    let mut lines =
        { lines.take_while(|line| !line.starts_with('[')) }.filter_map(|line| line.split_once('='));
    let value = lines.find(|(k, _)| k.trim() == key)?.1.trim();
    (!value.is_empty()).then_some(value)
}

/// A `.desktop` file.
struct Entry {
    name: String,
    is_game: bool,
    /// The class of its window, if the file says it.
    key: Option<String>,
}

impl Entry {
    fn read(file: &Path) -> Option<Self> {
        let text = read(file)?;
        let get = |key: &str| in_entry(&text, key).map(str::to_owned);
        let is_on = |key: &str| get(key).is_some_and(|v| v == "true");
        let categories = get("Categories").unwrap_or_default();
        let steam = get("Exec").and_then(|exec| {
            let id = exec.split("steam://rungameid/").nth(1)?;
            let end = id.find(|c: char| !c.is_ascii_digit()).unwrap_or(id.len());
            (end > 0).then(|| format!("{STEAM}{}", &id[..end]))
        });
        let class = || get("StartupWMClass").map(|class| class.to_lowercase());
        Some(Entry {
            name: get("Name")?,
            is_game: categories.split(';').any(|c| c == "Game")
                && !is_on("NoDisplay")
                && !is_on("Hidden"),
            key: steam.or_else(class),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    struct Computer(PathBuf, Places);

    impl Computer {
        fn new() -> Self {
            let root = ratonera_sim::temp::folder("apps");
            let places = Places {
                proc: root.join("proc"),
                data: vec![root.join("data"), root.join("usr")],
                steam: vec![root.join("steam"), root.join("link")],
            };
            Computer(root, places)
        }

        fn write(&self, file: &str, text: &str) {
            let file = self.0.join(file);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        }

        fn process(&self, pid: u32, parent: u32, line: &str) {
            self.write(
                &format!("proc/{pid}/cmdline"),
                &(line.replace(' ', "\0") + "\0"),
            );
            self.write(
                &format!("proc/{pid}/status"),
                &format!("Name:\tx\nPPid:\t{parent}\n"),
            );
            let children = self.0.join(format!("proc/{parent}/task/{parent}/children"));
            let before = fs::read_to_string(&children).unwrap_or_default();
            let after = format!("{before}{pid} ");
            self.write(&format!("proc/{parent}/task/{parent}/children"), &after);
        }

        fn keys(&self, class: &str, desktop_file: &str, pid: u32) -> Vec<String> {
            self.app(class, desktop_file, pid).keys
        }

        fn app(&self, class: &str, desktop_file: &str, pid: u32) -> App {
            self.1.app_of(&Window {
                class: class.into(),
                desktop_file: desktop_file.into(),
                pid: Some(pid),
            })
        }
    }

    impl Drop for Computer {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// The ways of agents/desktops.md.
    #[test]
    fn how_games_identify_themselves() {
        let c = Computer::new();
        c.process(10, 1, "/home/me/.steam/steam.sh");
        c.process(
            20,
            10,
            "/home/me/reaper SteamLaunch AppId=427520 -- /games/factorio",
        );
        c.process(21, 20, "/games/Factorio/bin/x64/factorio --something");
        // A native game, started by Steam: the same key as with Proton.
        assert_eq!(c.keys("factorio", "", 21), ["steam_app_427520", "factorio"]);
        // Proton, the usual way and with its Wayland driver.
        assert_eq!(c.keys("steam_app_367520", "", 999), ["steam_app_367520"]);
        c.process(22, 20, "Z:\\games\\Hollow\\Game.exe -windowed");
        assert_eq!(c.keys("game.exe", "", 22), ["steam_app_427520", "game.exe"]);
        assert_eq!(
            c.keys("steam_proton", "", 22),
            ["steam_app_427520", "game.exe"]
        );
        // Plain Wine, and a game without Steam. umu calls those without a number `default` or 0.
        c.process(30, 1, "C:\\Games\\Old.exe");
        assert_eq!(c.keys("old.exe", "", 30), ["old.exe"]);
        assert_eq!(c.keys("steam_app_default", "", 30), ["old.exe"]);
        assert_eq!(c.keys("steam_app_0", "", 30), ["old.exe"]);
        // Everything else.
        c.process(40, 1, "/usr/lib/firefox/firefox -P");
        let keys = c.keys("Firefox", "org.mozilla.firefox.desktop", 40);
        assert_eq!(keys, ["org.mozilla.firefox", "firefox"]);
        assert_eq!(c.keys("", "", 999), ["unknown"]);
    }

    #[test]
    fn inside_gamescope() {
        let c = Computer::new();
        c.process(50, 1, "gamescope -f -- heroic-run");
        c.process(51, 50, "/usr/bin/gamescopereaper");
        c.process(52, 51, "wineserver");
        c.process(53, 51, "/bin/sh run.sh");
        c.process(54, 53, "Z:\\games\\Deep.exe");
        assert_eq!(c.keys("gamescope", "", 50), ["deep.exe"]);
        c.process(60, 1, "reaper SteamLaunch AppId=5 -- gamescope");
        c.process(61, 60, "gamescope -- game");
        assert_eq!(c.keys("gamescope", "", 61)[0], "steam_app_5");
        assert_eq!(c.keys("gamescope", "", 999), ["gamescope"]);
    }

    /// Whatever a process says about its parents.
    #[test]
    fn a_circle_ends() {
        let c = Computer::new();
        c.process(70, 71, "a");
        c.process(71, 70, "b");
        assert_eq!(c.keys("x", "", 70), ["x", "a"]);
        assert_eq!(c.keys("gamescope", "", 70).len(), 2);
    }

    #[test]
    fn our_own_window() {
        let c = Computer::new();
        c.process(80, 1, "/usr/bin/ratonera-ui");
        assert!(c.app("", "", 80).is_ours);
        assert!(c.app("io.github.ratonera", "", 999).is_ours);
        assert!(!c.app("firefox", "", 999).is_ours);
    }

    #[test]
    fn installed_games_and_their_names() {
        let c = Computer::new();
        let other = c.0.join("disk");
        let list = format!(
            "\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n",
            other.display()
        );
        c.write("steam/steamapps/libraryfolders.vdf", &list);
        symlink(c.0.join("steam"), c.0.join("link")).unwrap();
        let manifest = |id: u32, name: &str| {
            format!("\"AppState\"\n{{\n\t\"appid\"\t\t\"{id}\"\n\t\"name\"\t\t\"{name}\"\n}}\n")
        };
        c.write(
            "steam/steamapps/appmanifest_427520.acf",
            &manifest(427520, "Factorio"),
        );
        c.write(
            "disk/steamapps/appmanifest_5.acf",
            &manifest(5, "Another \"One\""),
        );
        c.write(
            "steam/steamapps/appmanifest_9.acf",
            &manifest(9, "Proton 10.0"),
        );
        c.write("steam/steamapps/appmanifest_8.acf", "rubbish");
        let entry = |more: &str| {
            format!(
                "[Desktop Entry]\nName=Name\nCategories=Game;X;\n{more}\n[Desktop Action x]\nHidden=true\n"
            )
        };
        c.write(
            "data/applications/chess.desktop",
            &entry("Exec=chess").replace("=Name", "=Chess"),
        );
        c.write("usr/applications/chess.desktop", &entry("Exec=chess"));
        c.write(
            "usr/applications/Factorio.desktop",
            &entry("Exec=steam steam://rungameid/427520"),
        );
        c.write(
            "usr/applications/wm.desktop",
            &entry("StartupWMClass=Pingus"),
        );
        c.write("usr/applications/hidden.desktop", &entry("NoDisplay=true"));
        c.write("data/applications/unwanted.desktop", &entry("Hidden=true"));
        c.write("usr/applications/unwanted.desktop", &entry("Exec=unwanted"));
        c.write("usr/applications/steam.desktop", &entry("Exec=steam"));
        c.write(
            "usr/applications/mail.desktop",
            "[Desktop Entry]\nName=Mail\nCategories=Office;",
        );
        let games = c.1.installed();
        let games: Vec<_> = games
            .iter()
            .map(|g| (g.key.as_str(), g.name.as_str()))
            .collect();
        let expected = [
            ("steam_app_5", "Another \"One\""),
            ("chess", "Chess"),
            ("steam_app_427520", "Factorio"),
            ("pingus", "Name"),
        ];
        assert_eq!(games, expected);
        assert_eq!(c.app("steam_app_427520", "", 999).name, "Factorio");
        assert_eq!(c.app("mail", "", 999).name, "Mail");
        c.write(
            "usr/applications/org.example.Mixed.desktop",
            "#!/usr/bin/env xdg-open\n\n[Desktop Entry]\nName=Mixed Case",
        );
        assert_eq!(c.app("x", "org.example.Mixed", 999).name, "Mixed Case");
        assert_eq!(c.app("Something", "", 999).name, "Something");
        // Not a file outside of the folders.
        assert_eq!(c.app("../../steam/x", "", 999).name, "../../steam/x");
    }
}
