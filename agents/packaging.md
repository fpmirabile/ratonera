# Packages, permission and the service

## Release
1. Merge changes into `main`. release-please keeps a pull request open with the next version and its changelog.
2. Merge that pull request. It makes the tag, builds and tests the packages, and leaves a draft release.
3. Try the draft with a real mouse, look that "Packages and dependencies" is green for that commit, then publish it soon: the README already names the new version.
4. For the AUR: run `updpkgsums` in `packaging/arch/`, then copy `PKGBUILD` and `ratonera.install` there, with `makepkg --printsrcinfo > .SRCINFO`.

Pull requests are squashed, and their titles give the version, by [Semantic Versioning](https://semver.org/):

| Title | 0.x today | From 1.0 on |
|---|---|---|
| `fix:` `perf:` | 0.6.0 to 0.6.1 | 1.2.3 to 1.2.4 |
| `feat:` | 0.6.0 to 0.7.0 | 1.2.3 to 1.3.0 |
| `feat!:` `fix!:` | 0.6.0 to 0.7.0 | 1.2.3 to 2.0.0 |
| `docs:` `test:` `refactor:` `ci:` `chore:` | none | none |

`!` means that somebody has to do something after updating: settings that are no longer read, a command that is gone. Everything before 1.0 is a preview.

**The titles count only with a setting of the repository on GitHub:** "Default commit message" for squash merging has to be "Pull request title". Without it a pull request with a single commit gets the message of that commit, and may be missing from the version and the changelog. Two more have to be on: "Allow GitHub Actions to create and approve pull requests", or release-please cannot open its own, and "Private vulnerability reporting", where `SECURITY.md` sends people.

## Files
`packaging/install.sh` is the only list of installed files; every package is made from what it installs. A new program or file goes in there and nowhere else. The workflow `packages.yml` builds the packages and installs them on clean systems when something in `packaging/`, the README or the dependencies change; `packaging/build.sh` and then `packaging/test.sh` do the same by hand, with `cargo`, `jq`, [nfpm](https://nfpm.goreleaser.com/) and podman or docker. The installed size has a limit of 30 MB (`architecture.md`).

**A copy installed by hand and a package can be there at the same time**, so they share no file: what has to be in `/etc` belongs to the copy, and its file in `autostart` has the name `io.github.ratonera.local.desktop`. That one does nothing while the package's file is there, so only one of them starts the service. `test.sh both` tries it.

The window loads some libraries only when it opens, so no tool finds them in the program: they are listed by hand in `nfpm.yaml` and `PKGBUILD`, and `test.sh` opens the window on a made-up X11 screen after installing each package.

**The names of the released files have no version**, because `README.md` names them and release-please changes only the first version of a line; it would also take `-1.x86_64` for a part of it. The address and the inside of each package have the version. `test.sh` types the commands that it finds in `README.md` by the name of the file or the program in them, and `check-release.sh` stops a release if the README has another version or names a file that is not there. The badge of Slint in the README is a condition of its licence, so that is checked too.

A release has a package for pacman made by nfpm, which carries `reload-rules.sh` inside. `packaging/arch/` is for the AUR: there the script has to be saved before it is removed.

## Permission
`packaging/udev/70-ratonera.rules` gives the person at the computer access to `/dev/uinput`, the event nodes of mice, and `hidraw` of the Logitech mice that we know. `SECURITY.md` says openly what that allows.
- It must sort before `73-seat-late.rules`, which applies the tag `uaccess`. So access follows the person, with no group and no root.
- The rules of systemd and Solaar do not open the event nodes of mice [verified: `70-uaccess.rules`, `42-logitech-unify-permissions.rules`]. Where Solaar or Steam is installed theirs give access to the rest, so a mistake in ours is not noticed there: try it without them.
- **Logitech `hidraw` only for the mice in `devices/` with `family = "hidpp"` and those in `DESCRIBE_THEMSELVES`, never for all of the maker:** whoever may read a node of a keyboard, or of the receiver that it uses, reads what is typed. Of a receiver only the interface that speaks HID++ (`bInterfaceProtocol` 00). On `046d:c547` its descriptor has the reports `10` and `11` and nothing else; the keyboard is another interface (01), and also in the nodes of the devices below it [real]. A Unifying receiver may carry keys on the same one [assumption], so look at the descriptor first. A test of `ratonera-model` has the exact lines.
- To see what a changed rule opens, without installing it: `udevadm test -a add -v -D <folder with the rule> /sys/class/hidraw/hidraw2`. Look for `Added tag "uaccess"` behind the name of our file, because Solaar adds its own.
- Whatever is a whole keyboard to Linux is left out, except for the ids in `devices/`: one line for each, which a test of `ratonera-model` checks. For another one the person adds a line to `/etc/udev/rules.d/71-ratonera-own.rules`; the window and `ratonera status` show it.
- **Removing the rule takes nothing back by itself.** systemd's builtin `uaccess` sets and clears access only while a rule tags the device [verified: `73-seat-late.rules`], so without ours nobody clears it until the next start. `reload-rules.sh` therefore puts the untagged devices on a seat where nobody sits, for a moment, and the same builtin clears them. A device that another rule tags is left alone. The event is `online` and not `change`, which Xorg takes for a mouse that was plugged in anew.
- **udev remembers each tag that a device ever had** (`TAGS`, beside `CURRENT_TAGS`), and its log shows `TAG==` in a rule sometimes matching a remembered one. On systemd 252 the access came back in 17 of 60 tries, until a first rules file cleared the tags. Whoever changes the script: try it in a loop, once is not enough.
- **Its rules for that moment must not stay**, or no mouse would have a seat. After INT, TERM or HUP it still removes them and puts the devices back; dash runs `trap ... EXIT` only if the signal has a trap of its own. After a `kill -9` the next run removes them, and `/run` is empty after a start.
- "Allow" in the window runs `give-permission.sh` through `pkexec`. The window does it and not the service, which has `NoNewPrivileges`. The script takes nothing from whoever calls it, so it cannot add that line.

## The service
`packaging/systemd/ratonerad.service`, a user service.
- **It follows `graphical-session.target`.** Seen active on KDE, GNOME, Cinnamon and Hyprland 0.57, and inactive on Xfce, MATE, Sway and i3.
- **The enabled unit is the only switch**, for all desktops of a person. Xfce, MATE and LXQt read `/etc/xdg/autostart`, where `packaging/autostart/` has a file that starts the unit if it is enabled. It says `restart`, in case the service of the session before is still there: that one has lost its X server. So the switch and uninstalling take it away everywhere.
- **Where systemd starts the unit, that file must not start it once more.** While `graphical-session.target` is active it says `start`, which does nothing if the service runs, and not `restart`. It is there at all because Cinnamon reads the folder too, and the target can be left from the session before: then systemd starts nothing new. systemd skips the file (`X-systemd-skip`), and so does GNOME up to 48, which reads the folder by itself and obeys only `X-GNOME-HiddenUnderSystemd` [verified: gnome-session 43.0 and 48.0, `gsm-autostart-app.h`] [VM, GNOME 43].
- **Such a desktop is known by a name on the bus that ends with `.SessionManager`, or is `org.lxqt.session`** [verified: lxqt-session, `sessionapplication.cpp`], not by its own name. Without one, and without the target, the window and `ratonera status` show the line for Sway, i3 and older Hyprland. Known limits: nobody sees whether the line is there, nor whether the person has switched our file off in the desktop's own list.
- **A package never enables it.** The first opening of the window does, and says so. The D-Bus file names the unit, so opening the window starts the service.
- **A new service waits up to 10 s for the bus name** (`wait_for_turn`). After a fast new login the one before is still giving the mice back, for up to 5 s, and the line for Sway and i3 starts the program only once.
- **`ExecStopPost=ratonerad --release`** also runs after a crash or a kill, and is what makes "it gives your mouse back" true. When nothing is owed it opens no mouse. It waits 5 s for a mouse that is away.
- **`Restart=on-failure`:** "Quit Ratonera" and "Stop" are good ends, so it stays away. **`RestartPreventExitStatus=1`:** it could not begin, above all because another one is running.
- **No `WatchdogSec`.** Feeding a watchdog wakes the service every few seconds for ever. The cost: a service that hangs is noticed by nobody and can hold a key down until it is stopped.
- **No `RuntimeDirectory`:** systemd would delete the folder with the locks that keep `ratonera restore` and the service from using one mouse at once.
- The log is that of systemd: `journalctl --user -u ratonerad`, or "View logs" in the window. What is never in it: `safety.md`.

## CI
`ci.yml` runs the lints, and the tests on x86_64 and ARM, once for each state of the files. `packages.yml` runs `shellcheck`, `cargo-deny` and the packages, only when one of their files changes. `release.yml` keeps the pull request with the next version. It builds and does not test: before it attaches the files it waits for `ci.yml` of the same commit. Do not make the checks required for `main`: GitHub runs none for the pull request of release-please, nor for one that changes only documents, and both would wait for ever. Actions are pinned to a commit.
