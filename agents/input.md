# Linux input and the button engine

For `crates/input` and `crates/engine`. The root documentation of both has the interfaces; this file has the rules behind them.

## The generic path
For every mouse without a protocol that we speak: read its events, hold them back (`EVIOCGRAB`), and send them on through `/dev/uinput`, changed where the person asked for it.

1. **Grab only when a button of the settings needs it.** Without one the mouse stays untouched. While a window is open its node is read without a grab.
2. Never grab while a button is down. Every event that we do not handle goes on unchanged and in the same frame, the high-resolution wheel included.
3. The left click cannot be reassigned.
4. Never grab our own virtual devices or those of another program.
5. **Never read keyboards.** The key that is held for the second actions is told by the desktop, that one and no other (`desktops.md`). Many mice, the G502 X PLUS among them, are one node that also declares keys:
   - With a device file **of ours** the node is accepted. Its keys go unchanged through the virtual keyboard, and are never stored, logged or compared with anything.
   - Without one the person is asked once. A device file of the person is no such answer. If Linux takes the node for a whole keyboard, our udev rule leaves it out, and after the yes the window shows a line that the person adds for this one model: from then on every program of theirs can read what is typed on it.
   - On the native path that node is read only while somebody needs it: without a grab to light up buttons on the drawing (mouse buttons only) or to notice that a silent mouse is used again (only that something came, not what); with one while a button scrolls with the movement. `EVIOCGKEY` tells which mouse buttons are down, and the keys in the answer are dropped.

The kernel gives the mouse back when our process is gone, whatever ended it [verified: Linux `evdev.c`, `evdev_release`], and releases the keys that we held [verified: `uinput.c`, `uinput_release`].

## The virtual devices
A mouse and a keyboard.
- **`BUS_VIRTUAL` has to stay.** libinput counts only USB and Bluetooth pointers as a mouse [verified: libinput 1.33.1 `src/evdev.c`:506-514]. With one of those, a person whose touchpad is off while a mouse is connected would have no pointer after unplugging theirs. The price: with libinput 1.31 and newer the touchpad can stay on although they asked for off, because a mouse counts only once it has sent something [verified: `src/evdev-mt-touchpad.c`:2623-2649]. `BUS` in `crates/input/src/linux.rs` has a test.
- The mouse declares both wheels and their `_HI_RES` twins only if both are sent [verified: Linux `event-codes.rst:194-216`].
- The keyboard leaves out power, sleep and SysRq. SysRq is also Print Screen (99), so a "Screenshot" action needs another way.
- To the desktop it is a new mouse, so the pointer settings of the real one are copied to it each time either appears (KDE only, `desktops.md`).

## The engine
**An action is chosen on press and kept until that same button is released.** Below, H is what is held for the second actions, a button of the mouse (`Action::GShift`) or a key of the keyboard (`hold_key`), and B another button.

| Sequence | Result |
|---|---|
| H down, B down, H up, B up | B's second action is held until B is up |
| B down, H down, B up | B's normal action, from start to end |
| Two like H, one released | still the second actions |
| B has no second action | its normal one |
| B's second action is `Default` or `Disabled` | what it does from the factory, or nothing |

**The key can get stuck, so it counts for one minute** (`HELD_AT_MOST`) after the last sign of it: the desktop has told it down, or a button did a second action. The release may get lost, and nobody can ask for it. Whoever plays with it is never cut off, and a stuck one ends after a minute without use. No timer: it is looked at when a button goes down. A tap of the key, lock, sleep, pause and unplugging the mouse end it at once.

**Ctrl, Shift, Alt and Meta cannot be that key.** They would mix with what the buttons send: Shift with "Copy" is Ctrl+Shift+C. Keys for typing would be missing in every program. The twenty that are left are `HOLD_KEYS` in `crates/model/src/hold_key.rs`.

**Outputs are counted:** two buttons with Ctrl give one down and one up.

**A change of the profile does not cut what is held.** Pressing a reassigned click on another window focuses it, which changes the profile; releasing at once would break every click and drag. New presses use the new profile. Macros that repeat stop, so that auto-fire never reaches another window; one that plays once finishes, or one with Alt+Tab would cancel itself. The same when the settings change, except when only the lights are others.

**Everything is released** when the mouse goes away, the session is not ours, before sleep, and when the screen is locked. While it is locked keys, macros and programs are refused: keys would type into the password field.

**DPI** follows from the state and not from a list of commands: the value of "Precision mode" while its button is held, else the active step. One writer sends the latest value, so a fast press can never end on the wrong one. Up and down stop at the ends, "Next DPI" wraps. A mouse without DPI settings of ours keeps its own steps, which are read before taking it over: a DPI button that does nothing is a defect. The number of steps, 5, is our own limit.

**Each profile keeps its last step**, for each model of mouse, also one that has the mouse's own steps. It outlasts another profile, sleep, a new connection and a restart.
- **It is no setting**, so it is not in `settings.toml`: Ctrl+Z, `ratonera save` and the revision know nothing of it. It is in `dpi-steps.toml` in the state folder, each with the step that the settings had in use at that time.
- **The later choice counts.** Settings with another step in use, or without this one, end it. So does a click on the step of the settings, in the profile in use only. A preview ends nothing. While the mouse works by itself, as during a pause, a press of its DPI button is a choice too.
- **"Precision mode" is never remembered.** Its button is also left out during a pause, where the mouse says only which step it is on: a jump over other steps to the slow one is no choice, and whoever goes there and straight back has the step from before (`own_steps.rs`).
- **Two mice of one model share the file**, as they share the settings. Each keeps its own step while it is there, and at the next start the last press in each profile wins for both.
- **It is written when the mouse goes away, the screen is locked, the computer sleeps or the service ends**, and otherwise with the first thing that wakes the service 10 seconds after a press, only if it is different. No timer does it, so what a power cut can take is the last press. A damaged file is ignored.

**The button for the next profile** has nothing to do while there is only one: no other profile and no other DPI. As long as the mouse is not ours it does something else: `logitech.md`.

**Wheel tilt:** the mouse gives down and up, so we repeat: after 300 ms, then every 60 ms [assumption: T5].

## Macros
| Mode | Behaviour |
|---|---|
| Once | plays to the end; pressing again meanwhile is ignored |
| While held | repeats; on release stops at the next step and releases its keys |
| Toggle | repeats until the next press, lock, change of profile, or "Stop all macros" |
| Repeat, 1 to 1000 times | goes on also when the button is released; the same things end it sooner |

At most 500 steps and one minute for each round. Each step has an absolute deadline from the start of the round, so delays do not drift; after waking late the steps keep order and gaps and are never fired in a burst. At least 4 ms between events and 10 ms for a round, the values of g502-hub [verified: its `macroplayer.py:24-25`]; whether games see every press is T11.

**Codes are key positions** (evdev), so the layout of the desktop decides the letter, as for a real keyboard. Typing text is not offered, because it depends on the layout.

**Games:** one button to one key is the low-risk use. Valve may remove players for automating several actions with one input [verified: "Side-stepping Skill", 19 Aug 2024], and the page "Macros" always says that some online games punish macros. The name of the virtual device is visible, and we do not hide it.

## Drag to scroll
`Action::MoveToScroll`: held and moved, the mouse scrolls in both directions and the pointer stands still. Pressed and let go without moving, it is the normal click. The engine says with `holds_movement` that it wants the movement; whoever feeds it holds it, on both paths. That one value is all there is to follow.
- **A mouse must never be left without movement.** The feeder lets go by itself on every way out: button up, mouse away, pause, service stopped or killed. Tests prove each.
- On the native path holding the movement means grabbing the input node, which has the left click too. Everything but the movement is passed on at once.
- **Any click ends it**, because the release of the button may get lost on the way. If the movement cannot be held, the button is only its click.
- If a button that was passed on is still down at the end, the grab stays until its release has gone through too.
- It counts as moved after 10 counts, from 1000 DPI on after a hundredth of an inch; 40 counts are one step of the wheel (`STILL`, `PER_COUNT`; guesses).
- Known limit: if the mouse cannot be heard while it is held, the pointer stands still for about two seconds.
