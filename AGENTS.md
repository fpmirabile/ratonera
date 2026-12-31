# Ratonera, for coding agents

Ratonera configures mice of any brand on Linux: buttons, macros, DPI, lighting, a profile for each app. Rust, MIT. A service (`ratonerad`) holds the mice; a window (`ratonera-ui`, Slint) and a terminal program (`ratonera`) talk to it over D-Bus.

It has to stay light, open, and an app where one click solves the problem.

## Commands

```sh
cargo test -p ratonera-engine      # while working: only the crate that you change
cargo run -p ratonera-ui --example images panel   # draws pages of the window into crates/ui/images/
```

Before a pull request, all commands in [CONTRIBUTING.md](CONTRIBUTING.md#change-the-code) have to pass. Everything runs without a mouse, a screen or a desktop. A window that changed: draw its pictures and look at them.

## Never

A mistake here can break somebody's mouse or read their keyboard.

- Never open `/dev/hidraw*`, `/dev/uinput` or `/dev/input/*`, and never run a program built with the feature `real-mice`. Compiling with it is fine. Only the person tries a real mouse, by hand.
- Never use `sudo`, install anything, enable or stop services, talk to the session bus of the person, or change the settings of their desktop. Tests bring a bus of their own.
- Never write code that stores anything in the memory of a mouse or touches its firmware. A new message to a mouse goes into the accepted list, with its source.
- Never invent an id, a code, a bit or a source. What is not known is left out, or called unknown.
- Never copy code from other projects: most of them have another licence. Facts are fine, with their source.
- Never put a serial number, or anything else about the person, into a file, an issue or a test.
- Never weaken, skip or delete a test to make it pass.

## Which file to read

Before you change something, read each file whose row fits your work, and no other.

| Work | File |
|---|---|
| Finding which part does what; a change in more than one crate; where settings are kept; the limits on size and memory | [agents/architecture.md](agents/architecture.md) |
| Any change of Rust code: crates and modules, types, errors, tests, comments | [agents/rust.md](agents/rust.md) |
| Adding a mouse for a person | [agents/adding-a-mouse.md](agents/adding-a-mouse.md) |
| Anything that is sent to a mouse or opens a device; logs and other private data; a new dependency, or facts from another project | [agents/safety.md](agents/safety.md) |
| Writing or running tests, the simulator, made-up desktops, pictures of the window, measuring size and speed | [agents/testing.md](agents/testing.md) |
| The window: look, words, arrangement | [agents/window.md](agents/window.md) |
| Logitech mice: HID++ messages, giving the mouse back | [agents/logitech.md](agents/logitech.md) |
| Lights of Logitech mice (read `logitech.md` first) | [agents/lights.md](agents/lights.md) |
| Linux input, the button engine, macros | [agents/input.md](agents/input.md) |
| KDE, GNOME, wlroots, X11: app in front, pointer speed, the key held for second actions, lock and sleep, tray | [agents/desktops.md](agents/desktops.md) |
| Touchpad settings | [agents/touchpads.md](agents/touchpads.md) |
| Before you rely on how a real mouse or desktop behaves, or write down what a person has tried | [agents/real-devices.md](agents/real-devices.md) |
| The commands of `ratonera`, the files that it keeps, uninstalling | [docs/terminal.md](docs/terminal.md) |
| Packages, the udev rule, the systemd service, CI, releases | [agents/packaging.md](agents/packaging.md) |

## Issues and pull requests

Write at most 5 sentences: what changes, why, and how it was tried. Say only what was really done, and name what was not tried. No list of the changed files, no headings, no summary of the summary. Fill in the form that is there. The person reads it before it is sent, and answers for it as if they had written it.
