# Building and testing

No mouse, screen or desktop is needed. `CONTRIBUTING.md` has the commands that a pull request must pass. While working, test only the crate in question.

- Rust 1.95 for the window, 1.91 for the rest (`--exclude ratonera-ui`).
- The tests need the program `dbus-daemon`. They start a bus of their own and never use yours.
- **Built like this nothing can open a real device.** Only the Cargo feature `real-mice` adds that. Compiling and linting with it is fine; tests refuse to compile with it, and `--sim` works without it.
- Run Cargo inside the project: `.cargo/config.toml` makes the window 3 MB smaller.
- Cargo never deletes old builds, and `target/` can grow over 10 GB: delete `target/debug` then. `CARGO_INCREMENTAL=0` keeps it smaller. Do not build in `/tmp`, which is in memory on many systems.

## Rules for tests
- **Time is simulated, never waited for.** The whole set runs in 30 to 60 seconds once built, and no test should take over 6. A test that does not end is a bug in the code until proven otherwise.
- **Waiting a moment to show that nothing happens** is allowed only with a real process or a bus, which have no simulated clock. On a slow computer such a test passes although the code is wrong. So where `Core` can show the same, test it there. Short steps in a loop with a limit are fine.
- A bug fix comes with a test that failed before it.
- `HOME` and all `XDG_*` folders of a program under test are temporary ones, and made-up programs (`gsettings` and others) come first in its `PATH`.
- Random tests use proptest; `PROPTEST_CASES=10000 cargo test -p ratonera-engine` runs them longer.

## What takes the place of the real things
| Real | In tests | Where |
|---|---|---|
| A Logitech mouse and its receiver | Raw HID++ reports from a simulated one, built from any device file | `crates/sim` |
| Any other mouse, `uinput` | `FakeMouse`, `FakeDesktop` | `crates/input/src/fake.rs` |
| The clock | `Time` that a test moves on | `crates/model/src/clock.rs` |
| The service, for the window and the terminal | `FakeHost`, `ratonera-simulated-service` | `crates/ipc/src/fake.rs` |
| KWin, logind, systemd, panels, notifications | Programs on a private bus | `crates/fakes/src/desktop.rs` |
| The portal for the key of the second actions, as on KDE, GNOME and Hyprland | A program on a private bus | `crates/daemon/tests/it/fake_portal.rs` |
| Settings of GNOME, Cinnamon and MATE | A bus name and a made-up `gsettings` | `crates/fakes/src/gnome.rs`, `gsettings.sh` |
| The shell of GNOME with "Focused Window D-Bus" | A program on a private bus | `crates/fakes/src/gnome_shell.rs` |
| An X server | A socket that answers | `crates/fakes/src/x11.rs` |
| The screen | Slint's testing backend with the renderer that people get | `crates/ui/tests/it/common.rs` |

**The simulator speaks raw reports**, so everything above `read` and `write` is the code that people get. Its feature indexes are shuffled, so that a hardcoded one fails. It has faults to inject: lost, late, doubled and busy replies, garbage, other programs, link loss at any moment, a mouse that changes under us. By default it does what a real G502 X PLUS did.
- What nobody has seen has a switch in `Unknowns`, and what other models may do differently has one in `Model` (`crates/sim/src/hidpp.rs`). **The code must pass with both positions.** When a test on a real mouse decides one, the default changes and the result goes into `real-devices.md`.
- It has a forbidden list of its own (`crates/sim/src/hidpp/rules.rs`), written apart from the guard of the driver, so that a mistake in one does not hide in the other.
- `crates/sim/tests/devices/paper-g305.toml` is a mouse with other features (0x1000, one zone of lights), for the paths that the G502 X PLUS does not use.

**The made-up desktops are as unhelpful as the real ones.** The made-up KWin sends no signal when a property changes and says "all well" to a write that it ignores; code that counts on more would pass the tests and never work. They also check that nothing ever switches a touchpad off (`assert_none_switches_off`).

**What none of this proves:** that a mouse obeys, how the radio behaves, what is stored for good, and what our reading of the sources got wrong. That is `real-devices.md`.

## One set of tests for every host
`contract_tests!` and `touchpad_contract_tests!` in `crates/ipc/src/contract.rs` run against the fake host, with and without a bus, and against the real service with simulated mice. A new call gets its tests there, so that the fake one cannot drift away.

## The window
- The tests in `crates/ui/tests/it/` do the tasks of `window.md` with real clicks and fail if one takes more than allowed. `contrast` checks each pair of colours.
- `cargo run -p ratonera-ui --example images [part of a name]` draws every page and state, dark and light, in three sizes, into `crates/ui/images/`, without opening a window. Look at them after a change of the look. The scenes are in `crates/ui/tests/it/scenes.rs`. `--example readme` makes the pictures in `docs/images/` again, all with one command; it needs ffmpeg for the film. Look at them too: they show the words of the window.
- To click through it yourself, with a simulated service:

  ```sh
  cargo build -p ratonera-ipc -p ratonera-ui
  echo '<busconfig><type>session</type><listen>unix:tmpdir=/tmp</listen><policy context="default"><allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/></policy></busconfig>' > target/bus.conf
  dbus-run-session --config-file=target/bus.conf -- sh -c 'target/debug/ratonera-simulated-service & sleep 1; target/debug/ratonera-ui; kill $!'
  ```

  **Keep the config file and the paths.** A window that finds no service starts one, and an ordinary private bus knows the service files of the computer: it would start an installed Ratonera, which opens the real mouse. This bus can start nothing. An AI leaves this to the person, because it opens a window on their desktop.

## Measuring
The limits are in `architecture.md`. Measure release builds.
- **Size:** `packaging/build.sh` prints the installed size.
- **Window:** `crates/ui/examples/measure.rs` gives the time until the first click, the time of a frame and the memory; its first lines have the commands.
- **Wake-ups:** run `ratonerad --sim` on a private bus and compare the context switches in `/proc/<pid>/task/*/status` over 20 seconds.
