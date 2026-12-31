use ratonera_ipc::Bus;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::{env, fs, process};

/// A bus of its own for one test, with nothing of the person's in reach: its own configuration,
/// address and folder. Everything is gone afterwards.
pub struct PrivateBus {
    daemon: Child,
    address: String,
    folder: PathBuf,
}

impl PrivateBus {
    pub fn start() -> Self {
        Self::begin("")
    }

    /// Of a session that began before the program was installed: not even the folder for the
    /// file of the service is there yet. See `installed`.
    pub fn before_the_installation() -> Self {
        Self::begin("later")
    }

    /// As install.sh does it.
    pub fn installed(&self) {
        let folder = self.folder.join("later");
        fs::create_dir(&folder).unwrap();
        write_service(&folder);
    }

    /// `services`: the folder for them below the one of this bus.
    fn begin(services: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let folder = env::temp_dir().join(format!("ratonera-bus-{}-{n}", process::id()));
        fs::create_dir_all(&folder).unwrap();
        let place = folder.display();
        let services = folder.join(services);
        if services.exists() {
            write_service(&services);
        }
        let services = services.display();
        let config = format!(
            r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
                "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
            <busconfig>
              <type>session</type>
              <listen>unix:path={place}/bus</listen>
              <servicedir>{services}</servicedir>
              <policy context="default">
                <allow send_destination="*"/>
                <allow receive_sender="*"/>
                <allow own="*"/>
              </policy>
            </busconfig>"#
        );
        let file = folder.join("bus.conf");
        fs::write(&file, config).unwrap();
        let mut daemon = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", file.display()))
            .args(["--nofork", "--nopidfile", "--print-address"])
            .env_clear()
            .envs([("HOME", &folder), ("XDG_RUNTIME_DIR", &folder)])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("these tests need the program dbus-daemon");
        let mut address = String::new();
        let mut output = BufReader::new(daemon.stdout.take().unwrap());
        output.read_line(&mut address).unwrap();
        let address = address.trim().to_owned();
        assert!(address.starts_with(&format!("unix:path={place}/")));
        PrivateBus {
            daemon,
            address,
            folder,
        }
    }

    pub fn address(&self) -> Bus {
        Bus::At(self.address.clone())
    }

    pub fn socket(&self) -> &str {
        &self.address
    }

    /// As at the end of the person's session.
    pub fn end(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }

    /// The processes of the service that this bus has started.
    pub fn services(&self) -> Vec<u32> {
        let ours = |id: &u32| {
            let read = |file| fs::read(format!("/proc/{id}/{file}")).unwrap_or_default();
            let has =
                |text: Vec<u8>, part: &str| text.windows(part.len()).any(|w| w == part.as_bytes());
            has(read("cmdline"), "ratonera-simulated-service")
                && has(read("environ"), &self.address)
        };
        let ids = fs::read_dir("/proc").unwrap();
        let ids = ids.filter_map(|p| p.ok()?.file_name().to_str()?.parse().ok());
        ids.filter(ours).collect()
    }
}

/// The bus can start one program: the service with simulated mice.
fn write_service(folder: &Path) {
    let service = format!(
        "[D-BUS Service]\nName=io.github.ratonera\nExec={}\n",
        env!("CARGO_BIN_EXE_ratonera-simulated-service")
    );
    fs::write(folder.join("io.github.ratonera.service"), service).unwrap();
}

impl Drop for PrivateBus {
    fn drop(&mut self) {
        self.end();
        let _ = fs::remove_dir_all(&self.folder);
    }
}
