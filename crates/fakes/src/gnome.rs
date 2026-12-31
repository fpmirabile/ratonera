//! GNOME and Cinnamon as far as their touchpads go: a name on a private bus, `gsettings.sh` as the
//! program `gsettings`, and what dconf says.
use crate::PrivateBus;
use crate::desktop::{Program, assert_none_switches_off};
use std::fs;
use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::Command;
use std::thread::JoinHandle;

/// GNOME or Cinnamon, with a made-up program `gsettings` in a folder of its own.
pub struct Gnome {
    program: Program,
    folder: PathBuf,
    schema: String,
    /// Tells of every change that the made-up program makes, like the real dconf. Source: `Notify`
    /// in `service/dconf-writer.c` of dconf 51.0, and nothing if the value was there already.
    dconf: Option<JoinHandle<()>>,
}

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
        Self::with(bus, "org.gnome.Shell", "org.gnome.desktop")
    }

    pub fn cinnamon(bus: &PrivateBus) -> Self {
        Self::with(bus, "org.Cinnamon", "org.cinnamon.desktop")
    }

    /// With the defaults of the real schema, except that it is off with a mouse.
    fn with(bus: &PrivateBus, name: &str, schemas: &str) -> Self {
        let mut gnome = Gnome {
            program: Program::start(bus).has_the_name(name),
            folder: ratonera_sim::temp::folder("gnome"),
            schema: format!("{schemas}.peripherals.touchpad"),
            dconf: None,
        };
        let root = &gnome.folder;
        for folder in ["bin", "now", "default"] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        let script = concat!(env!("CARGO_MANIFEST_DIR"), "/src/gsettings.sh");
        std::os::unix::fs::symlink(script, root.join("bin/gsettings")).unwrap();
        fs::write(root.join("schema"), format!("{}\n", gnome.schema)).unwrap();
        for (key, value) in [
            ("click-method", "'fingers'"),
            ("disable-while-typing", "true"),
            ("natural-scroll", "true"),
            ("scroll-speed", "1.0"),
            ("send-events", "'enabled'"),
            ("speed", "0.0"),
            ("tap-to-click", "true"),
        ] {
            fs::write(root.join("default").join(key), format!("{value}\n")).unwrap();
            gnome.write(key, value);
        }
        gnome.write("send-events", "'disabled-on-external-mouse'");
        let changed = BufReader::new(pipe(&root.join("changed")));
        let folder = format!("/{}/", gnome.schema.replace('.', "/"));
        let dconf = Program::start(bus);
        gnome.dconf = Some(std::thread::spawn(move || {
            let keys = changed.lines().map(Result::unwrap);
            for key in keys.take_while(|key| !key.is_empty()) {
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

    /// As the person does in its page, before anybody is told.
    pub fn write(&self, key: &str, value: &str) {
        // In one go: the service may be reading.
        let new = self.folder.join("new");
        fs::write(&new, format!("{value}\n")).unwrap();
        fs::rename(new, self.folder.join("now").join(key)).unwrap();
    }

    pub fn read(&self, key: &str) -> String {
        loop {
            let value = fs::read_to_string(self.folder.join("now").join(key)).unwrap();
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

    /// Slow: a change is on its way, but the program ends before it hears what became of it.
    pub fn is_slow(&self, slow: bool) {
        self.has_file("slow", slow);
    }

    /// Those changes are made now.
    pub fn arrives(&self) {
        let late = self.folder.join("late");
        for change in fs::read_to_string(&late).unwrap_or_default().lines() {
            let (key, value) = change.split_once(' ').unwrap();
            self.write(key, value);
            self.tells(&format!("/{}/{key}", self.schema.replace('.', "/")));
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

    /// Every call of the program, without the schema. After `memory` it was told to look only at
    /// the defaults.
    pub fn calls(&self) -> Vec<String> {
        let calls = fs::read_to_string(self.folder.join("calls")).unwrap_or_default();
        let schema = format!(" {}", self.schema);
        calls.lines().map(|c| c.replace(&schema, "")).collect()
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
