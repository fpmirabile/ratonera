# Ratonera

A simple, lightweight app to manage your mouse on Linux.

[![Tests](https://github.com/fpmirabile/ratonera/actions/workflows/ci.yml/badge.svg)](https://github.com/fpmirabile/ratonera/actions/workflows/ci.yml) ![Version: preview](https://img.shields.io/badge/version-PREVIEW-orange) [![Licence: MIT](https://img.shields.io/badge/licence-MIT-blue)](LICENSE)

![The button Forward gets the action Copy, the DPI is dragged from 1200 to 2000, and the profile Factorio, chosen from a menu, brings its own buttons and DPI](docs/images/ratonera.gif)

<details>
<summary><b>More pictures:</b> macros, lighting, touchpad</summary>

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/macros-dark.png"><img src="docs/images/macros-light.png" alt="The page Macros: two macros, and the keys of one of them with the wait between them. It plays once, while held, on and off, or a number of times, and a button of the mouse plays it"></picture>

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/lighting-dark.png"><img src="docs/images/lighting-light.png" alt="The page Lighting: a list of effects, colors to choose from, and the eight lights on the drawing of the mouse, each with a color of its own"></picture>

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/touchpad-dark.png"><img src="docs/images/touchpad-light.png" alt="The page Touchpad: pointer speed, scroll speed, Mac-style touchpad, and a switch for each setting"></picture>

</details>

Works with any mouse, and does more with some: see [mice and desktops](docs/compatibility.md).

## Install

Pick your system, copy, paste.

<!-- x-release-please-start-version -->

### Arch, Manjaro, EndeavourOS

```sh
curl -LO https://github.com/fpmirabile/ratonera/releases/download/v0.6.0/ratonera-x86_64.pkg.tar.zst
sudo pacman -U ratonera-x86_64.pkg.tar.zst
```

### Debian, Ubuntu, Mint, Pop!_OS

```sh
curl -LO https://github.com/fpmirabile/ratonera/releases/download/v0.6.0/ratonera-amd64.deb
sudo apt install ./ratonera-amd64.deb
```

### Fedora

```sh
sudo dnf install https://github.com/fpmirabile/ratonera/releases/download/v0.6.0/ratonera-x86_64.rpm
```

### openSUSE

```sh
sudo zypper install --allow-unsigned-rpm https://github.com/fpmirabile/ratonera/releases/download/v0.6.0/ratonera-x86_64.rpm
```

### Any other Linux with systemd

```sh
curl -L https://github.com/fpmirabile/ratonera/releases/download/v0.6.0/ratonera-x86_64.tar.gz | tar xz
sudo ./ratonera/install.sh
```

<!-- x-release-please-end -->

On an ARM computer, take the file with `aarch64` or `arm64` in its name from the [releases](https://github.com/fpmirabile/ratonera/releases).

**To update**, run the same commands again. Ratonera does not look for new versions: to hear of them, choose Watch, Custom, Releases on GitHub.

What it allows other programs on your computer to do: [SECURITY.md](SECURITY.md).

Then run `ratonera`, or look for **Ratonera** in your applications menu. Click a button of your mouse and choose what it does. That's it.

## Development

You need git, a C compiler such as gcc, [Rust](https://rustup.rs) 1.95 or newer, and `dbus-daemon` for the tests.

```sh
git clone https://github.com/fpmirabile/ratonera
cd ratonera
cargo test --workspace --locked   # on simulated mice, yours is not touched
```

To install what you have built:

```sh
cargo build --release --locked -p ratonera-cli --features real-mice
cargo build --profile window --locked -p ratonera-ui
sudo ./packaging/install.sh
```

- [Add your mouse](CONTRIBUTING.md#add-your-mouse): press its buttons and name them.
- [CONTRIBUTING.md](CONTRIBUTING.md): where to begin, for every kind of help.

## Licence

[MIT](LICENSE). [CREDITS.md](CREDITS.md) names the projects whose knowledge made this possible.

The window is made with Slint:

<a href="https://slint.dev">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/made-with-slint-dark.svg">
    <img src="docs/images/made-with-slint-light.svg" alt="Made with Slint" height="64">
  </picture>
</a>

Ratonera is not affiliated with Logitech or any other manufacturer. Their names only say which mice work.
