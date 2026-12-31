# The window

For `crates/ui`. `src/view/` decides everything and knows no toolkit; `ui/*.slint` is what it looks like. Pictures of every page: `testing.md`.

## One click solves the problem
1. **Problem first.** The layout follows what a person wants to do.
2. **Fix it, don't explain it.** Every fault has a button that repairs it. A command to copy is only for when the button has failed.
3. **Common things in sight, the rest one level down.** The DPI is always in sight.
4. **Offer the likely answer.** Ready-made choices come before an empty field.
5. **Nothing to be afraid of.** Changes apply at once and are seen where they were made. No Save button. Only what one click in the same place cannot bring back asks once, in that place, with the name of the thing on its button and "Cancel" beside it. What reaches further than the page says so there too ("Reset Factorio for all mice"; "In all profiles" above "Reset G502 X PLUS"): removing a profile or a macro, resetting a profile, a mouse, all of them or a touchpad, removing the layout of a mouse, loading a file with settings. No dialogs. Ctrl+Z takes back every change of a setting.
6. **No manual.** If a control needs a paragraph, change the control.

Most clicks, counted from the window as it opens, on the first mouse. The tests in `crates/ui/tests/it/` count them: most in `window.rs`, profiles in `frame.rs`, touchpads in `touchpad.rs`.

| Task | Clicks |
|---|---|
| See battery, DPI and whether the mouse is connected | 0 |
| Change the DPI; repair a problem that was found | 1 |
| Give a button a likely action; reset a button | 2 |
| Give the game that was just played its own profile | 3 |
| Switch to another profile | 2 |
| Make the wheel scroll like on Windows | 2 |
| Turn the lights off | 2 |
| Mac-style touchpad | 2 |
| Stop the service, or start it again | 2 |
| Open the page Profiles | 1, or 2 with several of them |
| There: add an app to a profile, remove a profile, which asks once | 2 |
| There: remove an app, change the name | 1 |
| Reset a mouse, which asks once | 2 |
| Record a macro on a button | 3 |
| Save all settings to a file, or load them | 2, or 3, and those in the window of the desktop |
| Give a mouse that nobody knows its names and places | 2, and one press for each button |

## Look
A calm, rounded app like the others on the computer. Colours, sizes and corners are in `ui/theme.slint`; the test `contrast` checks every pair of text and ground.
- **The mouse hole**, an arch with a flat floor, is the shape of Ratonera ("ratonera" is Spanish for mouse hole). Three things have it: the sign, the tile with the letter of a profile, and the place where the mouse stands. The sign, a white mouse with a cable on its way in, is `packaging/icons/io.github.ratonera.svg`: the window, its icon and `docs/images/social.png` draw that file, and nothing draws it again by hand.
- **Each colour has one job.** The column at the side is a green surface. Strong green means on, or chosen. Cheese yellow means only "you changed this", always with bold letters, so never by colour alone.
- What belongs together lies on one card. No card for a single thing, no small headings in capitals, no explanation below each title, no glow, no gradient.
- An important number is large, plain text without a box; a click types another one.
- **What can be clicked has words in full colour** (`Theme.ink`), a quiet button too. Dim words are only to read.
- What lies over the page (`Floating`: the profile menu, the sidebar in a small window) has an edge in `Theme.line`, because in the light it has the colour of the cards. The message and the tooltip are dark on light and need none.
- A long name ends in "..." and shows itself whole under the pointer.
- Hover is a calm change of the surface. An outline is only the keyboard focus. What cannot be changed has neither, and its tooltip says why.
- Icons are ours, drawn as lines, each with a tooltip and a name for screen readers.
- **Nothing moves by itself**, not even the lights on the drawing.
- Opens at 1080 x 620, at least 880 x 460, because Full HD at 150 % is only 720 high. In a narrow window the sidebar is folded; nothing is cut.
- Noto Sans is inside the program, cut down to European languages (`assets/fonts/smaller.sh`), so that pictures show what people get.

## Arrangement
**One frame for every page** (`ui/window.slint`, sizes in `ui/theme.slint`), which the tests in `crates/ui/tests/it/frame.rs` guard on every page and in four sizes:
- The content is at most 960 wide, in the middle of what the sidebar leaves. Title and line below it at the left, the parts or the one main button at the right, always at the same height. A panel opens at the right, inside the same width, and the rest goes to the middle of what is left.
- A page without a drawing is `Cards`: as wide as the frame, a little above the middle, and it scrolls when it is higher. A page with nothing on it yet is `Blank`. A new page is one of the two and sets no margins of its own.
- **A new page** is a case of `Middle` in `ui/page.slint`, a file in `ui/`, a line in `window.slint`, and its case in `src/app.rs`, chosen in `src/view/`. **A new page or state needs a scene** in `tests/it/scenes.rs`: the tests and the pictures see only those.
- **One place for messages**, over the title, where nothing can be clicked: `Toast`. Nothing else on the page speaks there or anywhere else.
- **No menu and no panel for one action.** It stands on the page, quiet if few people look for it.

**The sidebar, always:** the devices with picture, name and a small battery with its number; "Refresh"; one button "Profile" with the name of the active one; "Settings". One click changes the device from anywhere and two the profile, so there is no first page and no way back.
- It folds with the button on top, in one line with the sign and the name, or Ctrl+B. Folded it has the same things in the same places, only without the sign and the words: these come as tooltips, and the battery is a small bar. The choice lasts (`src/sidebar.rs`) and is no setting. A small window folds it without touching the choice; opened there it lies over the page, until a choice, a click beside it or Esc.
- "Refresh" turns until the service has looked (`State::is_looking`), and connects the mouse on the page again, except while that one is needed: for "Set up buttons", a recording, or the choice of what to hold. It speaks only when something is new or gone, and a mouse that has not said yet what it can do is new too.

**A mouse:** the parts "Buttons", "Lighting" and "Macros" on top, the drawing with a label for each button, the DPI at the bottom. Below the drawing "Reset this mouse", once something was changed, and "Set up buttons" or "Edit buttons", where "Share this mouse" and "Remove layout" are too.

**Profiles:** with two or more, the button at the side opens the menu "Switch profile"; a click switches and closes it, and "Manage profiles..." leads to the page. With only one it opens the page at once. There each profile has a card with everything about it: its name, changed by a click on it; its apps, each with an x; "Add another app"; "Activate" or "Active"; "Remove"; and "Reset to Desktop" when it has something of its own, for all mice. A new one comes into sight with the keyboard on "Add another app". "Desktop" is for all other apps, so it has no apps and no "Remove". An app without a known name is shown readable, never as `org.kde.kate`.

**Macros:** the list, and beside it one macro in the order in which people ask: its name, the keys it presses, how it plays, which button plays it. Between two keys stands the wait. "Wait", "Hold" and "Remove key" are there only for the key that is chosen, and the speed of all of it is in the panel "Timing".
- The macros are the same for all profiles, but a button belongs to one. So the button shown is that of the active profile, and "None here. In Factorio: Back" says when only another one plays it. Deleting such a macro says who else uses it.
- While a new one is recorded, the page beside the panel shows no other one.
- "Some online games punish the use of macros, even with a ban. Use them at your own risk." is always at the same place below, without a game or a company by name.

**Settings:** the card "Ratonera service", "Start when the computer turns on", "Show DPI on screen", all settings in one file, "Reset all mice", and the version.
- The card has one state and one button: Running and "Stop", Stopped and "Start", Paused and "Resume", Not working with its reason and "Restart". "Stop" saves what was just changed, gives the mice back and leaves the window open; nothing starts the service again by itself. A pause can only be made in the terminal: beside "Stop" and "Quit" nobody knew which one to take.
- "View logs" reads the newest 200 lines of the journal, on a thread of its own and for five seconds at most (`src/logs.rs`). The home folder is written as `~`, because people paste them into issues.

**Second actions** (`g_shift` and `shift_buttons` in the settings file, G-Shift in other programs): the same drawing, chosen with "Default | Second actions". The first click asks for what to hold, and the next press counts: a key, a button of the mouse, or a click on the drawing. Then the field "Hold to use second actions" shows the key, the button or both, each with an x, and "Change". The button reads "Hold" on the drawing. The word Shift is nowhere: people took it for the key of the keyboard.
- Nothing is suggested. Ctrl, Shift and keys for typing are refused in one short line that names F8.
- The name of the key is the one that the desktop tells. If it does not give us the key, two or three words say so, with "Ask again" where that helps. Without the portal the field asks only for a button.
- Known limit: a key that is in use for another mouse or profile may not arrive in the window, because the desktop keeps it for us. So those can be clicked, six at most.

- **The window shows and changes the active profile.** Choosing another one activates it. That is no change of the settings, so Ctrl+Z has nothing to do with it.
- **The panel of a button** has what it does now first, then about eight likely actions for that button, then all others in groups. Search, "Assign key" and "Record macro" are always in sight.
- **A button of the mouse always does its work, here too.** It lights up on the drawing. Only a recording and the choice of what to hold take the buttons, and never the left one.
- **Dragging the DPI** shows the value and applies it when the hand lets go: changing it under the hand that drags makes the handle run away. Hand and keys find round values; every one that the mouse has can be typed. The hand keeps the step that it took; if that, the profile or the page is gone at the end, nothing changes and the window says so.
- **No slider moves away from the hand**, whatever the service says meanwhile.
- **A second click within 0.4 s counts only if the first one moved nothing**, because many people click twice on everything. **A click counts for what was there at the press.**
- **A profile chosen by hand lasts until an app with another profile comes to the front.** The switch for automatic switching stays as the person set it.
- A panel that closes without the person (mouse unplugged, service gone) comes back with what was typed.
- **"Set up buttons"** asks for the left button first, because it is the way out. "Done" works at any time, and every other way out leaves everything as it was. A button that sends a key arrives as if somebody typed, so the keyboard is in no field during the search.
- **Loading settings** shows what is in the file and what it can start, with the keyboard on "Cancel".
- One window: a second start gives the first one its token and ends. Closing it ends only the window. "Quit Ratonera", in the menu of the tray icon or with Ctrl+Q, ends the service too.
- What is typed belongs to one thing. If that goes away meanwhile, the text is dropped with a message, and the field that takes its place shows its own name and has no keyboard.
- Everything can be done without a pointer: Ctrl+1 to Ctrl+3, Ctrl+P, Ctrl+B, Ctrl+Z, Ctrl+Shift+Z, Ctrl+Q, Tab, Enter, Esc.
- **A change says nothing**, because it is seen where it was made; a screen reader hears it. A short message, without a button, is only for what nobody sees and somebody has to know: something failed, a change of the person was lost, or "Refresh" found something.
- **Ctrl+Z and Ctrl+Shift+Z work without a sign on the screen**, 100 steps for as long as the window is open. They do nothing while "Set up buttons" is open or the service does not answer.
- The first opening ever turns on "Start when the computer turns on" and says so for a moment. Values come from the mouse; Ratonera never starts from values of its own.

## Words
**The words of the apps that everybody knows**, as few as possible, in the window, the icon, the notifications, the terminal and the documents.

| We say | Not |
|---|---|
| DPI, DPI up, DPI down, Next DPI | Speed. "Pointer speed" is only that of the desktop, in place of a DPI that cannot be changed; "Pointer speed, all mice" where the desktop has only one |
| Polling rate | Reports per second |
| Precision mode | Slow pointer, sniper |
| Drag to scroll | Hold and move to scroll |
| Second actions, Default, Hold | Shift layer, G-Shift, second set, normal |
| Reset to default, Device default | Back to normal, the mouse's own |
| Reset this mouse, Reset all mice | Put back |
| Switch automatically when I open an app, Automatic | Auto-switch, change by itself |
| Switch profile, Manage profiles...; Active, Activate | In use |
| Ratonera service: Running, Stopped, Paused, Not working; Stop, Start, Resume, Restart | Daemon |
| View logs | Journal |
| Assign key, Record macro, Open app... | Press a key, open a program |
| Disabled | Nothing |
| Once, While held, Toggle, Repeat (how a macro plays) | Until pressed again, a number of times |
| Lighting, Turn off when idle | Lights |
| Natural scrolling, Tap to click, Two-finger right click, Disable while typing, Mac-style touchpad | |
| Start when the computer turns on | Start at login, start with the system |
| Edit buttons, Remove layout | Names and places |
| Hide sidebar, Show sidebar | Collapse |
| Add another app, Remove | Edit, Delete profile |
| Next stored profile (the mouse goes through its own) | Next profile, while it is not ours |
| Refresh; Devices; New profile | Look again; Your devices; Add a game |
| X set to Y | X is now Y |
| Connected, Disconnected, Connecting... | Asleep, switched off, does not answer |

- A text stays on the page only if somebody would do the wrong thing without it. The rest is a tooltip, which also comes with the keyboard focus and is given to screen readers. No tooltip repeats its label.
- **A state is one plain word**, without its cause. Only one that a click solves gets a short line and its button. The cause is in `ratonera status` and the log.
- The words for what is wrong are in `src/view/trouble.rs`, `src/view/touchpad.rs` and `crates/daemon/src/core/shown.rs`, those about the settings file in `crates/daemon/src/store/settings_file.rs`.
- What the window tries by itself fails without a word, but never as if it had worked. A simulated mouse always says so.

## The drawing of a mouse
`devices/<id>.svg`, optional; `docs/adding-a-mouse.md` says how to make one.
- Only shape matters: colours in the file are ignored, so every mouse matches in both themes. Pictures and text are refused.
- Labels are placed automatically. `at` in the TOML is where the line of one begins. Where shapes overlap the smaller one gets the click.
- Without one: one of three plain mice (`assets/generic*.svg`), by the buttons that Linux tells. Many mice claim up to five more than they have, so "many" begins at six. It must look finished, not broken.

## Slint, drawn by the CPU
Chosen over Qt and GTK because the window is mostly one drawing, and one language with one build tool is easier for contributors. The software renderer needs no GPU driver, is smaller, and draws the pictures of the tests too. A whole frame takes 33 ms at 1920 x 1200.
- `slint` and `i-slint-backend-testing` are pinned to one exact version: the second is internal to Slint.
- **Licence:** the royalty-free one, which asks for its badge in `README.md` (`CREDITS.md`). It has to stay there, with its link; `packaging/check-release.sh` looks for it. In the window only a line in Settings names Slint.
- Slint's key events carry text and not physical keys [verified: `i-slint-common/builtin_structs.rs:104-112`], so recording looks at the events of winit, whose `to_scancode` gives evdev codes.
- A window that is open already cannot be raised with a token (winit 0.30), so it hides and shows itself again.
- **On X11 the window brings its own icon** (`icon` in `window.slint`); on Wayland the desktop finds it through the `.desktop` file. The first of the two names in `WM_CLASS` stays empty: Slint 1.19.1 passes an empty one to winit. The second is right, and is the one that desktops compare.
- The tray is in the service: Slint's sends a picture and no name of an icon, and would keep the window in memory.
- Shortcuts that the desktop keeps for itself, such as Meta, may not reach the window [assumption]; "Add key" covers them.
- Keys are named as on a US keyboard.
