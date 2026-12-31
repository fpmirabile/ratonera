# Logitech mice: HID++

For `crates/proto/src/hidpp` and `crates/sim/src/hidpp`. The code says what is done; this file has the facts with their sources and the reasons. Lights have a file of their own, `lights.md`. What a real mouse answered is in `real-devices.md` and marked `[real]` here: always a G502 X PLUS; the ids in brackets (P5, T3) are its tests.

**Sources.** `SOL` = Solaar 1.1.20, `logitech_receiver/`. `RB` = libratbag `f77322f`, `src/`. `CV` = cvuchener/hidpp `474ac10`, `src/libhidpp/hidpp20/`. `DJ`, `KP`, `KR` = Linux v6.18, `drivers/hid/`: `hid-logitech-dj.c`, `hid-logitech-hidpp.c`, `hidraw.c`. `OL` = [OpenLogi](https://github.com/AprilNEA/OpenLogi), `crates/openlogi-hidpp/src/feature/`. `OR` = OpenRGB, `LogitechProtocolCommon.cpp`. `GH` = [g502-hub](https://github.com/Ahmedxsaad/g502-hub) `9e7085e`, `docs/`. `OM` = OpenMouse, `mouse-protocol` `f067e8f`. Only facts are taken from them, never code (`safety.md`).

## How a mouse is used
1. **One node: the HID++ interface of the receiver.** It carries the messages of receiver and mouse, and no movement. The kernel leaves device messages there on purpose for programs like this [DJ:1613-1619]. On the child node we would wake 1000 times a second and share a queue of 64 reports [KR:103, 579].
2. **Only looked at until the first change; then host mode for as long as the service runs**, whatever the profile contains. In onboard mode the stored steps of the mouse replace our DPI at the next press of a DPI button [GH `hardware-notes.md:42,50`], and the G502 X PLUS refuses a polling rate there [real]. Starting and stopping for each profile would cut buttons that are held.
3. In host mode the mouse stops doing the work of its DPI, DPI shift and profile buttons, so we do it (`factory = "dpi_up"` in the device file). The wheel tilt too: testers disagree whether it still scrolls by itself.
   - **Before that, the button for the next profile goes through the profiles that are stored in the mouse**, so a person sees only that the DPI changes: on a G502 X PLUS with five steps it went to the third [real, December 2026]. That each of those profiles begins with a step of its own, as in the simulated mouse, is the likely reason [assumption]. We do not touch a mouse for which nothing is set, but the window can say whose profiles they are (`MouseState::own_profiles`).
   - **A second profile of ours is reason enough to use a mouse with such a button** (`Settings::has_work_for`), also if nothing is set for it. A mouse that was given back stays free all the same: a note in `given-back/` in the state folder, until something is set for it. "Reset all" notes every model with such a button, connected or not. The names are from the device files and never from the settings, which can be a stranger's.
4. A table silences the buttons that we handle. The mouse reports them as events, and what they do goes out through `/dev/uinput`. Movement, wheel and left click do not pass through us, except while a button is held that scrolls with the movement (`input.md`).
5. **Everything is checked and set again on every return** of the mouse. Nothing is assumed to have survived.
6. One request at a time; events before anything queued; lights last.

Rejected: writing an onboard profile (there is only flash, no profile in RAM [CV `IOnboardProfiles.h`]); an evdev grab for this mouse (4 of 11 buttons never reach evdev); handing back before each sleep (the first press after a pause would do the stock function).

## Messages
`[report, device, feature index, function<<4 | id, parameters...]`, padded with zeros. Report `0x10` has 7 bytes, `0x11` has 20 [SOL/base.py:90-98]. `0x20`, `0x21` and others are ignored.
- Requests to the mouse use `0x11`, as the kernel does [KP:392-397].
- **Device byte:** receiver `FF`; mouse 1 and up; with a cable `FF` [assumption].
- **Answer:** same device, feature index and whole function byte. **Error 2.0:** `[.., dev, FF, index, fn|id, code]`. **Error 1.0:** `[10, dev, 8F, index, fn|id, code]` [SOL/base.py:729-767]. Codes 2.0: 1 unknown, 2 invalid argument, 3 out of range, 4 hardware, 5 not allowed, 6 bad index, 7 bad function, 8 busy, 9 unsupported.
- **Event:** id 0, or a 1.0 message with byte 2 >= `40` and no `8F`. An answer with a foreign id belongs to another program and is never parsed.
- **Ids in use:** kernel 1, logiops 2 and 3, OpenMouse 5, OpenRGB 7, libratbag 8, LGSTrayEx A, Solaar B, G HUB D, firmware F [SOL/base.py:897-915 and the source of each]. **Ratonera:** pings `C`, questions 4, 6, 9 and E, always the one that has been free for longest, so that a late answer is not taken for a newer one.
- `ratonerad` and `ratonera` would share them, so each takes a lock: `$XDG_RUNTIME_DIR/ratonera/<hidrawN>-<device>.lock`.

## Features
Offsets begin at the first parameter byte; `W` is 16 bits, big-endian. **Bold functions are accepted**; `RULES` in `guard.rs` is what counts. Indexes come from discovery on every connection and are never constants.

| Feature | Function: parameters -> answer | Source |
|---|---|---|
| 0x0000 Root | **0**: id W -> index, flags, version (index 0 = absent). **1** ping: 0, 0, mark -> major, minor, mark | SOL/hidpp20.py:379-387 |
| 0x0001 Feature set | 0 -> count without the root. **1**: index -> id W, flags, version | :165-175, 316-328 |
| 0x0003 Firmware | **0** -> count, unit id[4] (**private**), transports W, model id[6]. 1: entity -> type, name[3], major, minor, build W | :1771-1834 |
| 0x0005 Name | **0** -> length. **1**: offset -> text. **2** -> kind (3 = mouse) | :1836-1870 |
| 0x1004 Battery | **0** -> levels, flags (bit 1 = has percent). **1** -> percent, level (8 full, 4 good, 2 low, 1 critical), charge, external power. Event 0 the same | KP:1550-1754 |
| 0x1000 Battery | **0** -> percent (0 = unknown), next level, status. G305 | SOL/hidpp20.py:2191-2204 |
| 0x1001 Battery | **0** -> mV W, flags. Event 0 the same. G502 LIGHTSPEED | :2207-2241 |
| 0x2201 DPI | **1**: sensor, 0, page -> sensor, list. **2**: sensor -> sensor, dpi W, default W. **3**: sensor, dpi W | SOL/settings_templates.py:1035-1085 |
| 0x2202 DPI | **1**: sensor -> byte 2: separate Y, lift-off. **2**: sensor, axis, page -> list from byte 3. **5** -> sensor, x, default, y, default, lift-off. **6**: sensor, x W, y W, lift-off | :1088-1166 |
| 0x8060 Rate | **0** -> bit i = (i+1) ms. **1** -> ms. **2**: ms | :592-622 |
| 0x8061 Rate | **1** -> W, bits 0-6 = 8, 4, 2, 1 ms, 500, 250, 125 us. **2** -> index. **3**: index | :625-652 |
| 0x1D4B Wireless | Event 0: byte 1 = 1 "configure me again" | SOL/notifications.py:321-333 |
| 0x8070, 0x8071, 0x8081, 0x8100, 0x8110 | Below | |

**A new message** needs all of these, and the tests fail if one is missing:
- its feature in `mod feature` (`crates/proto/src/hidpp.rs`), and the bytes in `codec.rs`, or `lights.rs` for lights
- a line in `RULES` and in the test `the_accepted_functions_are_exactly_these`, both in `guard.rs`
- in `crates/sim/src/hidpp/` a line in `rules.rs`, written from the source and not copied from `RULES`, and the answer in `firmware.rs` or `lamps.rs`
- its row here, with the source

- **DPI lists:** items W; the top bits `111` mean "step" (low 13 bits) and the next item ends that range; 0 ends the list.
- 0x2202 and 0x8061 count as stored in the mouse and are not offered for each profile until P5 was done on such a mouse. A mouse whose DPI may be stored and that has DPI buttons is not taken over, or each press could wear out its memory.
- **Never in the list:** 0x00C0-0x00D0 (firmware), 0x1802 reset, 0x1500 pairing, other 0x18xx, hidden ones, 0x1E00. 0x2121 (wheel) neither: the kernel turns on high resolution at each connection [KP:3671], and changing it breaks scrolling. 0x0020 (cookie) is not used: we set everything again instead of trusting it. For the receiver there is one read, which model is in a place (register `B5`).
- Three levels: `Read`; `Full` also listens to the buttons, sets mode, table, DPI and rate, and can give the lights back; `Lights` also takes them.

### 0x8110: buttons
**0** -> count. **1** start and **2** stop the reports. **3** -> one byte for each slot. **4** sets them: 0 = send nothing, 1-16 = HID button. Event 0 = W, bit n = slot n is held, always the full state, so a lost one heals with the next [CV `IMouseButtonSpy.h:28-60`].
- The event tells the physical button whatever the table says; the table counts only in host mode, and writing it outside is an error [CV; OL `spy.rs:275-277`].
- The table is in RAM. **It survives going back to onboard mode, where silenced buttons stay dead** [OL PR 2222, G502 X LIGHTSPEED]. The order of the hand-back follows from this.
- **0 silences** on the G502 X PLUS [real] and on a G502 X. On a G502 LIGHTSPEED it is said to mean "as from the factory" [Gearshift `features.py:538-545`]. So it is measured for each model.
- Some firmware answers all zeros in onboard mode. **That is no baseline**: writing it back would kill every click. Such a mouse keeps its buttons: the driver does not take them over. `factory_button_map` in the device file helps only to hand a mouse back when the record of what it had is damaged.
- Order of G HUB: host mode, reports, table; then DPI and rate [OM `hidpp.ts`, `startButtonListener`].

**The table that we write:** left, right, middle, back and forward that keep their work get 1 to 5 **by meaning** (on the G502 X PLUS forward is slot 5, and the factory's `01..0B` would send button 6 for it); every other known button and every reassigned one gets 0; a slot that the device file does not know keeps what it had. A button with a second action is always silenced, because writing at the press of the button that is held would race the next click. The guard refuses a table in which any slot but the left one is 1, or the left one is not. A slot is never changed while its button is down (T8), and the table is never sent again without looking at the buttons first.

### 0x8100: onboard profiles, mostly read
**0** -> memory, formats, counts, sector size W, layout. **1** set mode: 1 onboard, 2 host, until switched off. **2** -> mode. **4** -> memory, current profile. **5**: memory, page, offset W -> 16 bytes; the last read begins at size - 16, because 255 is odd. 11 -> DPI step. 3, 11 and 12 are refused. **6, 7, 8 write flash: no code for them exists.** Events 0 and 1 (profile, DPI step) are not sent in host mode [CV `IOnboardProfiles.h:58-152`; OL/onboard_profiles.rs:102].
- Directory: sector `0000`, entries `sector W, enabled, 0`, ends with `FFFF`; CRC-CCITT in the last two bytes [SOL/hidpp20.py:1638-1659]. A sector with a bad CRC is not interpreted.
- In host mode the G502 X PLUS says profile 0 [real], so the file of what is owed keeps the number that was in use.

- **A mouse without a file describes itself** (`learned.rs`). Sector `0101` is the first factory profile, in read-only memory [libratbag `hidpp20.c`, `HIDPP20_ROM_PROFILES_G402`], so what somebody stored with G HUB changes nothing. From byte 32 it has four bytes for each button [SOL/hidpp20.py, `OnboardProfile.from_bytes`]: `80 01 W` a mouse button, one bit each; `90 n` a function [libratbag `hidpp20.h`, `HIDPP20_BUTTON_*`]. One that we do not know is enough to leave the mouse to the generic path.
  - That button n of the profile is slot n of 0x8110 is an [assumption], checked only by the two counts and by the left button (`Layout::confirm`). To try on a real G502 X PLUS: read `0101` and compare with its file.
  - Only for `DESCRIBE_THEMSELVES` in `crates/model/src/device.rs`, with a cable: each needs a udev line, and a receiver can have a keyboard behind it. A file of the person comes first, also one that is not about this protocol.

### Lights
**What a mouse can do with its lights, in which order to ask, and what the program does with it: `lights.md`.** 0x8071 and 0x8081 are in its sections 4, 5 and 8. What was seen on a real mouse is in `real-devices.md`.

**0x8070**, zones: **0** -> zones. **1** and **2** describe zone and effect. **3**: zone, effect index, parameters[10], persistence; **byte 12 must be `00`**, the opposite of 0x8071 [GH `protocol.md` 4.1]. **8**: only `01 01` and `00 00`. The G305 has this feature without a light that a person could see [libratbag `logitech-g305.device`, `Leds=0`], and a device file cannot say "none" yet.

Each of the three marks for "do not store this" has a constant and a check of its own, and each has to be proven by itself (P6, P7).

## Finding the mouse
From sysfs, without opening anything (`discovery.rs`).
1. `HID_ID` with vendor `046D`, and a report descriptor with `10` (6 bytes) and `11` (19 bytes). Never by interface number.
2. **Receiver:** has child devices `0003:046D:<id>.*`, or the driver `logitech-djreceiver`. `HID_PHYS` of the child ends in `:<slot>`. That gives slot and id without a message, also while the mouse is off.
3. Without children (an older kernel): register `B5`, sub `20 + slot - 1` -> id at 3-4, kind at 7 [SOL/receiver.py:245-295].
4. **Cable:** anything else that matches. Whether it is a mouse is asked (0x0005 fn 2) and not looked up, or a new mouse could not be used without a file.

Cable and receiver are two links to one mouse, known by a hash of model and unit id that is never logged. The kernel sends requests of its own and does not disturb. Solaar sets its saved settings at each connection [SOL/device.py:593-623]; see "Other programs" in `safety.md`.

## Sleep, losses, retries
The values are in `link.rs`, `mouse.rs` and `mouse_loop.rs`.
- **Link events:** `[10, slot, 41, proto, flags, id]`, flag `40` = link **down** [SOL/notifications.py:189-220; the fields: DJ:939]; `[10, slot, 40, 02]` = unpaired.
- **Away:** that flag; a ping answered with 1.0 error `09`, `04` or `08`; or 2 s without an answer. **Back:** link up, 0x1D4B or any event. The first command after waking can fail, so it is repeated.
- **Never keep the mouse awake:** no periodic questions. After silence we look after 1, 10 and 120 s and then no more, until settings are sent, the mouse is moved (at most once a minute, `PAUSE`), or it is to be handed back. While a button is held or a macro repeats, 1 s of silence is enough to ask, and without an answer everything is released.
- A question without an answer is followed by a ping after 200 ms (`PING_AFTER`). Busy (8): wait 30, 60, 90 ms.
- **Late answers:** deadlines are absolute. An answer repeats the function and the id of its question, not the parameters. If all four ids still miss one, a question that only reads waits until the oldest was asked 5 s ago (`FORGOTTEN`). Writes never wait: they are read back.
- **A mouse that answers badly** is opened up to 15 times (`OPENINGS`) and then left alone until the settings change, the computer has slept, it is connected again, or somebody moves it. After a refusal or a fight with another program it waits for the settings.

## The hand-back
**In this order:** stop the reports; host mode, if something else left it; write the saved table; read it back; DPI and rate; the lights; the mode it had; then the DPI once more outside host mode; delete the saved file. Leaving host mode loads the stored profile, so a crash while DPI shift is held heals too.

| Event | Keys that are held | Mouse |
|---|---|---|
| Normal end, logout | we release | we hand back |
| Panic, `kill -9` | **the kernel releases them** when the uinput file closes | left and unassigned standard buttons work; the rest are dead until `ratonerad --release`, which systemd runs after every end |
| Computer crash | gone | handed back at the next start, or by switching it off and on |
| Any of these with the mouse asleep or away | released | stays **owed**, and is settled first when it returns |
| The service hangs | may stay down | the same; nobody notices, because there is no watchdog (`packaging.md`) |

What cannot be read back is not called restored: the person is told.

## Known limits
- The mouse reports only changes. If Linux does not tell which buttons are down, an ordinary button is silenced only after the first report. Then the first reassigned button after taking over can act natively once.
- After a crash with two reassigned buttons down, letting go of one is taken for a press of the other: the bytes are the same.
- Buttons that were down when we lost sight of them are forgotten after 60 s (chosen, not measured).
- Taking over while DPI shift is held takes the shifted DPI for the mouse's own (P12). So a pause that ends while it is held, and was pressed on the step right beside the slow one, leaves the slow step as the last one: the mouse tells it like a press of the DPI button.
- Newer firmware differs: a G502 X on 30.01 has profile format 10, 0x2202 and 0x8061 [GH `protocol.md:613`].
- 0x1B04 (office mice), HID++ 1.0 and HID++ over Bluetooth are not built: such mice use the generic path.
