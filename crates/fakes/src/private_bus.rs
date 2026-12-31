use ratonera_ipc::Bus;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

/// A bus of its own for one test, with nothing of the person's in reach: its own configuration,
/// address and folder. It starts only what a `.service` file in that folder names. Everything is gone afterwards.
pub struct PrivateBus {
    daemon: Child,
    address: String,
    folder: PathBuf,
}

impl PrivateBus {
    pub fn start() -> Self {
        let folder = ratonera_sim::temp::folder("daemon-bus");
        fs::create_dir_all(&folder).unwrap();
        let place = folder.display();
        let config = format!(
            r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
                "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
            <busconfig>
              <type>session</type>
              <listen>unix:path={place}/bus</listen>
              <servicedir>{place}</servicedir>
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
}

impl Drop for PrivateBus {
    fn drop(&mut self) {
        self.end();
        let _ = fs::remove_dir_all(&self.folder);
    }
}
