# How Fathom works

Two parts, one contract ([DBUS.md](DBUS.md)):

- **The service** (`crates/`, Rust) reads everything: `/proc`, `/sys`, and NVIDIA's own library when it is installed. D-Bus
  starts it on demand, systemd restarts it when it crashes or hangs, and it leaves when nobody has listened for two minutes.
- **The extension** (`extension/`, TypeScript) runs inside gnome-shell and only draws. It never opens a file or starts a
  program, so a slow sensor cannot delay a frame.

## From sensor to screen

1. The extension tells the service which metrics it shows and how often (`Subscribe`).
2. The service reads the files behind exactly those metrics, once per tick, and sends one signal with all numbers to that
   client only.
3. The extension writes a text only when it differs from the one on screen. Digits have equal widths and every value has
   room for its longest text, so the top bar neither moves nor lays itself out again.

Opening the menu subscribes to the headlines, unfolding a card adds its rows, closing the menu drops both. The content of
the menu exists only while it is open. The service remembers ten minutes of what it read, so the graphs are not empty.

Nothing is read while the top bar cannot be seen: fullscreen window, locked or blank screen.

## Units and lanes

Each source of numbers is a `Unit`: the processor, one sensor chip, one disk, one graphics card. A unit is found by a scan
every five seconds, keeps its files open and reports `Gone` when its hardware disappears.

A read in sysfs can block for as long as a driver likes. Units therefore run on a separate thread, the *fast lane*. One that
exceeds its patience gets a thread of its own and its metrics have no value until it has answered quickly three times. The
others go on without it, on a new fast lane. `Slow` on D-Bus and `fathom snapshot` name such units.

## Names that last

A metric id is stored in the settings, so it must mean the same thing after a reboot. It never contains `hwmon3`, `card1` or
`nvme0`: sensor chips are named by driver and, when there are several, by PCI slot or I²C address; disks by model and a hash
of the serial number; graphics cards by PCI slot.

## Graphics cards

- Before every read of a PCI device the service looks at `power/runtime_status`. A sleeping card stays asleep, and the menu
  says so. An idle card that may sleep is asked less and less often, because asking would keep it awake.
- **NVIDIA**: NVML, loaded at run time. Without the driver the card shows whether it is powered, nothing more.
- **AMD**: `amdgpu` in sysfs.
- **Intel**: `i915` and `xe` in sysfs. The load is the time that the card did not rest (RC6), because the exact counters need
  root.

## When something goes wrong

| What | What happens |
|---|---|
| Sensor hangs | Its values show `–`, everything else goes on; it is tried again after 10 s, then less often |
| Hardware removed or added | Noticed within five seconds; a pinned value shows `–` until its hardware is back |
| Service crashes or is killed | D-Bus or systemd starts it again, the extension subscribes anew |
| Service hangs | Values turn to `–` when frames stop coming; the watchdog restarts it after 30 s |
| Service not installed | The menu says so, the extension asks again every 30 s |
| Screen locks | GNOME stops the extension, which unsubscribes |
| Machine slept | Time asleep does not count, so speeds go on without a spike |
| Several sessions | Each has its own service |

## No leaks

GNOME disables extensions at every screen lock, so anything left behind adds up.

- Signals, timers and actors belong to a `Scope` that releases them in `disable()`.
- The panel links itself to every indicator's menu with `connectObject()` and never undoes that, which keeps the menu alive.
  `panel/indicator.ts` cuts that link. The menu uses plain widgets, because `PopupSubMenu` and `PopupMenuSection` have the
  same problem.
- Replies that arrive after `disable()` are dropped.
