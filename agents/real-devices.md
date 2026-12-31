# Real devices: what was measured, and what nobody has tried

Everything here was seen on real hardware or is named as open. It wins over every other document and over the simulator. Never write a serial number or unit id into it.

The names in brackets (T3, P5...) are used in comments of the code.

## Logitech G502 X PLUS
Through its Lightspeed receiver, in December 2026: read only with Solaar 1.1.20, then step by step with a test program that this project had then.

- HID++ 4.2. Receiver `046d:c547`, mouse `4099` behind it and `046d:c095` with a cable. Main firmware `MPM 27.00.B0016`, bootloader `BL1 42.00.B0016`, receiver `04.02.B0009`.
- Features by index: 0x0000, 0x0001, 0x0003 v4, 0x0005, 0x1D4B, 0x0020, 0x1004 v3, 0x2201 v2, 0x2121, 0x8071 v2, 0x8081 v2, 0x8100 v0, 0x8110 v0, 0x8060 v0, 0x1500, 0x00D0 v3 (firmware update, never touch), 0x1802, 0x1806 v8, 0x1805, 0x1E00, and hidden ones. Absent: 0x1B04, 0x8010, 0x1001, 0x2202, 0x8061, 0x8090.
- Lights, 0x8071: zone 0 has Disabled, Static, Breathe and Cycle. The wave is in the list of zone `FF`, which was not asked for here (`lights.md`). 0x8081 lists the lights 1 to 8.
- Stored profiles: 5 places, 1 and 2 turned on, 11 buttons and 11 for G-Shift, DPI steps 800, 1200, 1600, 2400, 3200. 16 parts of 255 bytes, profile format 5.
- To Linux it is one node with keyboard keys, both wheels with high resolution, and `ABS_VOLUME`.

| Question | Answer |
|---|---|
| Does turning on the button reports disturb the clicks? (T1) | No. Clicks go on, and reach Linux before our report |
| Which bit is which button? (T2) | All 11 are reported: 0 left, 1 right, 2 middle, 3 back, 4 DPI shift, 5 forward, 6 tilt left, 7 tilt right, 8 behind the wheel, 9 DPI up, 10 DPI down. What is held when the reports start is not told |
| Does a 0 in the button table silence? (T3) | Yes: `back` and `dpi_down` were reported to us, with no native click and no change of the DPI |
| Handing back (T3b) | Table and mode read back as before |
| DPI, 0x2201 (P5) | Accepted in onboard and in host mode, and **temporary**: gone after switching off and on |
| Polling rate, 0x8060 (T9) | Refused in onboard mode with error 2, accepted in host mode |
| Host mode | The profile number reads 0; DPI and lights stay. Leaving it gives back the mouse's own DPI and rate |
| Stored memory (P1, P10) | Identical before and after everything |
| Round trip (P4) | Half within 9 ms, 99 of 100 within 12.4 ms, longest 13 ms, none lost |
| Switched off (P3) | The receiver says so by itself and answers a ping with HID++ 1.0 error 8. On again it says so by itself, and answers within 4 to 30 ms |
| DPI buttons in onboard mode (P2) | Each press is told as a DPI step |
| Lights: is a colour sent as "not stored" with 0x8071 gone after switching off? (P6) | Yes, two times of two, in onboard and in host mode. In onboard mode it was once accepted and not shown (`lights.md`, 5.2) |
| Lights in the service: the effects, and a colour for each light with 0x8081 | Both are seen. The mouse answers every page of the list of lights with the first one (`lights.md`, 5.3) |
| Wheel tilt in the service | Scrolls to both sides, seen in a browser |
| Generic path on this mouse (G3) | What comes in goes out, no key lost; 0.01 ms added for 99 of 100 of 8,000 events, 0.04 at most |

**Daily use for some hours,** with earlier states of the program: reassigned buttons, scroll settings and "Drag to scroll" on the native path. Nothing was measured, and no game was played.

### Open on this mouse
| Id | Question |
|---|---|
| S1, P3 | What survives sleep: host mode, the button table, the lights; whether a ping wakes it. It did not fall asleep within 4 minutes, perhaps because the desk vibrated. **So nothing in the program may wait for sleep or count on it** |
| P2 | Order of 0x1D4B and 0x41 after sleep |
| P5 | To which DPI step it returns when it leaves host mode: the one chosen before, or the first of the stored profile. Begin with another step than the stored one |
| P12 | Whether the DPI or the step that can be read changes while DPI shift is held. Once nothing changed and nothing was told, but it was not certain which button was down: repeat it |
| T3b | Whether the wheel tilt works natively after a hand-back. Count `REL_HWHEEL`; do not ask whether a page scrolls |
| T4 | Delay from the press to our key, and of a DPI change. No target for the part of the radio; that of Ratonera under 1 ms |
| T5 | First delay and interval of a tilt that is held |
| T6, P9 | Cable in and out: nodes, device byte, whether the radio link drops, how long until the mouse is taken again |
| T7 | Mouse switched off while a key is held: released within 2 s? |
| T8 | Whether silencing a button that is down swallows its release |
| T10 | `kill -9` with a key held: key up at once, all buttons native after `--release`? |
| T11 | Whether games see each press of a macro with 4 ms between events, and a click whose down and up come together |
| T12 | A drag with a reassigned button across a change of the profile |
| P7 | **Lights:** the same as P6 for a picture with 0x8081. Others have seen that it stores nothing (`lights.md`, section 9). And is the order of the lights 3 4 8 7 6 5 2 1, from left to right, with 2 above 1? |
| P8 | Does the wave of the mouse show, and which way does each of its two directions run? The window says only "Reverse direction" until this is known |
| P11 | Whether the mouse turns its lights off and brings our colour back by itself when only the effects are claimed (`01 01 00`). Then our own watch over its rest can go. Also: whether it still sleeps when nobody looks after a claim. If it does, the release after a long rest can go (`lights.md`, section 2) |
| | Lights in the service: is the colour there right after waking the mouse, does it flicker when it is sent a second time, and does the mouse's own light come back when Ratonera ends? Only simulated so far |
| | Whether the driver hears *every* button while the input node is grabbed for "Drag to scroll": it was tried, but nobody counted (libratbag issue 1831 reports trouble) |
| | The places of the eight lights, and the drawing, which was made without a photo |

**Not tried on any real mouse:** every other model, 0x2202, 0x8061, 0x1000, 0x1001, 0x8070, a mouse of another brand, a polling rate above 1000 Hz through the generic path (G3), HID++ over Bluetooth.

## Trying a real mouse
Nobody but the person at the computer does this, with a second pointing device in reach and other programs for mice closed. It needs a build with `real-mice`. If something is odd: `ratonera restore`, or switch the mouse off, wait 5 seconds, switch it on.

What to do when a mouse is not as expected:

| What is seen | Then |
|---|---|
| Other buttons, bits or features than the device file | Fix the file: write what was measured |
| The table reads all zeros in onboard mode | Nothing: the driver leaves its buttons to the mouse, because it cannot tell which one is the left |
| Clicks stop with the button reports on | See whether they work in host mode with the full table; if they stay dead, use the generic path |
| A 0 does not silence | Try HID button 16, which few programs use [assumption]; if that fails too, only DPI, shift and profile buttons can be reassigned |
| Not all works after the hand-back | See whether switching off and on repairs it. Then reassigning must be opt-in, with a warning |
| Something in the stored memory changed | Stop all writes until the cause is known |
| A colour stayed after switching off | The mouse stores it: send it no colour again, and take the model out of `REVIEWED` if it is there. `PROVEN` stays as it is for that kind of request |

`PROVEN` in `crates/proto/src/hidpp/lights.rs` decides what real mice are offered, and `REVIEWED` beside it which models. Changing them needs a review; `lights.md`, sections 2 and 9, has the evidence for what is offered now. Each kind of request is proven by itself, because each has its own mark at another place.

## Before a mouse counts as `verified`
Besides the list in `docs/adding-a-mouse.md`, for a Logitech mouse on the native path:

1. DPI 100, 800, 1600 and the highest, and every polling rate, read back the same.
2. A button set to another key, pressed 20 times: 20 downs, 20 ups, no native click. A combination held for 2 s: right order, nothing stays down.
3. Second actions, with the two buttons let go in both orders. Macros in all modes, with a change of profile in the middle.
4. An app with a profile and back, 10 times: profile, DPI and rate follow within 300 ms.
5. Mouse off for 15 s and on; suspend and resume: every setting is there again within 3 s.
6. `systemctl --user stop ratonerad`, then `kill -9`: native buttons within 2 s; after the second the service comes back with the settings.
7. The stored memory is the same as before, read with another program: Ratonera does not show it. Two hours of a real game without a lost or doubled click.

A failure in 2, 5, 6 or 7 blocks a release.

## Desktops
Seen on a real KDE Plasma with Wayland, with earlier states of the program: installing with `packaging/install.sh`, the service and the window, a new DPI on the screen, "Quit Ratonera", and that a change in KDE's touchpad settings shows in the open window. On a private KWin 6.8.4 without a screen, with simulated mice: the script, the icon in KDE's own list, one window after two starts, which comes to the front on Wayland and X11. On a private Xwayland 26.1: `x11.rs`, with no wake-up in 20 s without a change. The rest was only tried against made-up desktops, or in virtual machines:

**In virtual machines**, December 2026: the real desktops on Arch Linux with QEMU's USB mouse, which has five buttons, and a made-up touchpad. Kernel 7.3.11, systemd 263, graphics drawn by the processor. Nobody has used it there day by day, and nothing of a Logitech mouse was in it.

| | GNOME 51.2 | Cinnamon 6.8.7 | Xfce 4.20 | MATE 1.28 | Sway 1.12 | Hyprland 0.57.2 | i3 4.25.1 |
|---|---|---|---|---|---|---|---|
| Session | Wayland | X11 | X11 | X11 | Wayland | Wayland | X11 |
| `install.sh`, window, a reassigned button, native buttons after "Quit" | Yes | Yes | Yes | Yes | Yes | Yes | Yes |
| Profile follows the window in front | With "Focused Window D-Bus" 12, not without it | Yes | Yes | Yes | Yes | Yes | Yes |
| Starts at login, once, and not when switched off | Yes | Yes | Yes | Yes | With the line | Yes | With the line |
| Icon | With AppIndicator | Yes | Yes | Yes | Yes, without a menu | In Waybar | Not shown by i3bar |
| Touchpad settings | Yes | Yes | No | Yes | No | No | No |
| Pointer speed | Yes, for all mice | Yes, for all mice | No | Yes, for all mice | No | No | No |
| After uninstalling | No access, file or folder is left, only the person's own settings and the older ones | the same | the same | the same | the same | the same | the same |

Also there, GNOME with that extension: Wayland and X11 windows, switched off and on, locked and unlocked, a window that closed behind the lock, one that opened behind the overview, a new login; no wake-up in 20 s, and no title in the journal or our files. The pointer speed on GNOME, Cinnamon and MATE: measured in pixels at the slowest, middle and fastest value, changed on both sides, `kill -9` with the speed changed, given back with and without a value that the person had chosen, two mice at once and a new login on GNOME, "Reset all mice" with the mouse unplugged, a speed that the person set since, quitting right after a reset; no wake-up in 15 s. `kill -9` of the service on GNOME, with a new one 4 s later. The touchpad settings on MATE, with two made-up touchpads, one of them built in: each setting from Ratonera and from MATE, read in the X server, in dconf and on MATE's page; "Mac-style touchpad" on and off; `kill -9` with five settings changed; given back, also what the person had set since, with nothing left in dconf of what was never chosen; changed while the touchpad was off; turned on with `ratonera touchpad on`; no wake-up in 20 s. Taking the access back on Debian 12 with systemd 252, without a desktop, for `reload-rules.sh` and the scripts of the `.deb`; those of the Arch package on Arch. The script also interrupted by signals, on Debian 12. GNOME 43 on Debian 12: it leaves our file for autostart alone, and systemd starts the service once. i3 with a service that needs 7 s to end after a new login: the next one takes over.
Not tried there: games, sleep and lock, two screens, scaling, unplugging, macros, "Drag to scroll", other distributions with a desktop.

Open, and welcome as a report from whoever has one:

| Id | Question |
|---|---|
| G1 | Does the pointer feel the same through our virtual mouse? KWin's settings are copied; what else differs? |
| G4 | Do games with anti-cheat accept the virtual mouse? |
| | Are Proton, native and gamescope games recognised? Does Alt+Tab, before it is let go, switch no profile? Do 120 and 400 ms feel right? |
| | Does the script come back after a restart of KWin? |
| | Does the profile follow, and does the service start at login, on LXQt, KDE on X11, a Hyprland with `hyprland.conf`, and the others in daily use? |
| | Does the menu of the icon work on KDE and Waybar? Is the icon in the colour of the panel? |
| | Does a new DPI show in front of a game that fills the screen? |
| | Does the window to choose a file open in front of ours? Does "Allow" show the password dialog and work? |
| | "Drag to scroll": distance, direction and speed in the hand |
| | The window with a screen reader, and at 125 % and 150 % |

## Packages
Seen in containers, with the commands of the README: the real packages install, run and go away again on Arch, Debian 12 and 13, Ubuntu 22.04 and 24.04, Fedora 43 and 45 and openSUSE Tumbleweed, and the `.tar.gz` on Debian 12. zypper takes an unsigned package only with `--allow-unsigned-rpm`, dnf takes it as it is. In virtual machines with a mouse: the package for pacman on Arch, with its window on GNOME, and the scripts of the `.deb` on Debian 12, with empty programs. A copy of `install.sh` and a package can be there together, seen on Debian 12 and Arch: each goes away without touching the other, and an enabled service stays enabled. Open: a `.deb` or `.rpm` on a real desktop without Solaar's udev rule, "Allow", and anything for ARM.

## Touchpads
**Only one thing was seen on a real one:** a change in KDE's own settings shows in the open window (part of L2). Nothing that Ratonera writes was tried. With a mouse beside it, about ten minutes, and the page of the desktop open to put things right. Ratonera cannot switch a touchpad off; L3 and L4 ask you to do that yourself.

| Id | Question | Good if |
|---|---|---|
| L1 | Do the settings act at once? Note what the desktop shows, change each one, then "Restore original settings" | You feel each change; the desktop shows the same, and in the end what you noted |
| L2 | Is a change in the desktop's page seen at once, without a click in Ratonera? | The new value is there within a second |
| L3 | Switch the touchpad off with its key, then `ratonera touchpad on`; the same with "Turn on" | It works again both times |
| L4 | Turn on the desktop's "off while a mouse is connected", reassign a button of a mouse, then unplug mouse and receiver with the service running | The touchpad works: our virtual mouse does not count as one |
| L5 | On GNOME, Cinnamon and MATE: does it all work when the service runs from its systemd unit, which has `NoNewPrivileges`? How long does one change take? | L1 to L3 pass; no longer than a blink |
