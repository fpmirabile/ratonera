# Lights of Logitech mice: the contract between hardware and software

What a program may ask of the lights, in which state and order, what the mouse promises, and what it forgets. For `crates/proto/src/hidpp/lights.rs` and `crates/sim/src/hidpp/lamps.rs`; everything else about these mice is in `logitech.md`. Written for the G502 X PLUS (8 lights, features 0x8071 v2, 0x8081 v2, 0x8100 v0, firmware MPM 27.00 b0016); section 10 says how other families differ. No HID++ knowledge needed.

**How sure is each fact.** Every fact carries a mark, and after it the number of *independent* sources (a project that copied another counts once; section 12 lists them):

| Mark | Meaning |
|---|---|
| **M** | seen on this model, by eye or in a recording of the traffic |
| **S** | seen on a sibling, which is named |
| **R** | only read, in Logitech's documents or in somebody's code |
| **I** | inferred by us from the facts named |
| **U** | unknown |

A letter pair such as LH is a source. "PT" is a test of this project on a real G502 X PLUS.

**The program follows this contract**, and section 2 says how. A change of the lights begins there. On a real mouse the owner has seen both work: the effects that it plays by itself, and a colour for each light.

## 1. The contract in one page

1. The mouse has an effect engine. **One request starts an effect, and the mouse then plays it alone**, a wave over all 8 lights included. Nothing has to be streamed for Off, Fixed, Breathing, Cycle, Wave and Logitech's own animation. (M, 3)
2. A program must **claim** the lights first, and **release** them at the end. Without the claim an effect is refused; after the release the mouse plays the light of its stored profile again. (M, 5)
3. "Accepted" does not mean "visible". An effect starts at once only if the lights are in the power mode that the effect was sent for. So **read the power mode after the claim, and set it to 1 (full) if it is not**. This is what Logitech's own program does. (rule: R, 1; G HUB doing it: M, 1)
4. A mouse that has just changed its mode or profile paints its own light again shortly after, over anything sent just before. **Send lights last, and once more after about a second.** (M, 1)
5. A colour for each light is a **frame** through another feature, 0x8081. It needs the effect "host streaming" to be on, or the engine paints over it. (M, 3)
6. All of this lives in RAM. Switching the mouse off, sleep, or a lost link ends it. The mouse tells when it is back; it never restores our light. (M, 3)
7. Whoever claims with "power modes" also takes over dimming: **the mouse then no longer turns its lights off by itself**, it only tells that it lies still. (M, 2)
8. What stores in the mouse is a short list (section 8). None of it is needed for any effect here.

## 2. What the program does with it

**The mouse plays everything; the program streams nothing.** So no timer of ours runs while an effect does, and a locked screen or a low battery changes nothing.

| What a person gets | Requests |
|---|---|
| Off, Fixed, Breathing, Cycle | one effect of cluster 0 |
| Wave with speed, brightness and two directions; Logitech's animation with brightness | one effect of cluster `FF`, its index looked up by the id |
| A colour for each light, standing still | the effect "host streaming", two requests with the colours, one that shows them. Another colour later: the last three |
| The mouse's own light | the release, once |

- **The order:** claim; read the power mode, and set it only if it is not 1; the effect; after a second the effect again. The same after waking, and after a change of the mode by somebody else. A change of the effect while we hold the lights is one request.
- **Nothing is sent before a person has chosen something** on the page "Lighting" or in the settings file. "Device default" releases the lights and sends no more.
- **At rest:** when the mouse says that it lies still, Off follows after the time that the person chose, and the effect again when it moves.
- **At rest for longer** the lights are released, a minute after they went dark and after the mouse should be asleep (300 s on this model), whichever is later: 6 minutes without movement for the choices 1 and 5 min, 11 and 31 for 10 and 30 min. Nobody knows whether a claimed mouse falls asleep (section 10), and this way it does not matter. After a release the mouse sends no news of movement, so the program looks at the mouse's input node in Linux, as it does for a mouse that fell silent, and takes the lights again at the first movement or click. If it cannot open that node, only a click does it.
- **With "Never"** nothing is switched off and nothing released. The effect plays until the mouse falls asleep by itself; if a claim keeps it awake, until the battery is empty. That is what the person chose.
- **A release** may take half a second to be answered, and nothing else waits for it: if buttons, DPI or polling rate are to change, the program stops waiting and sends them. The release is sent once more after that, and a new claim not sooner than 700 ms after it stopped waiting. Once a release was answered it is not repeated, neither after sleep nor at the end. When the computer goes to sleep there is one second for all of the hand-back, and a release that was sent and not answered in it does not count as failed.
- **Another program** that claims the lights keeps them, until the person chooses something else, also after the mouse has slept. The program then sends no release at its end either.
- **The guard** (`guard.rs`) refuses what section 8 lists. Of 0x8071 fn 8 it accepts zeros and exactly `01 01`; of fn 5 `01 03 04`, `01 03 02` and `01 00 00`.
- **`PROVEN`** in `lights.rs` says which kinds of request real mice get. `effects`: yes, by the test PT and three projects. `pictures`: yes, by three independent projects (section 9), and seen by the owner on a real mouse. `zones` (0x8070): no. Nobody here has tried it, and its store flag has the opposite meaning.
- **`REVIEWED`** beside it lists the models for which `PROVEN` counts, by the ids that the mouse itself gives: so far only this one. Every other mouse, also one with a person's own device file, gets no lights and the words "not tested yet". The same for any mouse with a cluster that says it can store effects (byte 6, section 4). A change of either list needs a review.
- **The simulated mouse** has the list of cluster `FF`, the power mode with "accepted and not shown", its own repaint after a change of mode, and the late answer to the release. The test `a_color_that_is_accepted_and_not_seen` replays section 5.2.

Not built: a wave in colours of one's own, and light that follows the screen. They need a stream (section 5.3) and its cost in battery, which nobody has measured.

## 3. Words

- **Request**: 20 bytes, `11 <device> <feature index> <function << 4 | software id> <16 parameter bytes>`. Below only `feature fn: parameters`. The mouse answers each one. Two-byte values (W) are big endian unless said otherwise. The feature index is asked at run time, never assumed.
- **Cluster**: a group of lights that plays one effect. This mouse has one, number 0. **Cluster `FF`** means "all lights together" and has *an effect list of its own*.
- **Effect index**: the place of an effect in the list of *its* cluster. **Effect id**: what it is. Requests take the index. The index is looked up from the id; it differs between models.
- **Onboard mode / host mode** (0x8100 fn 1: `01` / `02`): who applies DPI, buttons and polling rate.
- **Claim**: 0x8071 fn 5. Independent of the mode above.
- **Power mode of the lights**: 1 full, 2 power save (after 60 s without movement on this model), 3 off.

## 4. What this mouse can play

Asked with 0x8071 fn 0. The first table and cluster 0 are the same in two dumps (M, 2: LH, GL). The list of cluster `FF` was recorded once in full (M, 1: LH); LB confirms its indexes 0, 2 and 4 on another unit (M, 2).

| Ask | Answer | Meaning |
|---|---|---|
| `FF FF 00` | `FF 00 01 00 33 00 04 05` | byte 2: 1 cluster. **Byte 7: 5 effects on cluster `FF`** |
| `00 FF 00` | `00 00 00 01 04 01 00 00` | byte 4: 4 effects. **Byte 6 = 0: this cluster cannot store effects** |
| `<c> <i> 00` | `<c> <i> id W, abilities W, period W` | one effect |

| Cluster | Index | Id | Effect | Ten parameters (offset 0 to 9) |
|---|---|---|---|---|
| 0 | 0 | `00` | Off | zeros |
| 0 | 1 | `01` | Fixed | `R G B 02`, zeros. `02` = no ramp |
| 0 | 2 | `0A` | Breathing | `R G B`, period ms W, form (`00`), brightness, zeros |
| 0 | 3 | `03` | Cycle | five zeros, period ms W, brightness, zeros |
| `FF` | 0 | `04` | **Wave** | six zeros, **period low byte, direction, brightness, period high byte** |
| `FF` | 1 | `0C` | Stored animation | slot, first frame W, length W, frame ms W, brightness |
| `FF` | 2 | `0F` | **Logitech's animation**, in use | five zeros, frame ms W (32), brightness |
| `FF` | 3 | `10` | Logitech's animation, at rest | the same |
| `FF` | 4 | `13` | **Host streaming** | zeros |

- Sources of the parameters: G HUB's own requests, recorded twice (M, 2: LB, LH), equal to Logitech's document (R). Those of `0C` and `10` come from stored profiles and the document.
- **Wave**: direction 1 = horizontal, 6 = the other way; G HUB offers only these two here (M, 1). It is a rainbow. Its abilities `8421` name period and two directions, *no* colours (M for the value, I for "so colours are ignored"). Watch the split period: 5000 ms = `13 88` is sent as `88 .. .. 13` (M, 2).
- **Logitech's animation** is what the factory profile plays: G HUB calls `0F` "Pulsar Point" and `10` "Neutron Null". To the eye it is purple on the left, going over into blue on the right (M, 1). Its colours are fixed: the request has no place for them (R).
- Periods from 1000 to 20000 ms, brightness 1 to 100: the ranges of G HUB (M, 1). Brightness 0 means "default" = 100, not dark (R). Fixed has no brightness; darken the colour.
- **Why the wave is easy to miss:** programs that read only the lists of the numbered clusters see four effects. Two well-known ones (OpenRGB, Solaar) describe `FF 04` as "an index past the end, on purpose". It is a regular entry; 4 is also, by chance, the length of cluster 0's list. (M for the list, I for the chance)

## 5. States and order

### 5.1 Taking the lights

| # | Request | Why | Sure |
|---|---|---|---|
| 1 | 0x8100 fn 1: `02` host mode, if the program wants it for other reasons | An effect is taken in both modes. Seen in onboard mode: AE, LH (frames), PT (one of two times). In host mode: everybody | M, 3 |
| 2 | 0x8071 fn 5: `01 03 04` claim | control bits: 1 effects, 2 power modes. News bits: 1 beat of the effect, 2 "moves", 4 "lies still" | M, 5 |
| 3 | 0x8071 fn 8: `00` read the power mode, byte 1 of the answer | 2 after a minute without movement | M, 1 |
| 4 | only if that is not 1: 0x8071 fn 8: `01 01` | makes the lights leave power save | M, 1 |
| 5 | 0x8071 fn 1: `<cluster> <index> <ten parameters> 01` | the effect | M, 5 |
| 6 | about a second after a change of mode or profile, or after waking: 5 again | the mouse paints its own light over early requests | M, 1 |

**Evidence for steps 3 and 4.** In one recording (LH) G HUB took this mouse over seven times. Three times the mouse said "1", and G HUB sent only the effect. Four times it said "2", and each time G HUB set the power mode before the effect. The recording holds only the mouse's answers, so *that* it was set is seen, the value `01` is inferred. HaloDaemon and OpenGHub do the same after meeting it on keyboards (S, G915, G515).

**Byte 12 of fn 1** (the `01` at the end): bits 0-1 where to keep it, 1 = RAM, 2 = EEPROM; bits 2-3 the power mode it is for, 0 = full, 1 = power save (R). `00` is answered and changes nothing (M, 2: LB, OG).

**News bits.** One project says that this model obeys only `01 03 05` over radio. Three others got visible effects with `04` (M, 3: PT, LT, SO). We take `04`: bit 1 would make the mouse send a message in every round of an effect, about every 5 s for a wave of 5 s (M, 1).

### 5.2 Why a colour can be accepted and not seen

PT sent a fixed red in onboard mode. Once it was accepted and seen. Another time it was accepted and the mouse's own animation went on; in host mode the colour was then seen. LH met the same on another unit, in *host* mode, 20 ms after changing the mode. So host mode is not the difference. Two causes fit:

1. **Power save.** If the current power mode is the one that the request names, the effect starts at once; otherwise at the next change of the power mode (R, Logitech, setRgbClusterEffect). A mouse that has not moved for a minute is in mode 2. Best fit for the case of PT (I).
2. **Its own repaint** after a change of mode or profile (M, 1). Best fit for the case of LH (I).

Order 5.1 covers both. Which of them it was in PT stays **U**; nothing depends on it.

### 5.3 A colour for each light

| # | Request | Sure |
|---|---|---|
| 1 | as 5.1, but the effect is `FF <index of id 13>`, ten zeros, `01` | M, 3 |
| 2 | 0x8081 fn 1: up to four times `light R G B` | M, 5 |
| 3 | 0x8081 fn 1: the other four | M, 5 |
| 4 | 0x8081 fn 7: `00 00 00 00 00` shows the frame | M, 5 |

- Lights are 1 to 8, from 0x8081 fn 0 `00 00 <page>`, a bit map from byte 2 (`FF 01`; bit 0 is no light).
- **This mouse answers every page with the first one** (M, PT: the program saw 24 lights and not 8, and fn 1 was refused with error 2; it works since a page that repeats the first one does not count).
- **From the thumb side to the right they are 3 4 8 7 6 5, then 2 (upper) and 1 (lower).** (M, 3: LB and NI by eye, LH from G HUB's own table.) Not 1 to 8.
- A request with fewer than four lights ends at the first light 0 (R). Naming a light that does not exist refuses the whole request (M, 1).
- Sending the first frame twice is needed on a G515 keyboard (S), not here: three projects send it once and it is seen (M, 3).
- With an effect of cluster 0 or `0C` on, frames are accepted and hidden; with `13` they show (M, 1). Without step 1 SO saw the mouse go back to its own animation after 5 to 10 s, while LH still saw the frame after 17 s (M, 1 each). Step 1 costs one request and ends the question.
- **A frame stays.** One frame, then nothing for 75 s: still there, beyond the 60 s of rest (M, 1).
- Error 8 "busy" on fn 7: send it again after 10 ms (R). In 300 frames on this model: never (M, 1).
- Others that commit in the same way: fn 5 three times `first last R G B`; fn 6 `R G B` and up to 13 lights; fn 2 `first`, five colours; fn 3 and 4 differences (R; G HUB uses fn 5 here: M, 1).

### 5.4 Giving them back

0x8071 fn 5: `01 00 00`. The mouse plays its profile's light again (M, 5). The answer can take 370 to 510 ms, so wait longer than for other requests (M, 1). If the program had set host mode, it also sends 0x8100 fn 1 `01`; a mouse left in host mode has no DPI and profile buttons of its own (M, 2: LH, OpenRGB issue 6097).

## 6. How the mouse plays a wave that its list does not show

Two answers, both without a computer:

- **As a live effect** from the list of cluster `FF` (section 4), in RAM.
- **From the stored profile.** A profile (0x8100, format 5, 255 bytes) has four light records of 11 bytes from byte 208: in use/all lights, in use/primary, at rest/all, at rest/primary. A record is an *effect id* and the same ten parameters. Byte 252 says which of them count. Seconds until rest and until off are at 28 and 30, low byte first (M, 3: LH, GL, SO). The factory record is `0F 00 00 00 00 00 00 20 64 00 00`: Logitech's animation, 32 ms a frame, 100 %.
- An animation made in G HUB is `0C <slot>`. Its frames lie in one of 6 slots, put there through the *firmware update* feature 0x00D0 (M, 2: LH, NI).

The same animation can be started in RAM, without touching the profile: G HUB itself does it with `FF 02`, `00 20` ms, `64`, flag `01` (M, 2 recordings: OR, LB).

## 7. What G HUB does

| Effect in G HUB | How on this model | Sure |
|---|---|---|
| Off, Fixed, Breathing, Cycle, Color Wave, Pulsar Point | host mode, claim, **one** 0x8071 fn 1. LB recorded the requests; in LH's recording of Fixed, Cycle, Wave and Pulsar Point there is not one 0x8081 frame | M, 2 |
| Dim at rest | on "lies still": one more fn 1 with less brightness. 270 s later it sets the power mode (the value is not in the recording; "off" is inferred). On "moves": the effect again | M, 1 |
| Freestyle, light from games | host streaming, then 0x8081 (fn 5 and fn 7 seen in a game) | M, 1 |
| Screen Sampler, Audio Visualizer | drawn by the computer, 0x8081 | R; its frame rate **U** |
| Animations of one's own, "on device" | uploaded into a slot through 0x00D0 | M, 2 |
| On-board memory mode | release, onboard mode; the profile was written to flash | M, 1 |

- Frame rate of G HUB's streams: **U**. A contributor of Solaar and OpenRGB calls the design "30 fps"; stored frames last 32 ms, which is 31 per second (M).
- Other programs stream about 20 frames per second to this mouse (M, 2: LB, SK); SK calls that smooth.

## 8. What must never be sent

| Request | What it does | Sure |
|---|---|---|
| 0x8100 fn 6, 7, 8 | writes a profile into flash | M, 4 |
| 0x00D0, any | firmware update; also G HUB's way to upload animations | M, 2 |
| 0x8071 fn 3 with `01` | start-up effect, demo, ramp-down: kept without power | M, 1 |
| 0x8071 fn 1 with bit 1 in byte 12 | "store this effect". This mouse says it cannot, others may | R |
| 0x8071 fn 4 with `01` | factory calibration of the lights | R |
| 0x8071 fn 9 | shutdown: deep sleep | R |
| 0x8081 fn 7 with byte 0 not `00` | "RAM and EEPROM". Stored nothing here (section 9), but it is the store flag | M, 1 |
| 0x8071 fn 7 with `01` | timeouts of rest and off. G HUB sends it; whether it is kept is **U** (one source says no). Not needed | R |

Fn 8 with `01 01` is not on this list: it is on G HUB's normal path (M, 1), the document calls it the *current* power mode and gives it no way to be stored (R), and at least four programs send it to this model (SO, OR, SK, OG).

## 9. Does a frame through 0x8081 ever store anything in this mouse?

**No, as far as anybody has seen.** That is enough to offer a colour for each light on this model.

| Evidence | Strength |
|---|---|
| A frame was sent **with the store flag set** (fn 7 byte 0 = 1). The colours changed. The list of stored animations and **all 16 memory sectors were unchanged**, and the colours were gone when the connection changed | M: same model, same firmware (NI). The strongest: it tried what we never send |
| 300 frames and more with flag 0; after every release the profile's light was back | M: same model, another project (SK) |
| Frames with flag 0, then release; the profile's animation was back | M: same model, a third project (LH) |
| Logitech: 0 = volatile; and "currently there is no difference between 0 and 1" | R: document of version 0, this mouse has version 2 |
| Logitech: fn 1 to 6 have no parameter about storing; only fn 7 shows and could keep a frame | R |
| To keep a picture, G HUB and NI both have to use another way (0x00D0 and a profile) | M, 2 |

Three independent projects on this model, plus the manufacturer. Limits, said plainly: the comparison of the memory was made once, by cable, on one unit, for fn 1 and fn 7. For fn 5 and 6 the conclusion rests on the document and on G HUB using them for games. Other models and firmware versions: the document only.

**The same for 0x8071 fn 1 with flag `01`:** nothing is stored. In PT the colour was gone after switching the mouse off and on, in two runs and in both modes; this mouse reports that its cluster cannot store; and it is the only value that G HUB sends (M, 4).

## 10. Sleep, wake, crash, change of profile

| Event | What the mouse does | Sure |
|---|---|---|
| 60 s without movement, not claimed | power mode 2, plays the "at rest" record; later off. The factory times are 60 and 300 s; the document counts the second from the first | times: M, 3; the behaviour: M, 1 |
| the same, claimed with `03` | says once "lies still" (0x8071 event 1, byte 0 = 0; may come several times) and **changes nothing**. No second message for "off" | M, 2; the second part S (G515) |
| the same, claimed with `01` (effects only) | dims and lights up again by itself, as one project saw | M, 1; what it shows meanwhile **U** |
| moves again | event 1 with byte 0 not 0, if the news bit 2 was asked for | M, 2 |
| falls asleep | answers nothing; the receiver answers with error 8 | M, 2 |
| wakes from sleep | **its own light** (M, 2), **back in onboard mode** (M, 1). Take the lights again (5.1) | |
| switched off and on | the same; it tells so with 0x1D4B or the receiver's message 0x41 | M, 3 |
| profile changed, or 0x8100 fn 3 | paints its own light; send again after about 0.7 s, and once more after 2 s (values of LH) | M, 1 |
| the program ends without a release | claim and mode stay. The last effect plays on, a frame stands still, the lights do not go off by themselves. Another program finds the lights claimed; switching the mouse off and on heals it | claim: M, 1 (AE); mode: M, 1 (LH); the light: S (G515) |
| whether a claimed mouse still falls asleep after a crash | | **U** |
| does it fall asleep while frames arrive | No: 20 frames per second, or the same frame every 5 s, kept it awake | M, 1 |

## 11. Cost, and other families

| Way | Requests | Computer |
|---|---|---|
| effect of the mouse | 1, and 3 to take the lights | never wakes for it |
| a still colour for each light | 4 | never |
| moving, 15 frames per second | 45 per second | 15 wake-ups per second |

- A frame of 3 requests takes about 24 ms over radio, 9 to 10 ms for each answer (M, 2).
- Logitech asks for few requests, because each one costs battery and a collision costs the mouse one report of its movement (R). **Nobody has measured** either for this mouse (**U**).
- Battery: the maker says about 130 h without lights and 37 h with (R, seen only through shops). G HUB *calculates* about 39 h at most and shows 10 mW for lights in one snapshot (M, 1; a model, no measurement). So the light itself costs far more than how it is controlled (I).

| Family | Difference |
|---|---|
| G502 X, G502 X LIGHTSPEED | no lights at all, though their profiles have the records (S) |
| G502 HERO, G502 LIGHTSPEED, older | **0x8070**: 2 zones, fn 3 with the same 13 bytes, but **byte 12 is 0 = RAM, 1 = RAM and EEPROM, 2 = EEPROM**, the opposite of 0x8071. Claim with fn 8 `01 01`. In onboard mode accepted and not shown. No wave, no frames; G HUB redraws colours. (S, 2) |
| 0x1300 beside 0x8070 | on/off of single small lights (DPI, battery). Not needed (R) |
| G203 LIGHTSYNC | 0x8071 and 0x8081 with 3 lights, has a wave (S) |
| Keyboards with 0x8071 (G515, G915) | effects accepted but *invisible* with claim `01`; need host mode; the G915 can sit in power mode 2 (S, 3) |
| 0x8080 | older keyboards, frames in 64-byte reports. No mouse (R) |
| Razer, SteelSeries and others | other protocols, the same three ideas: effect by the device, frames by the computer, a separate "save" |

## 12. Unknown, and sources

Unknown: colours of the wave (4); which cause of 5.2 it was; frame rate of G HUB's streams (7); whether 0x8071 fn 7 is kept (8); what claim `01` shows at rest, and sleep after a crash (10); battery cost of frames (11).

| | Source, commit | On this model? |
|---|---|---|
| **LH** | github.com/CharlExMachina/LibreHub `a148587`: `docs/G502X-PROTOCOL.md`, `docs/GHUB-INTERNALS.md`; recordings `docs/evidence/g502x/captures/sniff-ghub-*.txt` (effect list: `…agent-start.txt:357-367`; power mode: `…slot-write.txt`, 20:20:44 to 20:34:07); by eye `docs/evidence/g502x/lab/lab*.txt` | yes, G HUB recorded |
| **LB** | github.com/EmilB04/LumaBridge `635fc0e`: `docs/peripherals.md` "G502 X Plus over HID++"; `tools/hidpp-probe/main.cpp:15-31` | yes, G HUB recorded |
| **OR**, **SO** | OpenRGB `04aeccb`, `LogitechHIDPP20Controller.cpp:4297-4333`; Solaar `e7304c4`, `rgb_power.py`, and pull request 3149. Same author for this part: **one** source | yes |
| **NI** | github.com/itsNintu/g502x-onboard-rgb `6732e2b`: `docs/protocol.md`, first section and "Identify the target" | yes, by cable |
| **SK** | github.com/ushineko/sanshoku `ddd9df6`: `specs/030-logitech-g502-lights.md` "Bench and live"; its requests follow OR, its observations are its own | yes |
| **AE** | github.com/michael-systems/AetherControl `397648f`: `src/lighting.hpp`, `DEVICE_CAPABILITIES.md`, README "Troubleshooting" | yes |
| **GL** | github.com/csmarvz/g-lite `7f3c7b7`: `docs/reports/g502xplus-4099-20261205-1415.txt`; `docs/research/stored-effects.md` | yes, read only |
| **OG** | github.com/Slyvan25/OpenGHub `2443a72`: `docs/lighting.md` | yes, and G915, G502 |
| **LT** | github.com/infinitysky/LogitechGDeviceInfo `e19565d`: README "Known behavior" | yes |
| HaloDaemon | github.com/TimP4w/HaloDaemon-plugins `661b441`: `logitech/docs/hidpp2.md` | table only |
| logirgb | github.com/mevdschee/logirgb `210216e`: `research/8071-rgb-effects.md` (claim and visibility table) | G515, G502 HERO |
| Logitech | "x8071 RGB Effects" v4, "x8081 Per-Key Lighting" v0, "x8070" v7, in the public folder linked from Solaar's `docs/hidpp-documentation.txt` | general |
| Solaar issue 3035 | second memory dump of this model, same firmware | yes, read only |
| **PT** | a test of this project: 0x8071 fn 1, fixed red, two runs. Later, in the service: the effects and a colour for each light, both seen | yes |
