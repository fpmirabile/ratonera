# Mice and desktops

## Mice

| Mouse | Tested on a real one | Buttons, macros, profiles | Battery | DPI and polling rate | Lighting | Special buttons, such as sniper |
|---|---|---|---|---|---|---|
| Logitech G502 X PLUS | Yes | Yes | Yes | Yes | Yes, new | Yes |
| Other Logitech G mice with a cable: G102, G203, G302, G303, G402, G403, G502, G703, G705, G900, G903, G Pro, MX518 | Not yet | Yes | Yes | If the mouse allows it | No | If the mouse says what they do |
| Any other mouse | Not yet | Yes | If Linux knows it | No | No | No |

Those Logitech mice need no setting up: Ratonera asks the mouse what its buttons do. If a mouse does not say it, or is connected through its receiver, it works like any other mouse for now.

You have another one? [Add it](adding-a-mouse.md), no programming needed, or [tell us](https://github.com/fpmirabile/ratonera/issues/new/choose) how it works, and it gets a line here.

## Desktops

| Desktop | Profile follows the app in front | Pointer speed of a mouse without DPI | Touchpad settings |
|---|---|---|---|
| KDE Plasma | Yes | Yes | Yes |
| Cinnamon | Yes | One for all mice | Yes |
| GNOME on Wayland | Only with the extension [Focused Window D-Bus](https://extensions.gnome.org/extension/5592/focused-window-d-bus/). Without it you choose the profile | One for all mice | Yes |
| MATE | Yes | One for all mice | Yes |
| Sway, Hyprland, Xfce, i3 | Yes | No | No |

KDE Plasma was tried on a real computer, the others in virtual machines. The touchpad settings were not tried on a real touchpad yet: [tell us](https://github.com/fpmirabile/ratonera/issues/new/choose) how it goes.

On Sway, i3 and Hyprland with `hyprland.conf` you add [one line](terminal.md#the-service), so that it starts with the computer.

## Commands and uninstalling

[In the terminal](terminal.md).

## Other programs for mice

Solaar, Piper, OpenRGB and Ratonera undo what the others do. Use only one of them for the same mouse.
