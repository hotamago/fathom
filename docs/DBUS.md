# D-Bus contract

The extension and the command line talk to the service through this interface
only. Change this file and the code together. An incompatible change gets a new
interface name (`Fathom2`).

| | |
|---|---|
| Bus | session |
| Name | `io.github.hotamago.Fathom` (activatable, started by systemd) |
| Object | `/io/github/hotamago/Fathom` |
| Interface | `io.github.hotamago.Fathom1` |

## Metrics

A metric is a number with a stable id such as `cpu.usage` or `temp.nct6798.systin`. The id does not depend on the
order in which the kernel found the hardware, so it can be stored in settings. `docs/METRICS.md` lists the ids.
A value that is not available right now (sensor failed, card asleep, device unplugged) is NaN.

- `GetCatalog() → (u generation, a(ssssssddd) metrics, a{ss} info)`
  - Metric: id, group, kind, label, device, source, maximum, warning, critical. The last three are NaN when unknown.
    When critical is lower than warning, low values are the bad ones, as with the charge of a battery.
  - `group`: `cpu`, `memory`, `gpu`, `network`, `storage`, `temperature`, `fan`, `voltage`, `power`, `battery`,
    `system`.
  - `kind` is the unit of the value: `percent` (0 to 100), `bytes`, `rate` (bytes per second), `celsius`, `rpm`,
    `volt`, `ampere`, `watt`, `watt-hour`, `hertz`, `seconds`, `load`, `ratio`, `count`, `battery-state`,
    `dbm`.
  - `source` is where the value comes from, for people (`nct6798 fan1`).
  - `info` has fixed texts by key, such as `cpu.model` or `system.kernel`.
- `CatalogChanged(u generation)` (signal, only to subscribers): hardware came or went. Ask again when needed.

`battery-state`: 0 unknown, 1 charging, 2 discharging, 3 not charging, 4 full.

## Subscribing

Nothing is measured while nobody is subscribed. Only what a subscriber asked for is read.

- `Subscribe(as metrics, u interval_ms) → (u serial)`
  - One subscription per bus connection. Calling it again replaces the earlier one.
  - `interval_ms` is clamped to 250 – 60000. Unknown ids are accepted and stay NaN until the hardware appears.
  - The first frame comes at once, and a second one shortly after when rates need two readings.
  - The subscription ends with `Unsubscribe()` or when the caller leaves the bus.
- `Frame(u serial, ad values)` (signal, only to the subscriber): `values[i]` belongs to `metrics[i]` of the
  `Subscribe` call that returned `serial`. Frames of an older subscription can still be on their way; drop them.
- `GetHistory(as metrics, u step_ms, u count) → (a{sad} series)`: the last `count` values, `step_ms` apart, oldest
  first, NaN where nothing was measured. A few headline metrics (processor, memory, network, disk) are always
  recorded while there is a subscriber; others only while somebody is subscribed to them.

## Properties

- `Version` s
- `Slow` as: sources that did not answer in time and are being left alone.

## Lifetime

The service leaves the bus two minutes after the last subscriber is gone. The next call starts it again.
