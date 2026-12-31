# Architecture

Ratonera configures mice of any brand on Linux: buttons, macros, DPI, lights, a profile for each program, and the settings of touchpads. This file says how the parts fit together. The first lines of each crate (`crates/*/src/lib.rs`) say how that crate works, and the root documentation of `crates/ipc` is the whole contract between the service and its clients.

```
 ratonera-ui (window) --+                              +-- Logitech: hidraw --- the mouse
                        +-- D-Bus -- ratonerad --------+
 ratonera (terminal) ---+           |                  +-- any other: evdev grab
                                    |                  +-- uinput: what the buttons do now
                                    +-- the desktop: window in front, pointer speed, touchpads, tray, sleep, lock
```

Only the service, `ratonerad`, holds mice. The window and the terminal ask it, and can come and go. The tray icon lives in the service but is a client with the same rights as the window. `ratonera list` only reads what Linux says about the mice. `ratonera restore` opens a mouse itself, and only if one is still owed something and the service has none.

`ratonerad` is a link to `ratonera`: one file with two names, which saves 3 MB (`crates/daemon/src/program.rs`).

## Three pillars
A change that breaks one of them does not go in.

1. **Light.** No embedded browser, no language runtime, no root service. A new dependency needs a reason, and a change that touches one of the limits below measures it again.
2. **Open.** MIT. No account, no telemetry, no network access. Adding a mouse needs data, not programming.
3. **One click solves the problem.** The most clicks for each task are a test (`window.md`).

| What | Limit | Measured in December 2026 |
|---|---|---|
| Installed size, everything included | 30 MB | 20.9 MB: window 14.3, service and `ratonera` 5.9, licence texts 0.6. Built with Rust 1.95, as releases are |
| Memory of the service | 15 MB | 7.9 to 8.2 MB with two mice; 0.7 of it is its own, the rest the program file. While it reads a file with all settings of the largest size (2.5 MB), up to 630 MB for a moment. `settings.toml` may have 4 MB: with 2.5 MB of macros it was 234 MB for a moment and 171 MB after that |
| Service while idle | 0 % CPU, no polling, except for a battery that only Linux knows: a few small files every 5 minutes (`battery.rs`) | No wake-up in 20 s with mice only looked at, in use, paused, with a still colour or with a wave, which the mouse plays by itself. **Not measured with the watch on the settings folder of KDE**, which wakes it when a file there changes |
| Service during a game | 1.5 % of one core at 1000 movements a second, and 1 % more than a relay that does nothing | 0.7 to 1.3 %, and 0.1 to 0.6 % more. Generic path, with pipes in place of the real devices |
| Window ready to click | 1 second | 66 to 79 ms, and 29 MB of memory while it is open |
| Window closed | its process ends | Yes |

All of it on one computer, with simulated mice, a private D-Bus and no real screen. A real window adds its connection to the desktop and its buffers.

What costs size: a TOML parser in the window is 0.5 MB, so the service makes and reads that text; the word lists for Burmese, Khmer, Lao, Thai, Chinese and Japanese are 3 MB, so they are left out (`crates/ui/icu/mod.rs`). Names in these scripts are shown, but a long one may break in an odd place.

## Two ways to receive buttons
| | Generic (`evdev` grab and `uinput`) | Native (the protocol of the maker) |
|---|---|---|
| Used for | every other mouse | Logitech mice with feature 0x8110 |
| Movement | passes through us | never touches us, except while a button is held that scrolls with it |
| DPI and sniper buttons | usually invisible to Linux | yes |
| If we die | the kernel frees the mouse at once | silenced buttons need the hand-back |

Native wins when the mouse has it. The buttons of one mouse never use both, and one engine serves both. The generic path is in `input.md`, the native one in `logitech.md`.

**A mouse for which nothing was changed is only looked at.** Nothing is written to it, and it does its own work. The first change takes it over, and taking the last change back hands it back.

## Crates
| Crate | Owns |
|---|---|
| `model` | Shared types, settings and their checks, device files, the clock, `REAL_MICE` |
| `ipc` | The contract: D-Bus server and client, a fake host, and tests that every host passes |
| `engine` | Pure logic, no I/O and no clock: buttons, second actions, macros, DPI steps, profile in use |
| `input` | Finding mice and touchpads in sysfs; the generic path; evdev and uinput, with fakes |
| `proto` | One module for each family of mice; so far `hidpp` (Logitech) |
| `sim` | Simulated mice, built from any device file, with faults |
| `fakes` | Only for tests, a dev-dependency everywhere: made-up desktops on a bus of their own, an X server, a mouse behind a socket. A crate because the tests of the service, the terminal and the window share them, and a change has to be seen by all three. Does not know `daemon` |
| `daemon` | The service, below |
| `cli` | `ratonera`. Never depends on `ui` |
| `ui` | `ratonera-ui`: `view` decides and knows no toolkit, `worker` talks to the service, `app` and `ui/*.slint` draw |

### The service
| Part | Does |
|---|---|
| `mouse_loop`, `native`, `generic` | One mouse, on whichever path it has |
| `service` | One thread for each mouse. Each start of a loop has a number, so late words of an older one are ignored |
| `core`, `touchpads`, `keys_to_hold`, `last_steps`, `speeds_before` | Decide everything: they get what happened and return orders. They wait for nothing but the disk, because a client may hear "saved" only when it is. A slow disk stops the other clients and `shell` for that long; the mice go on in their own threads |
| `orders` | What those are told and what they answer. No `tokio` and no `zbus`, so they can be read and tested without the rest |
| `shell` | One thread that carries out the orders: files, bus, programs, timers |
| `host` | Answers the clients |
| `own_files` | Device files of the person |
| `store` | Everything on the disk. `settings_file`: settings, backups, broken files. `files`: how a file is written. The rest are notes, above all what the desktop had before us |
| `desktop` | One module for each thing that a desktop tells or does (`desktops.md`) |
| `linux`, `simulated`, `made_up` | Real mice, simulated ones, and those of `--sim` |
| `release` | `ratonerad --release`: gives back what a dead service left behind |

It opens no mouse before the bus name is its own, so there is never a second one. `ratonerad --sim [number]` runs with simulated mice and folders of its own, and leaves the desktop alone.

**"Quit Ratonera"** in the tray menu calls `QuitAll`: the window saves its last change and closes, for which the service waits one second at most; then the service gives every mouse back and ends without an error, so systemd does not start it again. Ctrl+Q in the window saves, closes and calls `Quit`. "Stop" in Settings calls `Quit` too, and the window stays open; nothing it asks afterwards starts the service again (`NoAutoStart`). `systemctl --user stop`, an update or a crash also end only the service, and the window says so.

**Window and service are the same version**, because one package brings both. After an update the old service still runs, and the window offers to restart it. So the contract needs no old versions.

## Settings
One document with one revision, for all mice (`crates/model/src/settings.rs`).
- Shared: the profiles (a name and its programs), the macros, `auto_switch`. Then a part for each model of mouse, because the buttons of one mean nothing to another. Two mice of one model share their part: only a serial number could tell them apart.
- One profile is in use for all mice at a time. "Desktop" (`default`) always exists.
- **A mouse without a part of its own in a profile follows "Desktop"** until its first change there, which makes a copy.
- A save based on older settings is refused, so that the window and the terminal do not overwrite each other. A change is refused only for what it makes worse, not for mistakes that were there already.
- **The speed of the desktop is not in it.** It belongs to the desktop, is the same in every profile, and what it was before is noted: for each model, or once where the desktop has one for all mice. "Reset this mouse" restores it.
- All settings in one file (`all_settings.rs`): profiles, macros, every mouse and the person's own device files. Not in it: serial numbers, what is owed to a mouse, permissions, touchpads. The home folder is written as `$HOME`. Loading replaces everything, after saying how many buttons start programs, and one Ctrl+Z takes it back.

| What | Where |
|---|---|
| Settings. Without a device file a model is named after its id: `usb-1234-5678` | `~/.config/ratonera/settings.toml` |
| Device files of the person. One that was removed ends in `.toml.old`, `.toml.old-2`... | `~/.config/ratonera/devices/` |
| Yes to a mouse that also has keys | `~/.config/ratonera/with-keys/` |
| The last 5 versions of them | `~/.local/state/ratonera/backups/` |
| What a mouse is owed, one file for each | `~/.local/state/ratonera/restore-*.json` |
| Pointer speed of the desktop before the first change, for each model | `~/.local/state/ratonera/speeds/`; where one is for all mice, `speeds-gnome/`, `speeds-cinnamon/`, `speeds-mate/` |
| The device file that a mouse had last, to find its settings again when that file changes | `~/.local/state/ratonera/device-files/` |
| Settings of touchpads before the first change | `~/.local/state/ratonera/touchpads.toml` |
| Keys for the second actions that were refused or have worked, and how often each was asked for | `~/.local/state/ratonera/hold-key.toml` |
| The DPI step that a button chose last, for each model and profile (`input.md`) | `~/.local/state/ratonera/dpi-steps.toml` |
| Mice that were given back although a second profile would use them (`logitech.md`): an empty file for each model | `~/.local/state/ratonera/given-back/` |
| The sidebar of the window is folded: an empty file, by the window | `~/.local/state/ratonera/sidebar-folded` |
| "Start when the computer turns on" has been decided: an empty file | `~/.local/state/ratonera/start-decided` |
| Locks, the script for KWin, and `paused` until "Resume" or the next login | `$XDG_RUNTIME_DIR/ratonera/` |

What a mouse is owed is in the state folder and not in the runtime one, because a crash of the computer does not switch off a wireless mouse.

**Broken files.** A settings file that cannot be read is put aside and the last good one is used. A mistake in the part of one mouse concerns only that mouse, and what the file says stays there until something is changed for it. A file from a newer version is not touched, and the mice work by themselves. There is no watcher for our own file: a change by hand is noticed when somebody looks.

## Device files
`devices/<id>.toml` holds everything that is specific to one mouse, and `devices/<id>.svg` its drawing. **Data, not code:** no crate may hardcode button names, counts, DPI limits or product ids. `docs/adding-a-mouse.md` is the guide, and `crates/model/src/device.rs` has every field and names every mistake.
- What the mouse itself reports, such as its DPI range, wins over the file: a firmware update can change it.
- Ours are built into the program. Those of the person win over ours, in the same format and with the same checks. A mistake in one is a trouble in the state and concerns no other mouse.
- A file of the person never counts as consent to a mouse with keys (`input.md`), and it reaches the Logitech driver only if it names a `family`, which the window never writes: which bit is which button has to be measured first.
- `check` in `device.rs` refuses what cannot work, for everybody. `doubts` names what is most likely a mistake: `ratonera check` shows it, and no file in `devices/` may have any.
- **A file in `devices/` opens its mouse to every program of the person**, on every computer, also if Linux takes it for a keyboard: it counts as consent and brings a udev line. So its ids must be those of a mouse and nothing else, never of a receiver that serves a keyboard too.
- Never match on the id of a receiver that serves several mice (`c547`): other mice work with it too [verified: Solaar 1.1.20, `base_usb.py`]. Mice that share an id share one file: G304 and G305 are both `4074`.
- Unknown fields are refused, because that catches typing mistakes. `schema` goes up only when an old file would be misread. No scripts, expressions or raw bytes: that would be code that nobody reviews, sent to hardware.
- A mouse with odd behaviour gets a named exception in `proto`, called after the behaviour and never after the model, with a test in the simulator.

## Other families
Only Logitech is built. Facts for others are in libratbag (SteelSeries, ASUS, SinoWealth; MIT) and OpenRazer (Razer; GPL-2.0-or-later: facts only).
- A driver declares each setting as **temporary** or **stored in the mouse**. A stored one changes only when the person changes it, never on a profile switch, and the window says that it stays. SteelSeries has a separate "save" command [verified: libratbag `driver-steelseries.c`, `steelseries_commit`], Razer's DPI is sent with a "store" flag in the known code, and the known code for ASUS and SinoWealth writes to the mouse.
- Without an owner of such a mouse who has tried it, a driver only reads.
- Each family has its own list of accepted messages. A mouse that no driver recognises is never sent anything.
