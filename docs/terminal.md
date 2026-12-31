# In the terminal

For scripts, for a computer without a pointer, and for finding out what is wrong. The window does the rest.

## Commands

```sh
ratonera                       # open the window
ratonera status                # your devices, their state, and what is wrong with them
ratonera list                  # the mice that are connected, and what is missing to use them; opens none
ratonera profile               # the profiles
ratonera profile game          # activate this one, until an app with a profile of its own is in front
ratonera profile --auto        # switch automatically again
ratonera pause                 # every mouse uses its own settings, until the next login or:
ratonera resume
ratonera restore               # reset every mouse that Ratonera has changed, when the service is gone
ratonera touchpad on           # turn the touchpad on with only a keyboard
ratonera touchpad restore      # its settings as they were before Ratonera
ratonera save my-mice.toml     # all settings in one file, without serial numbers
ratonera load my-mice.toml     # what is in such a file; with --yes it replaces your settings
ratonera check                 # what is wrong with a device file of your own
ratonera share                 # the device file of a mouse that you have added
```

If the mouse ever does not work as always: `ratonera restore`, or switch it off, wait 5 seconds and switch it on.

`ratonera --help` has all of them. Look twice at a settings file from somebody else: its buttons can start programs.

## The service

`ratonerad` runs in the background and holds your mice. Opening the window starts it, and the first time also turns on "Start when the computer turns on". By hand:

```sh
systemctl --user enable --now ratonerad     # start now and at each login
systemctl --user disable --now ratonerad    # stop, and no longer
journalctl --user -u ratonerad              # its log
```

When it stops, it gives every mouse back.

**Sway, i3 and Hyprland with `hyprland.conf`** need one line in their settings file, or it does not start with the computer:

| Desktop | Line |
|---|---|
| Sway | `exec ratonerad` |
| i3 | `exec --no-startup-id ratonerad` |
| Hyprland | `exec-once = ratonerad` |

`ratonerad --sim` runs it with two simulated mice and touches neither yours nor your desktop.

## Files

| Where | What |
|---|---|
| `~/.config/ratonera/settings.toml` | All settings. You can edit it: `ratonera status` explains a mistake, and the last good settings stay in use |
| `~/.config/ratonera/devices/` | Mice that you have [added](adding-a-mouse.md) |
| `~/.local/state/ratonera/backups/` | Older settings |
| `~/.local/state/ratonera/dpi-steps.toml` | The DPI that you chose last with a button, in each profile |

Two mice of the same model share their settings.

## The key for second actions

In the settings file it is `hold_key`, in each profile of a mouse, as a Linux key code: `hold_key = 66` is F8. Possible are F1 to F12, Insert, Home, End, Page Up, Page Down, Pause, Scroll Lock and Menu. Your desktop may ask you to confirm it, and `ratonera status` says if it does not give Ratonera the key.

- **Press it before Shift, Ctrl or Alt.** After them it does not count and goes to the game.
- **Plasma 6.0 to 6.8.3:** the first second action that types a key ends the hold. Press the key again, or hold a button of the mouse instead.

## A mouse that is also a keyboard

A few mice tell Linux that they are whole keyboards. Ratonera leaves them alone until you choose "Enable" in the window. If that is not enough, `ratonera status` shows the lines to run, once, for this model.

**From then on every program of yours can read what is typed on it.** Do this only if it really is a mouse.

## Uninstall

1. Changed a touchpad? Run `ratonera touchpad restore`.
2. In Settings press "Reset all mice" and turn off "Start when the computer turns on". Then press Ctrl+Q.
3. Remove the package:

| System | Command |
|---|---|
| Arch, Manjaro, EndeavourOS | `sudo pacman -R ratonera` |
| Debian, Ubuntu, Mint, Pop!_OS | `sudo apt remove ratonera` |
| Fedora | `sudo dnf remove ratonera` |
| openSUSE | `sudo zypper remove ratonera` |
| Any other | `sudo ./install.sh --uninstall`, in the folder that you installed from |

Your settings stay in `~/.config/ratonera` and `~/.local/state/ratonera`. Delete both folders if you do not want them.
