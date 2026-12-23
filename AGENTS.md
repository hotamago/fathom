# AGENTS.md: working on Fathom

System monitor for the top bar of **GNOME Shell 50** on Wayland, in two parts:

- `crates/` (Rust): `fathom-core` reads metrics, `fathom` is the D-Bus service and command line.
- `extension/` (TypeScript, runs inside gnome-shell): draws. It never reads a file, a sensor or a process.

`docs/DBUS.md` is the contract between them. `docs/ARCHITECTURE.md` explains why it is built this way.

## Commands

```sh
scripts/check.sh                       # everything CI runs
cargo test --workspace                 # Rust
cargo run -p fathom -- snapshot        # every metric of this machine, no service needed
cd extension && npm ci && npm run ci   # types, unit tests, build into extension/dist
scripts/headless-test.sh               # service and extension in a private headless GNOME Shell
```

## Rules

1. **The shell must never wait.** No synchronous D-Bus, file or subprocess call in `extension/src` (except
   `prefs.ts`, which is a separate process).
2. **Every resource goes through a `Scope`** (`src/core/scope.ts`): signals, timers, actors, cancellables. `disable()`
   leaves nothing behind. GNOME also calls it when the screen locks.
3. **Menus leak unless told not to.** A `PopupMenu` is not a GObject, so the shell never drops its `connectObject`
   links. Disconnect them by hand (see `src/panel/indicator.ts`).
4. **A sensor may hang forever.** Everything that touches hardware is a `Unit` and runs in a lane
   (`fathom-core/src/lanes.rs`). Never read sysfs from the D-Bus side.
5. **Never wake a sleeping card.** Check `power/runtime_status` before any read that goes to a PCI device.
6. **Pure logic lives in `src/lib`** (no `gi://`), with a test in `extension/tests`.
7. **Settings come from `src/lib/settingsSpec.ts`.** Change it, run `npm run gen:schema`, add a row in `prefs.ts`.
8. **Metric ids are stored in user settings.** Do not rename one. Never use hwmon or card numbers in an id.
9. **Contract changes** go into `docs/DBUS.md` in the same commit.
10. TypeScript is compiled 1:1 by `tsc`: relative imports end in `.ts`, no enums, namespaces or parameter properties.
11. Commits: author `hotamago` with the noreply address, no AI attribution.
