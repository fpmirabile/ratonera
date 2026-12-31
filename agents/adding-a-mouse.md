# Adding a mouse

For when a person asks you to do it. [docs/adding-a-mouse.md](../docs/adding-a-mouse.md) has the format, the commands and the reasons; read it first.

1. **Ask** for the brand and model, each way it can be connected, and whether Ratonera runs. If it does, "Set up buttons" and then "Edit buttons", "Share this mouse" give a file: ask for its text. Save it as `devices/<brand-model>.toml`. It has only the connection in use, so ask for the ids of the others as in step 2, and for the last two things of that step too: the keyboard and the general name. Then go on with step 4. No "Set up buttons"? The mouse has a file already, or Linux shows only its receiver; then stop: it cannot be added yet.
2. **Otherwise the person runs the commands of the guide and pastes the result.** You do not: one of them opens devices, and the other lists every device that they have.
   - The ids: once for each way to connect the mouse, and only the lines of the mouse. Do not repeat anything else that they paste. An id that they did not paste stays out, also if you know it.
   - The code and the place of every button but left, right and wheel, the two thumb buttons too.
   - Whether the receiver also serves a keyboard, if it is not from Logitech. If so, or if nobody knows, stop before step 5 and say why.
   - Whether the name in the `N:` line is a general one and not the brand: the guide says what then.
3. **Write** `devices/<brand-model>.toml` like the example in the guide, with `status = "untested"`. **A button that Linux does not report must not be in the file at all**: listed with a guess, it is offered and never reacts, or even stops working. Leave out every field that nobody has measured: `family`, `factory`, `spy_bit`, `factory_button_map`, `[[leds]]`. The places `at` may be estimated from what the person says; tell them that you did.

   **No shell, or no copy of the project?** Then give the person the file, let them run `ratonera check` if they have Ratonera, and have it handed in by issue. Say that nobody has checked it. Never say that a check passed if you have not seen its output.
4. **Check:** `cargo run -p ratonera-cli -- check devices/<brand-model>.toml` says `right. It is for ...`, or names every mistake. Clear up each line with "Look again".
5. **Add the lines for udev:** `cargo test -p ratonera-model` fails with `add this line for ...` for each id that has none in `packaging/udev/70-ratonera.rules`. Copy the line as it is, and run it again until it says `test result: ok`. The line lets every program of a person read that device, on every computer with Ratonera, so the id must be that of a mouse and nothing else. If you change an id later, take its old line out.
6. **Show the person** the whole file. With Ratonera installed they can try it at once: a copy in `~/.config/ratonera/devices/` counts without building anything. Without it, point to "Install" in README.md; they do that, not you.
7. **Never set `status = "verified"`.** That is for a person who did all that the guide lists on the real mouse.
8. **Tried on the real mouse?** Add its line to `docs/compatibility.md`.
9. **The pull request:** title `feat(mouse): add the Brand Model`. Under "How I tried it" the person's own words, or "nothing yet".
