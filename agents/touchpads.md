# Touchpads

For `crates/daemon/src/touchpads.rs` (decides), `orders/touchpad.rs` (what both sides call things), `desktop/touchpad.rs`, `desktop/kwin.rs`, `desktop/gsettings.rs` (read and write), and `crates/ui/src/view/touchpad.rs`. The calls are in the root documentation of `crates/ipc`, "Touchpads". What to try on a real one: `real-devices.md`.

`KW` = KWin 6.8.4 `src/backends/libinput/`; `LI` = libinput 1.33.1 `src/evdev-mt-touchpad.c`.

## Rules
1. **Nothing that Ratonera writes can switch a touchpad off, on any desktop.** It writes six settings and "on". "Off" is not in the code, and a field such as `"enabled": false` is refused. The made-up desktops of the tests look at every write.
2. **The settings belong to the desktop.** They count for every program and stay when Ratonera ends. No profile has them, and nothing is stored as ours except what was before.
3. No touchpad is ever opened, read or grabbed. No gestures of our own.
4. Without a touchpad nothing of this runs, and no desktop is asked.

**Not built, on purpose:** "off during a game" and "off while a mouse is connected" as switches of ours. Nobody can promise a pointer with them: a receiver counts as a mouse even when its mouse is empty, and a service that hangs would leave none. libinput already ignores the touchpad while a letter is held on the laptop's keyboard. Neither are drag lock, taps with three fingers, edge scrolling and acceleration: the button "More in KDE settings" opens the page that has them.

## The settings
| Setting | KDE: property, offered only if | GNOME and Cinnamon | MATE |
|---|---|---|---|
| `speed` | `pointerAcceleration`, steps of 0.1; `supportsPointerAcceleration` | `speed` | `motion-acceleration`, 1.0 to 10.0 |
| `natural_scroll` | `naturalScroll`; `supportsNaturalScroll` | `natural-scroll` | the same |
| `scroll_speed` | `scrollFactor`, along `SCROLL_SPEEDS` (the steps of KDE's page). KWin has no limits of its own | Not offered: Mutter 51.2 does not read the key | Not offered: there is none |
| `tap_to_click` | `tapToClick`; `tapFingerCount > 0` | `tap-to-click` | the same |
| `ignore_while_typing` | `disableWhileTyping`; `supportsDisableWhileTyping` | `disable-while-typing` | the same |
| `two_finger_right_click` | `clickMethodClickfinger`; both click methods supported, or it could not be switched off | `click-method`: `'fingers'` or `'areas'` | `two-finger-click`: 3 or 0, only if `three-finger-click` is 0 |
| on | `enabled = true` | `send-events 'enabled'`, only if it is `'disabled'` | `touchpad-enabled true`, only if it is `false` |
| Which touchpad | Each one: built in if `supportsDisableEventsOnExternalMouse` | One entry for all | One entry for all |

"Mac-style touchpad" is a switch over natural scrolling, tap to click, two-finger right click and disable while typing.

## KDE
- Every accepted write goes into `kcminputrc` at once; there is no temporary way [verified: KW device.cpp:477-489]. If that file cannot be written nobody is told.
- An unsupported value is refused in silence, and a change is never told by a signal (`desktops.md`). So everything is read back, and we look again after a change of the file, when a page opens, and around each write. No timer.
- KWin keeps three decimals, so speeds are compared with a tolerance of 0.001 and never with `==`. A scroll speed that is not in the list is shown as the nearest one and left alone until somebody clicks.
- KDE never says whether the touchpad is off because of a mouse at this moment [verified: KW device.cpp:763-794]. `off_with_mouse` is only the setting, and we do not change it.
- The touchpad keys change `enabled`, lastingly, for all touchpads [verified: KWin `src/plugins/touchpadshortcuts/touchpadshortcuts.cpp`:24-74].
- "Disable while typing" listens only to the keyboard that is built together with the touchpad [verified: LI:2374-2392].
- Two equal touchpads are one for us, because KWin has one entry for both. The second follows the first.

## GNOME, Cinnamon, MATE
One code, and a table of names for each (`gsettings.rs`): `org.gnome.desktop.peripherals.touchpad`, `org.cinnamon.desktop.peripherals.touchpad` and `org.mate.peripherals-touchpad`.
- **Which one it is:** whoever owns `org.gnome.Shell`, `org.Cinnamon` or `org.mate.SettingsDaemon` on the bus. The schema alone says nothing. **Budgie takes `org.gnome.Shell` too** [verified: budgie-desktop 10.9.2 `src/wm/shim.vala`:237]; with `org.budgie_desktop.BudgieWM` on the bus it is not GNOME.
- **Through the program `gsettings`**, which knows defaults and locks. A library would be C and `unsafe`; dconf alone can only be written over D-Bus. It is the only program that the service starts for itself.
- **Read back after every write:** without dconf, `set` says that all went well [assumption].
- **Putting back is one write:** `reset` if the old value is the default, otherwise `set`. The default is asked first with `GSETTINGS_BACKEND=memory`, which knows only the schema [verified: glib 2.90.3 `gio/gsettingsbackend.c`:977-1028]. Beginning with `reset` to find out would lose the old value if the service ended right then. `send-events` is never reset.
- **Changes elsewhere:** the signal `Notify` of dconf. It comes for every setting of every program, so each costs a wake-up; zbus cannot filter by that path.
- **MATE:** every key acts at once on all touchpads, and so does its `reset` [verified: mate-settings-daemon 1.28.0 `plugins/mouse/msd-mouse-manager.c`; VM]. The numbers of the speed are those of its mice (`desktops.md`). As delivered, tap to click and disable while typing are off.
- **The right click on MATE:** the keys are numbers of buttons, made for an older driver. With libinput, any number but 0 in `two-finger-click` or in `three-finger-click` turns on the same thing, the right click with two fingers. So with something in the second, or 1 or 2 in the first, our switch would lie, and it is not offered. That can change while the page is open; what was there before is not forgotten.
- **"More in MATE settings"** opens the page for mice; the one for touchpads is one click further. The program has an option for the page, but it knows only names that end in `_vbox`, and that page has another [verified: mate-control-center 1.28.2 `capplets/mouse/mate-mouse-properties.c`:443-457 and `.ui`; VM].
- One process to read, four for a change, five or six to put back; two seconds for each.

## Elsewhere
`no_touchpads` says that it is not possible yet. A desktop is one more `Keeper` in `orders/touchpad.rs`, and has its name on the bus in `desktop/touchpad.rs`. Why not Xfce, Sway, Hyprland and i3: "Not built" in `desktops.md`.

## How a change is made
**One operation: `swap(touchpad, setting, from, to)`.** It reads, checks vendor, product and name, writes only if the value is still `from`, and reads back: `Done`, `Was(value)`, `NotTaken` or `Unknown`. The desktop has one change of a setting at a time; what is clicked meanwhile goes together into the next one. The window shows a wanted value at once.

`~/.local/state/ratonera/touchpads.toml` has, for each changed setting, `before` and `ours`, a list of every value of ours that the desktop may have at this moment. With one value, a kill between note and write would make our own older value look like the person's.

| Moment | What happens |
|---|---|
| The person changes something here | Note on disk first; if that fails nothing is changed. Then `swap`. `NotTaken`: the note goes, and `not_taken` is set |
| It was changed elsewhere meanwhile (`Was`) | That is the person's own: it becomes the new `before`, and our change is tried once more. A second time the other one wins |
| A read shows a value that is not `ours` | Changed elsewhere: keep it, forget the note |
| The value is `before` again | The note goes |
| "Restore original settings", on the page of the touchpad | `swap(ours, before)` for each. What was changed elsewhere stays |
| `Unknown` | The old value is shown. Until a later change is answered the note stays, and a value from `ours` counts as ours |
| "Turn on" | The desktop is asked, whatever we believe. Ctrl+Z does not take it back: the opposite would switch a touchpad off |
| The service ends or crashes | Nothing |

All or nothing: if one of the wanted values is not offered, nothing is changed (`TouchpadState::check`). After uninstalling nobody knows the old values, so "Uninstall" in `docs/terminal.md` says to restore them first.
