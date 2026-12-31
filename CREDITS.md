# Credits

Ratonera's code is its own. What it knows about how mice talk comes in large part from people who worked it out and published it:

- [Solaar](https://github.com/pwr-Solaar/Solaar): Logitech HID++ features and their data.
- [libratbag](https://github.com/libratbag/libratbag): device data for many brands.
- [cvuchener/hidpp](https://github.com/cvuchener/hidpp): Logitech button reporting and stored profiles.
- [OpenLogi](https://github.com/AprilNEA/OpenLogi) and [g502-hub](https://github.com/Ahmedxsaad/g502-hub): measurements on G502 mice.
- [OpenRGB](https://gitlab.com/CalcProgrammer1/OpenRGB): how the lights of Logitech mice are set.
- [LibreHub](https://github.com/CharlExMachina/LibreHub), [LumaBridge](https://github.com/EmilB04/LumaBridge), [g502x-onboard-rgb](https://github.com/itsNintu/g502x-onboard-rgb) and the others in [agents/lights.md](agents/lights.md): what the lights of a G502 X PLUS can do.
- [OpenMouse](https://github.com/OpenMouse-Project/mouse-protocol): the order in which Logitech's own program takes over a mouse.
- The Linux kernel's `hid-logitech` drivers.

No code was taken from any of them.

The window is made with [Slint](https://slint.dev), under its [royalty-free licence](https://github.com/slint-ui/slint/blob/master/LICENSES/LicenseRef-Slint-Royalty-free-2.0.md). It asks for one of two things: its sign in the window, or the badge "Made with Slint" on a public page where the program can be found. We do the second, so **the badge in [README.md](README.md) must stay**; `packaging/check-release.sh` stops a release without it. The pictures of it are Slint's own, unchanged.

The letters in the window are [Noto Sans](https://github.com/notofonts), under the [SIL Open Font License](crates/ui/assets/fonts/OFL.txt).

Each fact names its source where the code uses it. If something here is yours and is missing or wrong, please open an issue.
