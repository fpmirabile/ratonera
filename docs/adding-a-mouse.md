# Add a mouse by hand

You write one small file, `devices/<brand-model>.toml`, and send it as a pull request. Everybody with that mouse then sees its buttons with their real names.

**You do not have to write it:** "Set up buttons" in the app makes the same file. See [CONTRIBUTING.md](../CONTRIBUTING.md#add-your-mouse).

1. [Create the file](#1-create-the-file)
2. [Find the ids of the mouse](#2-find-the-ids-of-the-mouse)
3. [Find the codes of the buttons](#3-find-the-codes-of-the-buttons)
4. [Check it](#4-check-it)
5. [Try it](#5-try-it)
6. [Send it](#6-send-it)

More: [private data](#private-data) · [Logitech mice](#logitech-mice) · [a drawing](#a-drawing) · [let an AI do it](#let-an-ai-do-it)

**One rule for all steps: never guess.** Leave out what you do not know. A wrong number can silence a button of somebody else.

## 1. Create the file

Save this as `~/.config/ratonera/devices/brand-model.toml`, with the name of your mouse:

```toml
schema = 1
id = "brand-model"            # the file name without .toml
name = "Brand Model"
status = "untested"

[match]                       # at least one, see step 2
usb = ["1234:5678"]           # with a cable, or with its own receiver
bluetooth = ["1234:5679"]

[[buttons]]
id = "left"                   # a-z, 0-9 and _
label = "Left click"
native = "left"               # left, right, middle, back, forward, scroll_left or scroll_right
at = [0.36, 0.22]             # place on the drawing: from the left, from the top, 0 to 1

[[buttons]]
id = "sniper"
label = "Button under the thumb" # at most 24 letters, or it is cut
where = "the front one of two" # only if the name does not say it
linux_code = 277              # any other button, see step 3
at = [0.22, 0.42]
```

Usual places for `at`:

| Button | `at` |
|---|---|
| Left | `[0.36, 0.22]` |
| Right | `[0.64, 0.22]` |
| Wheel | `[0.50, 0.20]` |
| Front thumb button | `[0.20, 0.42]` |
| Rear thumb button | `[0.22, 0.55]` |

## 2. Find the ids of the mouse

```sh
grep -E '^(I|N|S):|^$' /proc/bus/input/devices
```

It lists all your devices. Find your mouse:

```
I: Bus=0003 Vendor=046d Product=4099 Version=0111
N: Name="Logitech G502 X PLUS"
S: Sysfs=/devices/.../0003:046D:C547.0009/0003:046D:4099.000A/input/input83
```

Look at the `S:` line first:

| You see | Write |
|---|---|
| Two parts, such as `0003:046D:C547` and `0003:046D:4099`: a Logitech receiver | `receiver = ["046d:4099"]`, only the second one |
| One part, and `Bus=0003` | `usb = ["vendor:product"]`, from the `I:` line |
| One part, and `Bus=0005` | `bluetooth = ["vendor:product"]`, from the `I:` line |

**Do it again for each way to connect the mouse:** cable, wireless, Bluetooth. Each has its own id.

Two cases to watch for:

- **The receiver came with a keyboard, or its name says "keyboard" or "receiver", and it is not from Logitech:** do not send the file. Its id would open that keyboard to every program. On your own computer the file still works.
- **The name is a general one, such as "USB Optical Mouse":** other models may have the same id. Say so in the pull request, and use names that fit any mouse, such as "Button 6".

## 3. Find the codes of the buttons

```sh
sudo libinput debug-events
```

Press each button and read the number, such as `BTN_TASK (279)`. No such command? Install `libinput-tools` (Arch, Debian, Ubuntu) or `libinput-utils` (Fedora).

| You see | Write |
|---|---|
| 275 | `native = "back"` |
| 276 | `native = "forward"` |
| Another number, usually up to 287 | `linux_code = 279` |
| `KEYBOARD_KEY` | Leave the button out: it types a key and goes on doing it |
| Nothing | Leave the button out: Linux does not see it, as with many DPI buttons |

## 4. Check it

```sh
ratonera check
```

It names every mistake at once, and opens no mouse:

```
~/.config/ratonera/devices/brand-model.toml: 2 mistakes
  button 'left': there is no 'lable'. There are: at, factory, id, label, linux_code, native, spy_bit, where
  button 'left': 'label' is missing. A correct line: label = "Back"
```

Go on when it says `right`. A line with "Look again" is no mistake, but most likely not what you meant.

## 5. Try it

The file counts as soon as it is right. In Ratonera:

1. The mouse has the right name, with each way to connect it.
2. Each button can be changed, and it is the one that its name says.
3. After "Quit Ratonera", every button does again what it did before.

All three on the real mouse? Then write `status = "verified"`. Otherwise leave `"untested"`. To go back, delete the file.

## 6. Send it

1. Copy the file into [`devices/`](../devices) of your fork.
2. Run `cargo test -p ratonera-model`. It prints a line for each id:

   ```
   add this line for Brand Model to packaging/udev/70-ratonera.rules, below the others like it:
   SUBSYSTEM=="input", KERNEL=="event*", ENV{ID_INPUT_MOUSE}=="1", ATTRS{id/vendor}=="1234", ATTRS{id/product}=="5678", TAG+="uaccess"
   ```

3. Copy each line into [`packaging/udev/70-ratonera.rules`](../packaging/udev/70-ratonera.rules), and run it again until it says `test result: ok`.
4. Open a pull request with the title `feat(mouse): add the Brand Model`, and say what you tried on the real mouse.

No git? Paste the file into the issue ["My mouse is missing"](https://github.com/fpmirabile/ratonera/issues/new?template=mouse.yml).

## Private data

Paste only what this page asks for, and read it first:

- `solaar show` prints the **serial number** of your mouse and receiver.
- The whole of `/proc/bus/input/devices` has serial numbers in its `Uniq=` lines, and names such as "Anna's headphones".
- A drawing can have the name of your home folder in it.

## Logitech mice

`family`, `factory`, `spy_bit`, `factory_button_map` and `[[leds]]` are only for them, and each has to be measured on a real mouse, as in [`g502-x-plus.toml`](../devices/g502-x-plus.toml). Not measured? Leave them out, with the special buttons: those go on working by themselves.

A file with `family` needs a line for `hidraw` in the udev rule too, like those of the G502 X PLUS in [`70-ratonera.rules`](../packaging/udev/70-ratonera.rules). To try it first, put that line into `/etc/udev/rules.d/71-ratonera-own.rules`. Never open a whole receiver: a keyboard may be on it.

`dpi` and `report_rates_hz` are only for the simulated mouse of the tests.

## A drawing

Optional. Without one you see a plain mouse with your markers. Draw it from the mouse in your hand, seen from above. No pictures or logos of the maker, and nothing traced from them. Save it as `devices/brand-model.svg`:

```svg
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 600 900" fill="none" stroke="#000" stroke-width="3">
  <path id="body" d="M 90 300 C 90 100 200 40 300 40 C 400 40 510 100 510 300 V 600 C 510 780 420 860 300 860 C 180 860 90 780 90 600 Z"/>
  <path id="button-left" d="M 130 280 C 140 130 210 70 290 64 V 300 H 130 Z"/>
  <path id="button-sniper" d="M 100 330 H 160 V 420 H 100 Z"/>
  <path id="seam" d="M 300 40 V 300"/>
</svg>
```

- Only paths, no pictures and no text. Colors are ignored.
- `body` is the outline, `button-<id>` a button, `light-<number>` a light from `[[leds]]`. The rest is only drawn.
- Each button in the file needs its path, and its `at` has to lie on it.
- In Inkscape choose "Save as", "Plain SVG". Then search the file for `/home/` and remove what you find.

Check it with `cargo test -p ratonera-ui drawing`. It is shown only once it is in the project, not from your own folder.

## Let an AI do it

Give it this text:

> I want to add my mouse to Ratonera. Read https://github.com/fpmirabile/ratonera/blob/main/agents/adding-a-mouse.md and follow it. Tell me what to run; I run it and paste what it says. Do not open devices or use sudo yourself: what needs it, you give to me. Do not guess: what my mouse has not told stays out of the file. If you could not run the checks, say so. At the end show me the whole file and tell me how to try it.
>
> My mouse is: *brand and model, and how it is connected*
