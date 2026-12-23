# Fathom

A system monitor for the top bar of GNOME Shell 50 that costs next to nothing and never makes the shell wait.
[Tiếng Việt](README.vi.md)

![The top bar and the menu in the dark and the light style](docs/images/menu.png)

- **What it shows**: processor load and frequency for each core, load, memory, swap and zram, temperatures, fans, voltages,
  power, network, Wi-Fi signal, disks and file systems, battery, graphics cards from NVIDIA, AMD and Intel, uptime.
- **Your choice in the top bar**: pin any value from the menu with a click, put them in order in the settings. Digits have
  equal widths, so nothing moves.
- **A menu to look at, not to search in**: one card for each part of the machine with a short graph; unfold it for the rest.
- **Light**: a small Rust service reads only what is on screen, and nothing while the top bar is hidden or the screen locked.
- **Hard to break**: a sensor that hangs, a card that sleeps, hardware that comes and goes or a dead service cost you one
  value for a moment, not the desktop. A sleeping graphics card is never woken up to be measured.

## Install

Needs GNOME Shell 50 on Wayland. Take the `.deb` from the [releases](https://github.com/hotamago/fathom/releases) or build it
yourself (Rust, Node 22, gettext):

```sh
git clone https://github.com/hotamago/fathom && cd fathom
scripts/install.sh          # for your user, no root
```

Log out and in once, then:

```sh
gnome-extensions disable Vitals@CoreCoding.com   # if you used it
gnome-extensions enable fathom@hotamago.github.io
```

Pinned sensors, position, units and update interval of [Vitals](https://github.com/corecoding/Vitals) are taken over on the
first start. Its own settings stay as they are.

`scripts/uninstall.sh` removes everything except the settings, `--purge` those too.

## Command line

`fathom snapshot` prints every value of this machine, `fathom snapshot gpu fan` only some of them. It does not need the
service, which makes it the quickest way to see what your hardware reports.

## Limits

- Power of the processor (RAPL) can only be read by root on current kernels. Fathom shows it when your system allows it.
- Load of Intel graphics is the share of time in which the card did not rest, not the load of its engines.

## More

[How it works](docs/ARCHITECTURE.md) · [Settings](docs/SETTINGS.md) · [D-Bus interface](docs/DBUS.md) ·
[Working on it](AGENTS.md) · [Changes](CHANGELOG.md)

License: GPL-2.0-or-later.
