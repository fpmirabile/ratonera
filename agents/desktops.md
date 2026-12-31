# Desktops

For `crates/daemon/src/desktop/`. Buttons, macros, DPI and lights do not depend on the desktop. What does has one module for each task, and without it the window says in plain words what is missing. Only of a touchpad it says nothing: that is in `ratonera status`.

`[verified: ...]` was read in that source, `[assumption]` was not. `[VM]` was seen in a virtual machine with Arch and a simulated USB mouse, on the versions that `real-devices.md` lists. `KW` = KWin 6.8.4, `src/`. What was tried on a real desktop is in `real-devices.md`.

| Task | KDE | Sway, Hyprland and similar | X11 | GNOME |
|---|---|---|---|---|
| Which program is in front | KWin script | `wlr-foreign-toplevel-management` | `_NET_ACTIVE_WINDOW` | With an extension that the person has |
| Pointer speed | KWin on D-Bus, for each mouse | Not built | Cinnamon and MATE, as GNOME | `gsettings`, for all mice together |
| Settings of touchpads (`touchpads.md`) | KWin, for each | Not built | Cinnamon and MATE, as GNOME | `gsettings`, for all together |
| A key held for the second actions | From Plasma 6 | Hyprland; not Sway | If the desktop has the portal | From 48 |
| Tray icon | Yes | If the bar has a tray; swaybar shows no menu | If the panel has one; i3bar does not show ours | With an extension |
| Start with the computer | systemd | Hyprland 0.57: systemd. Sway: a line | Cinnamon: systemd. Xfce, MATE, LXQt: `autostart`. i3: a line | systemd |
| A new DPI or profile on the screen | Like the volume | Notification | Notification | Notification |

A new desktop is a module and a pull request. Without a source for the window in front, a profile can still be chosen by hand, from the window, the tray, a terminal or a mouse button.

## KWin
### Window in front
Only a script inside KWin knows it. The service writes `focus.js` into its runtime folder, loads it over D-Bus and is called back (`kwin.rs`).
- `workspace.activeWindow` and `windowActivated`, which also fires with null [verified: KW scripting/workspace_wrapper.h:64,172].
- **All arguments are strings.** `callDBus` drops `undefined` ones without a word, which changes the signature [verified: KW scripting/scripting.cpp:310-336].
- **The script calls our unique name, not `io.github.ratonera`.** One that is left from a crash then talks to nobody, and cannot start a service that the person stopped.
- Titles of windows are never sent. An answer counts only from the owner of `org.kde.KWin`.
- Unload, wait until it is gone, load: unloading is deferred, and loading a name that is still there returns -1 [verified: scripting.cpp:783-820].
- **`/Scripting.start()`, not `Script<id>.run()`:** the id is the length of the list, so it can reach somebody else's script [verified: scripting.cpp:815]. `start()` is harmless for those that run.
- Errors of a script reach only the log of KWin. After a crash KWin starts without our script, and takes its name before it has `/Scripting`, so the first attempts may fail.
- Not an installed KWin script: it would change the person's configuration and stay after uninstalling.

### Pointer settings
Each device is an object with writable properties, named after its node, such as `event5` [verified: KW backends/libinput/device.h:113-121]. The settings of the real mouse are copied to our virtual one each time either appears (`SAME` in `kwin.rs`).
- **KWin never tells that a property has changed**, although its D-Bus description says so [verified: KW backends/libinput/device.cpp:458-461, connection.cpp:57-67]. It writes each accepted change into `kcminputrc` at once, so the service watches that folder with inotify and asks after a change (`kwin_file.rs`).
- **A write that a device does not support answers "all well"** [verified: device.cpp:505-803], so everything is read back.
- `event5` can be another device a moment later. Vendor, product and name are compared before each write.

## Which program a window is
| Kind | What the desktop sees |
|---|---|
| Proton (X11 driver) | class `steam_app_<id>`, or `steam_proton` [verified: ValveSoftware/wine proton_10.0, winex11.drv/window.c:1114-1131] |
| Proton (Wayland driver) | the name of the Windows process, **no Steam id** [verified: winewayland.drv/wayland_surface.c:253] |
| Plain Wine | the name of the Windows process [verified: winex11.drv/window.c:1168-1174] |
| umu (Lutris, Heroic) | `steam_app_<id>`; the fallback id is no real game [verified: umu_run.py:137-139, 279-282] |
| Native game | whatever the engine sets [assumption] |
| gamescope | always `gamescope` [verified: gamescope WaylandBackend.cpp:1454,1687] |

- Steam starts games as `reaper SteamLaunch AppId=<id> -- ...` [assumption]. Looking for it in the processes above the window gives all of them the same name, `steam_app_<id>`. For gamescope without it, the names of the programs inside are used.
- The environment of a game has the id too, and is **not** read. `/proc/<pid>/comm` is a fallback: the kernel cuts it to 15 characters.
- wlroots gives no pid, so there only the class counts. A change of window inside gamescope is invisible.
- **A program belongs to a profile by its whole name**, ignoring case. No patterns: `steam` would match every `steam_app_*`. The same program in two profiles is a mistake.
- **Our own window keeps the profile in use**, or the profile of a game would vanish while it is changed.
- A program counts after 120 ms in front, no window at all after 400 ms (`SETTLE`, `NOBODY` in `core.rs`; guesses).
- A profile chosen by hand lasts until the program in front asks for another one.

## wlroots
A small client by hand (`wlroots.rs`), because a library would add size for one protocol. A compositor that says nothing for 2 s counts as another desktop, and is still heard later.

## X11
Any window manager with `_NET_ACTIVE_WINDOW` in `_NET_SUPPORTED` (`x11.rs`).
- **No polling:** the server tells when a property of the root window changes. Of the windows themselves we hear nothing, because titles change all the time; the exception is a window in front without a class.
- **The names are those of KWin**, so that one settings file works on both: the class, then `_KDE_NET_WM_DESKTOP_FILE`, `_GTK_APPLICATION_ID` or the `.desktop` file with that `StartupWMClass` [verified: KW x11window.cpp:414-427, 2930-2968]. The pid comes from the server: `_NET_WM_PID` is what the program says of itself, and wrong inside a container.
- **Silent inside Wayland:** the extension `XWAYLAND` gives it away, from Xwayland 23.1 on. A socket named in the environment that is not there does not count.
- By hand and not with x11rb: six requests and one event, 37 KB in place of 106.
- **When the display server that we were connected to closes the connection, the service ends** and gives the mice back (`Focus::Ended`), here and on wlroots. Sway and i3 do not end what they have started when the person logs out; the old service would know no window of the next session, and keep the new one from starting [VM]. Another window manager, or a word that we do not understand, ends nothing.
- **Known limit: two desktops of one person at once.** They share one service, which belongs to the desktop that started it last. When that one ends, so does the service, and the other desktop is without it until somebody opens the window. logind still lists the desktop that has just ended and does not say which one was ours, so asking it could keep a service that should end.
- Without permission, or with a server on another computer, this source says nothing and the rest goes on. Not built: a second screen with a root of its own.

## GNOME on Wayland
**No program outside the shell can ask which window is in front** (read in GNOME Shell and Mutter 49.0).
- `org.gnome.Shell.Introspect` has it, and answers only two portals [verified: js/misc/introspect.js]. Taking the name of one of them would be a trick, and is out of the question. `Eval` needs "unsafe mode". Mutter has no protocol that lists windows [verified: src/meson.build:1160-1200].
- An extension can, but has to name each version of GNOME, twice a year a new one. **We write none, bring none along and ask nobody to install one.** What is there is used.
- Half a way: Mutter keeps `_NET_ACTIVE_WINDOW` on its Xwayland [verified: src/x11/meta-x11-display.c:2245-2280], so games on X11 could be recognised, and the rest as "something else". Not built.

### The extension "Focused Window D-Bus"
`focused-window-dbus@flexagoon.com` from extensions.gnome.org (`gnome.rs`). While it is there and on, profiles follow the app; otherwise the window says that they cannot. Version 12 is for GNOME 49 to 51, and its download has no licence file. All of this [VM], GNOME 51.2:
- **Ask:** `Get` at `/org/gnome/shell/extensions/FocusedWindow` of `org.gnome.Shell`, interface `org.gnome.shell.extensions.FocusedWindow`. The answer is JSON with `wm_class`, `wm_class_instance`, `pid`, `id`, `title` and more, and `{}` without a window. We ask when the shell or the extension has come, and never again.
- **Be told:** the signal `FocusChanged(s)` there, with the same JSON. Also when the overview closes over a window that was opened behind it.
- **On or off:** the signal `ExtensionStateChanged(s, a{sv})` of `org.gnome.Shell.Extensions` at `/org/gnome/Shell`, with the id as its first argument, `state` (a double: 1 works, 2 does not, 7 and 8 on the way, 99 removed) and `enabled`, which is what the person wants. The service `org.gnome.Shell.Extensions` repeats it at another path.
- **While the screen is locked** GNOME switches it off: `state` 7 and 2, `enabled` still true, and nothing answers at the path. Afterwards 8 and 1. So this is no news: the profile stays, and after the lock we ask once.
- **Gap:** the signal comes when another *program* is in front, not another window of the same one: `Get` then knows more than the last signal.
- **Titles of windows are in every answer and signal.** `Front` in `gnome.rs` reads the class and the pid while the message is taken apart, and makes no copy of the rest. An answer that it does not understand is no window, without an error: `serde_json` would quote the title in it.
- On X11 it is not asked: `x11.rs` knows more there.

## A key held for the second actions
`org.freedesktop.portal.GlobalShortcuts` (`hold_key.rs`, and `keys_to_hold.rs` decides when). The desktop tells us "down" and "up" of the one key that the person has chosen, and nothing of the others. **Only tried with a made-up portal so far.** `cargo run -p ratonera-daemon --example held_key` prints what a real one tells; a person runs it. Read in: xdg-desktop-portal 1.22.2, xdg-desktop-portal-kde, KWin and kglobalacceld 6.8.4, xdg-desktop-portal-gnome 48.0 and 51.0, xdg-desktop-portal-hyprland 1.5.0, xdg-desktop-portal-wlr 0.9.0.

- **A connection to the bus of its own, and only while the profile in use has a key** and the service is not paused. Otherwise the key belongs to the other programs. All keys of all profiles are bound together, so a change of the profile asks nothing.
- **`host.portal.Registry.Register` comes first, once for each connection.** Without an app id the portal refuses, and it finds one by itself only for units named `app-*` [verified: portal, `src/global-shortcuts.c`, `src/xdp-app-info-host.c`]. It needs the installed `io.github.ratonera.desktop` and version 1.19.4.
- **The desktop asks the person once for each name of a shortcut**, and binds a known one without a word [verified for KDE and GNOME]. So the name has the key in it (`hold_F8`), and "Ask again" takes a new one (`hold_F8_1`): KDE keeps a refused one as "no key" and would never ask again. `hold-key.toml` in the state folder has a number for each key, those that were refused and those that have worked.
- **A refused key is left out of the next question**, because GNOME refuses all that is asked for together. KDE says yes when it knew one of them already, and gives the new one no key.
- **Only the answer 1 is always a no.** 2 is one if the question took longer than 300 ms: GNOME says it for a no, and the portal when its own call has failed [verified: `src/global-shortcuts.c`, `shortcuts_bound_cb`]. That is tried again, five times at most.
- **Signals count only from the unique name that has answered `CreateSession`.** A match rule does not stop a program that sends one to us alone.
- The person may choose another key in that question, or later in the settings of the desktop. The window shows the one that the desktop tells.

| | KDE | GNOME | Hyprland |
|---|---|---|---|
| One key without Ctrl or the like | Yes | F8 and the like; Home, End, Page Up and Page Down not in its settings | Yes |
| Question | A dialog | A dialog | None: the person writes a line into the configuration, for `io.github.ratonera:hold_F8`. The window says so until the key was pressed once |
| The app in front gets the key | No | No | No |
| "Up" is told | When that key goes up, whatever else is pressed. **From 6.0 to 6.8.3 when any key goes up**, so a second action that sends keys ends the hold | May get lost while Ctrl or the like is down [assumption] | Yes |
| Shift, Ctrl or Alt is down already | The key does not count, and the app gets it | The same [assumption] | The same [assumption] |
| While the screen is locked | "Up" is not told; we release everything at the lock | [assumption] the same | [assumption] the same |

- Not known: whether the dialog of KDE comes to the front, because the service has no window to name as its parent.
- **Sway, Cinnamon, MATE and Xfce have no such portal** [verified: xdg-desktop-portal-wlr, xapp]. There only a button of the mouse can be held, and the window says so.
- **X11: `XGrabKey` is not used.** While a grabbed key is down the server sends *every* key to whoever has grabbed it [verified: X11 protocol, GrabKey]. We would read what is typed, and the app would not get what the buttons send.

## Pointer speed
It belongs to the desktop. We change it only where the desktop keeps the new value itself, tells the one of now, and says when it has the old one again: the old one is noted before the change, and the note goes when it is back (`speeds_before.rs`). The note names our own values too: if the desktop has another one when it is to get the old one back, the person has chosen it since, and it stays. Each desktop has notes of its own (`SpeedKeeper`), because one person can use two.

### GNOME, Cinnamon, MATE
`desktop/speed.rs` and `gsettings.rs`, with the program `gsettings` as for touchpads.
- **One value for all mice.** The page says "Pointer speed, all mice", and "Reset this mouse" and "Reset all mice" say that it goes back for all. It stays when the mouse is unplugged, so it goes back without one too (`State::changed_speed`). A mouse with a DPI of its own does not show it: whoever changes something there means that mouse.
- Which desktop it is: `org.gnome.Shell` without Budgie, `org.Cinnamon` or `org.mate.SettingsDaemon` on the bus.
- **Asked** when the desktop comes, when somebody opens the window, and after a `Notify` of dconf about that folder.
- MATE counts from 1.0 to 10.0, and -1.0 is "as delivered", which is the middle [verified: mate-settings-daemon 1.28.0 `plugins/mouse/msd-mouse-manager.c`, `set_motion_libinput`]. For a number outside of that nothing is offered.
- Seen on all three [VM]: a change in the window and one in the settings of the desktop show on the other side, the pointer moves accordingly, a service that was killed knows the old value, and what the person had never chosen is unset again in dconf. Also without the mouse: unplugged, "Reset all mice" gives the old value back, and one that the person has set since stays. Quitting right after a reset takes 0.03 to 0.05 s and leaves no note.

### Not built
The same goes for the settings of touchpads.
- **Sway, Hyprland, i3 and other X11 without a desktop:** none of them keeps it. On Sway a reload sets every device back to its configuration file [verified: sway 1.12 `sway/input/input-manager.c`:612-622, `sway/input/libinput.c`:359], and so does a new login. We would have to set it again each time, and guess whether the person has changed the file meanwhile. Hyprland does not tell what is set for one device either [verified: Hyprland 0.57.2 `src/ipc/s1/Commands.cpp`:885-899]. A person uses the settings file there.
- **Xfce** keeps it, for each device (channel `pointers` of xfconf), but does not say what is in force [verified: xfce4-settings 4.20.1 `xfsettingsd/pointers.c`; VM: 4.20.5]:
  - What was never chosen is not in the channel. Only the X server has it, and `x11.rs` would need XInput for that.
  - Taking a value out of the channel changes nothing until the next login. To give back, the old value has to be written first and then taken out, two steps that can be interrupted.
  - What is written while the touchpad is off is kept and not in force, also after it is on again; it comes at the next login. Then the channel and the X server disagree, and nobody can say what the setting is.

How each one sets it. All [VM]: pixels for 200 slow steps of the mouse at the slowest, normal and fastest value.

| Desktop | Command | For | Pixels |
|---|---|---|---|
| GNOME | `gsettings set org.gnome.desktop.peripherals.mouse speed N` | all mice | 99, 189, 192 |
| Cinnamon | `gsettings set org.cinnamon.desktop.peripherals.mouse speed N` | all mice | 100, 173, 191 |
| MATE | `gsettings set org.mate.peripherals-mouse motion-acceleration N`: 1.0 slowest, 10.0 fastest, -1.0 as delivered | all mice | 99, 191, 193 |
| Xfce | `xfconf-query -c pointers -p /<name>/Properties/libinput_Accel_Speed -n -t double -s N`, with `_` for each space in the name | one | 100, 193, not tried |
| Sway | `swaymsg 'input "<id>" pointer_accel N'`; `swaymsg -t get_inputs` lists the ids and the values | one | 100, 184, 192 |
| Hyprland 0.57 | `hyprctl eval 'hl.device({name="<name>", sensitivity=N})'`; for all: `hl.config({input={sensitivity=N}})` | one or all | 99, 191, not tried |
| X11 without a desktop | `xinput set-prop "pointer:<name>" 'libinput Accel Speed' N` | one | 99, 189, 190 |

- N goes from -1 to 1 except on MATE. Where each device has its own, the one to set is **our virtual mouse**, because the real one is taken.
- Xfce sets it again when the virtual mouse comes back. Hyprland forgets it with `hyprctl reload`, and its older `hyprctl keyword` answers "unknown request".

## Login, lock and sleep
From logind on the system bus, read only, so it works everywhere (`session.rs`).

| Event | What happens |
|---|---|
| Locked | Everything is released; keys, macros and programs are refused. Mouse buttons and DPI work |
| Before sleep, or another person uses the computer | The mice are given back. logind waits for us (a delay inhibitor). Taking away the permission does not close files, so two services would fight |
| Afterwards | The mice are opened anew |

- The service asks for the display session of the person (`User.Display`) and not for its own: the user manager outlives a logout.
- A program of the desktop has 2 s for an answer. Without one nobody knows, which is not a no. logind and KWin are asked again after 2, 4, 8, 16 and 32 s.
- **Programs that a button opens** go through `StartTransientUnit` of systemd: a direct child would inherit `NoNewPrivileges` and die with the service.

## Tray, messages, dialogs
- **Tray** (`tray.rs`): StatusNotifierItem and `com.canonical.dbusmenu`, by hand, as a client with the same calls as the window. Category `ApplicationStatus`, because KDE orders icons by it. **It names an icon and sends no picture**, so that the panel can colour it. What cannot be used at the moment is not in the menu. The click hands over an activation token, without which Wayland does not let a window come to the front.
- **Low battery:** one notification for each mouse, and another only after it was charged. The service never starts another program over D-Bus.
- **A new DPI or profile** (`screen.rs`), only when a button of the mouse chose it: `showText` of `org.kde.osdService` on Plasma [verified: plasma-workspace shell/osd.h], elsewhere `Notify` with `replaces_id`, 1.5 s and `transient`. One value takes the place of the one before, and no button waits for it. GNOME holds notifications back while a program fills the screen [verified: js/ui/messageTray.js]; marking ours as urgent would keep it there until a click. The DPI of "Precision mode" is not shown while its button is held (`is_precise`). Known limit: of a mouse that works by itself nobody knows whether that button is held, so whatever it tells is shown.
- **swaybar shows no menu** for any icon like ours [VM]: a click opens the window, and Ctrl+Q there quits.
- **Choosing a file:** `org.freedesktop.portal.FileChooser`, asked by the window (`crates/ipc/src/file_dialog.rs`). Without a portal the path is typed. **The portal of GTK gives the same answer, 2, for Esc and for a crash** [VM], so an answer 2 counts as "Cancel" unless it comes within 500 ms or the program that shows the dialog has just left the bus.
- **"More in GNOME settings"** opens the page of the mouse. It has no address for its touchpad part: `gnome-control-center mouse touchpad` says "Invalid subpage" [VM].
