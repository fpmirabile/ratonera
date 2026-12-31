//! GNOME, Cinnamon and MATE as far as their settings of touchpads and mice go: a name on a private bus,
//! `gsettings.sh` as the program `gsettings`, and what dconf says.
use crate::PrivateBus;
use crate::desktop::{Program, assert_none_switches_off};
use std::fs;
use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::Command;
use std::thread::JoinHandle;

/// One of them, with a made-up program `gsettings` in a folder of its own.
pub struct Gnome {
    program: Program,
    folder: PathBuf,
    /// Of its touchpads: the schema, where dconf has it, and the key that can switch them off.
    touchpad: [&'static str; 3],
    /// Of its mice: the schema, where dconf has it, and the key with the speed.
    mouse: [&'static str; 3],
    /// Tells of every change that the made-up program makes, like the real dconf. Source: `Notify`
    /// in `service/dconf-writer.c` of dconf 51.0, and nothing if the value was there already.
    dconf: Option<JoinHandle<()>>,
}

const KEYS: [(&str, &str); 7] = [
    ("click-method", "'fingers'"),
    ("disable-while-typing", "true"),
    ("natural-scroll", "true"),
    ("scroll-speed", "1.0"),
    ("send-events", "'enabled'"),
    ("speed", "0.0"),
    ("tap-to-click", "true"),
];
/// Those of 1.28.0 that have to do with what we offer.
const MATE_KEYS: [(&str, &str); 7] = [
    ("disable-while-typing", "false"),
    ("motion-acceleration", "-1.0"),
    ("natural-scroll", "false"),
    ("tap-to-click", "false"),
    ("three-finger-click", "0"),
    ("touchpad-enabled", "true"),
    ("two-finger-click", "0"),
];

/// A pipe with a name. Open for both, so that neither end waits for the other or sees it end.
fn pipe(path: &PathBuf) -> File {
    assert!(Command::new("mkfifo").arg(path).status().unwrap().success());
    File::options().read(true).write(true).open(path).unwrap()
}

fn notify(from: &Program, key: &str) -> zbus::Result<()> {
    let (path, of) = ("/ca/desrt/dconf/Writer/user", "ca.desrt.dconf.Writer");
    let body = (key, vec![""], "a tag");
    let to = None::<&str>;
    from.wait(from.bus.emit_signal(to, path, of, "Notify", &body))
}

impl Gnome {
    pub fn start(bus: &PrivateBus) -> Self {
        let mouse = [
            "org.gnome.desktop.peripherals.mouse",
            "/org/gnome/desktop/peripherals/mouse/",
            "speed",
        ];
        let touchpad = [
            "org.gnome.desktop.peripherals.touchpad",
            "/org/gnome/desktop/peripherals/touchpad/",
            "send-events",
        ];
        Self::with(bus, "org.gnome.Shell", (touchpad, &KEYS), (mouse, "0.0"))
    }

    pub fn cinnamon(bus: &PrivateBus) -> Self {
        let mouse = [
            "org.cinnamon.desktop.peripherals.mouse",
            "/org/cinnamon/desktop/peripherals/mouse/",
            "speed",
        ];
        let touchpad = [
            "org.cinnamon.desktop.peripherals.touchpad",
            "/org/cinnamon/desktop/peripherals/touchpad/",
            "send-events",
        ];
        Self::with(bus, "org.Cinnamon", (touchpad, &KEYS), (mouse, "0.0"))
    }

    pub fn mate(bus: &PrivateBus) -> Self {
        let mouse = [
            "org.mate.peripherals-mouse",
            "/org/mate/desktop/peripherals/mouse/",
            "motion-acceleration",
        ];
        let touchpad = [
            "org.mate.peripherals-touchpad",
            "/org/mate/desktop/peripherals/touchpad/",
            "touchpad-enabled",
        ];
        let name = "org.mate.SettingsDaemon";
        Self::with(bus, name, (touchpad, &MATE_KEYS), (mouse, "-1.0"))
    }

    /// With the defaults of the real schemas, except that a touchpad is off with a mouse where there is
    /// such a choice. `keys`: those of its touchpads.
    fn with(
        bus: &PrivateBus,
        name: &str,
        (touchpad, keys): ([&'static str; 3], &[(&str, &str)]),
        (mouse, speed): ([&'static str; 3], &str),
    ) -> Self {
        let mut gnome = Gnome {
            program: Program::start(bus).has_the_name(name),
            folder: ratonera_sim::temp::folder("gnome"),
            touchpad,
            mouse,
            dconf: None,
        };
        let root = &gnome.folder;
        let (touchpads, mice) = (gnome.schema(touchpad[0]), gnome.schema(mouse[0]));
        fs::create_dir_all(root.join("bin")).unwrap();
        for folder in ["now", "default"] {
            fs::create_dir_all(touchpads.join(folder)).unwrap();
            fs::create_dir_all(mice.join(folder)).unwrap();
        }
        let script = concat!(env!("CARGO_MANIFEST_DIR"), "/src/gsettings.sh");
        std::os::unix::fs::symlink(script, root.join("bin/gsettings")).unwrap();
        for (key, value) in keys {
            fs::write(touchpads.join("default").join(key), format!("{value}\n")).unwrap();
            gnome.write(key, value);
        }
        fs::write(mice.join("default").join(mouse[2]), format!("{speed}\n")).unwrap();
        gnome.write_speed(speed);
        if keys == KEYS {
            gnome.write("send-events", "'disabled-on-external-mouse'");
        }
        let changed = BufReader::new(pipe(&root.join("changed")));
        let dconf = Program::start(bus);
        gnome.dconf = Some(std::thread::spawn(move || {
            let keys = changed.lines().map(Result::unwrap);
            for key in keys.take_while(|key| !key.is_empty()) {
                let (schema, key) = key.split_once(' ').unwrap();
                let is_mouse = schema == mouse[0];
                let folder = if is_mouse { mouse[1] } else { touchpad[1] };
                // The bus may have ended before.
                let _ = notify(&dconf, &format!("{folder}{key}"));
            }
        }));
        gnome
    }

    /// `PATH`, with nothing else in it: not even the real program of this computer.
    pub fn path(&self) -> String {
        self.folder.join("bin").display().to_string()
    }

    fn schema(&self, name: &str) -> PathBuf {
        self.folder.join("schemas").join(name)
    }

    /// As the person does in its page, before anybody is told.
    pub fn write(&self, key: &str, value: &str) {
        self.write_in(self.touchpad[0], key, value);
    }

    /// All touchpads, as the person does it.
    pub fn switch_touchpads(&self, on: bool) {
        let is_mate = self.touchpad[2] == "touchpad-enabled";
        let value = match (is_mate, on) {
            (true, on) => &on.to_string(),
            (false, true) => "'enabled'",
            (false, false) => "'disabled'",
        };
        self.write(self.touchpad[2], value);
    }

    pub fn are_touchpads_on(&self) -> bool {
        !["'disabled'", "false"].contains(&self.read(self.touchpad[2]).as_str())
    }

    /// The same for the speed of all mice.
    pub fn write_speed(&self, value: &str) {
        self.write_in(self.mouse[0], self.mouse[2], value);
    }

    /// An administrator has another default than the schema.
    pub fn has_default_speed(&self, value: &str) {
        let policy = self.schema(self.mouse[0]).join("policy");
        fs::create_dir_all(&policy).unwrap();
        fs::write(policy.join(self.mouse[2]), format!("{value}\n")).unwrap();
    }

    fn write_in(&self, schema: &str, key: &str, value: &str) {
        // In one go: the service may be reading.
        let new = self.folder.join("new");
        fs::write(&new, format!("{value}\n")).unwrap();
        fs::rename(new, self.schema(schema).join("now").join(key)).unwrap();
    }

    pub fn read(&self, key: &str) -> String {
        self.read_in(self.touchpad[0], key)
    }

    pub fn speed(&self) -> String {
        self.read_in(self.mouse[0], self.mouse[2])
    }

    fn read_in(&self, schema: &str, key: &str) -> String {
        loop {
            let value = fs::read_to_string(self.schema(schema).join("now").join(key)).unwrap();
            // The program empties the file before it writes.
            if value.ends_with('\n') {
                return value.trim().into();
            }
            std::thread::yield_now();
        }
    }

    /// What dconf says after that, or after any other key of any program.
    pub fn tells(&self, key: &str) {
        notify(&self.program, key).unwrap();
    }

    /// The same for the speed.
    pub fn tells_speed(&self) {
        self.tells(&format!("{}{}", self.mouse[1], self.mouse[2]));
    }

    /// Slow: a change is on its way, but the program ends before it hears what became of it.
    pub fn is_slow(&self, slow: bool) {
        self.has_file("slow", slow);
    }

    /// Those changes are made now.
    pub fn arrives(&self) {
        let late = self.folder.join("late");
        for change in fs::read_to_string(&late).unwrap_or_default().lines() {
            let mut words = change.splitn(3, ' ');
            let [schema, key, value] = [(); 3].map(|()| words.next().unwrap());
            self.write_in(schema, key, value);
            match schema == self.mouse[0] {
                true => self.tells_speed(),
                false => self.tells(&format!("{}{key}", self.touchpad[1])),
            }
        }
        let _ = fs::remove_file(late);
    }

    /// The program waits until this is over.
    pub fn while_it_waits(&self, act: impl FnOnce()) {
        let path = self.folder.join("gate");
        let mut gate = pipe(&path);
        act();
        fs::remove_file(path).unwrap();
        gate.write_all(b"\n").unwrap();
    }

    pub fn takes_changes(&self, takes: bool) {
        self.has_file("deaf", !takes);
    }

    fn has_file(&self, name: &str, there: bool) {
        let file = self.folder.join(name);
        if there {
            fs::write(file, "").unwrap();
        } else {
            fs::remove_file(file).unwrap();
        }
    }

    /// Every call of the program about touchpads, without the schema. After `memory` it was told to look
    /// only at the defaults.
    pub fn calls(&self) -> Vec<String> {
        self.calls_of(self.touchpad[0])
    }

    /// The same about mice.
    pub fn speed_calls(&self) -> Vec<String> {
        self.calls_of(self.mouse[0])
    }

    fn calls_of(&self, schema: &str) -> Vec<String> {
        let calls = fs::read_to_string(self.folder.join("calls")).unwrap_or_default();
        let schema = format!(" {schema}");
        let calls = calls.lines().filter(|call| call.contains(&schema));
        calls.map(|call| call.replace(&schema, "")).collect()
    }

    /// Those that were to change something, as `name value`. A setting that is put back has no value.
    pub fn writes(&self) -> Vec<String> {
        let calls = self.calls().into_iter();
        let writes = calls.filter(|call| !call.contains("list-recursively"));
        writes
            .map(|call| call.split_once(' ').unwrap().1.into())
            .collect()
    }
}

/// Whatever a test did.
impl Drop for Gnome {
    fn drop(&mut self) {
        let writes = self.writes();
        let changed = File::options()
            .write(true)
            .open(self.folder.join("changed"));
        changed.unwrap().write_all(b"\n").unwrap();
        let _ = self.dconf.take().unwrap().join();
        // A program that is still running can add a file meanwhile.
        for _ in 0..100 {
            if fs::remove_dir_all(&self.folder).is_ok() {
                break;
            }
            std::thread::yield_now();
        }
        if !std::thread::panicking() {
            assert_none_switches_off(&writes);
        }
    }
}
