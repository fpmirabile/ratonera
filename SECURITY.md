# Security

> ## We never ask for your password
> Only your system does, to install, update or remove Ratonera. The one other case: Linux does not let it use your mouse, and you press "Allow". **Asked at any other time? It is not us: do not type it.**

> ## We collect nothing
> No account, no statistics, no connection to the internet. Your settings stay in a file on your computer.

## Report a problem

[Report it privately on GitHub](https://github.com/fpmirabile/ratonera/security/advisories/new), not in a public issue. Do the same for personal information or tokens.

Only the latest release gets fixes. To check a file that you have downloaded: `gh attestation verify <file> --repo fpmirabile/ratonera`

## What it can do on your computer

Ratonera never runs as root. Installing it adds one rule, which gives you, and so every program that you run, access to:

| Access | Needed to | So any program that you run, such as a browser or a game, can |
|---|---|---|
| `/dev/uinput` | Press keys for a button | Simulate typing and clicking |
| Mouse events | Change the buttons of any mouse | Read movement and clicks, and the keys of a mouse that has some |
| Logitech mice in [this list](docs/compatibility.md) (`hidraw`) | Set DPI, lights and buttons, read the battery | Do the same with that mouse. What you type on a keyboard stays closed |

Other users of the computer get nothing. If you have Solaar, its own rule opens more: all Logitech devices, keyboards too.

## What it reads

It sends none of this anywhere, and keeps only what you set or record yourself.

- **Your mouse:** movement and buttons, to do what you have set.
- **Your keyboard:** never in the background. Only what you type into its window, such as a macro that you record. For the key for second actions, your desktop tells it when that one key is pressed. A mouse that Linux takes for a whole keyboard is left out, unless its device file says that it is a mouse or you allow it yourself.
- **The app in front:** which program it is, to switch the profile. The title of its window is never kept or passed on. To recognise a game, also the command that started it.

## What to watch out for

- **Settings from somebody else** can start programs and type anything. Treat them like a program from a stranger. Before loading, Ratonera says how many buttons start programs and whether there are macros.
- **Settings that you share** have no serial number and no path of your home folder, but they do have the text of your macros. Read them first.
- **Your other programs** can change Ratonera's settings, as they can change any file of yours.
