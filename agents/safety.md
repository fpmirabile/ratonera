# Safety

What a change must never break: somebody's mouse, their privacy, and the licence of the project.

## Mice
1. **Never write to the lasting memory of a mouse.** The calls of feature 0x8100 that write or erase it do not exist in the code. Setting the mode (0x8100 function 1) and the button table (0x8110 function 4) is allowed: both are gone when the mouse is switched off.
2. **No firmware features**, not even to read them.
3. **Every message passes the accepted list** (`RULES` in `crates/proto/src/hidpp/guard.rs`): feature, function and a check of the parameters. Anything else is refused before a byte is written. A new entry names its source, and the diff of that list is what a reviewer reads first. Nothing is ever written to a receiver.
4. **The left click always works.** It cannot be silenced or reassigned. Which slot is "left" is checked against the mouse and not only against the device file, because a wrong file would protect the wrong button.
5. **Whatever is changed is given back** on every way out. What the mouse had is on disk before the first change, and that file means "still owed" until the hand-back was read back. A mouse must never be left with silent buttons or without movement.
6. **Lights are changed only after the person has chosen something** on the page "Lighting", and "Device default" gives them back. Three requests carry a mark for "do not store this"; if a mouse ignored it, each change of the profile would overwrite the colours that somebody stored. So a kind of request is offered only after it was shown that a mouse forgets what it is told (`PROVEN` in `crates/proto/src/hidpp/lights.rs`), and only to the models in `REVIEWED` beside it, whatever a person's own device file says (the evidence is in `lights.md`, sections 2 and 9). The zones of older mice (0x8070) are still left alone.
7. **A guess is never written down as a fact.** Look features up, do without what is missing, and say so. A fact about hardware names its source and the device; `[assumption]` marks what nobody has checked.

## Real devices
- Tests use simulated mice, a private D-Bus and made-up programs. They never open `/dev/hidraw*`, `/dev/uinput`, `/dev/input/*` or the session bus of a person, load scripts into KWin, open windows, install anything or enable services. An AI that works on this code keeps to the same.
- Opening a real device needs the Cargo feature `real-mice`, with which tests refuse to compile.
- Only commands that a person runs by hand, with a second pointing device in reach, touch a real mouse (`real-devices.md`).
- Way out for everything on a Logitech mouse: switch it off, wait 5 seconds, switch it on.

## Other programs
Never stop another program: name it. When something changes the mouse under us, we put it back once, and if it happens again within a minute we hand the mouse back and stop. Never hide from anti-cheat software, imitate the device of a maker, or randomise timing to look human.

## Private data
**Never logged, recorded or sent:** serial numbers, unit ids, key codes, contents of macros, window titles, environments of processes, command lines. No keyboard is ever read; the exceptions for mice that are also keyboards are in `input.md`. The key held for the second actions is told by the desktop, which the person allows, and no other key with it: no way that sees more, such as a key grab on X11, may take its place (`desktops.md`).

What a dump of a Logitech mouse gives away, for whoever records or pastes one:

| Data | Where it is |
|---|---|
| Unit id, usually equal to the serial number | 0x0003 function 0, bytes 1-4 [verified: Solaar 1.1.20, `hidpp20.py:1825`] |
| Serial numbers of the receiver and of what is paired | Registers of the receiver [verified: `receiver.py:179-181, 286-295`] |
| Names of computers | 0x1815 [verified: `hidpp20.py:2064-2080`] |
| Name typed by a person | 0x0007 |
| Macros (perhaps with passwords), names of profiles | The stored profiles, 0x8100 function 5. Keep only a hash |
| Serial number in sysfs | `HID_UNIQ` [verified: Linux, `hid-logitech-hidpp.c`] |

The output of `solaar show` has the first ones in it. Keep a dump of your own mouse in `hardware-private/`, which git ignores, and never use one as test data: write by hand what the test needs.

## Settings from strangers
A button can start a program and a macro can type anything. Before a file with settings is loaded, the window and `ratonera load` say how many buttons start programs, name the first of them, and say that there are macros. Any program of the same person can change the settings over D-Bus; it could already do as much by itself. Never serve this on the system bus. `SECURITY.md` says openly what installing Ratonera allows.

## Licences
The project is MIT. **No code is copied or adapted from other projects**, only facts, with their source named where they are used. Solaar and OpenRazer are GPL-2.0-or-later, g502-hub is GPL-3.0-or-later, OpenMouse's mouse-protocol is AGPL-3.0. A new dependency needs a licence that `deny.toml` accepts. Drawings of mice are original or under a licence that MIT can carry, with a credit: no pictures or logos of the maker, nothing traced from them.
