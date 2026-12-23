# T03: settings window

Write `extension/src/prefs.ts` (it is a stub now). You may create nothing else and change nothing else.

## Read first
- `AGENTS.md` (rules 1, 6, 7, 10), `extension/src/lib/settingsSpec.ts` (every key, type, choices), `extension/src/core/settings.ts`,
  `extension/src/lib/metrics.ts` (`Catalog`, `search`), `extension/src/lib/labels.ts` (`translate`), `docs/DBUS.md` (`GetCatalog`).
- Style to follow: `../harbor-dock/src/prefs.ts` (GTK 4 / libadwaita from GJS, TypeScript). Read only, never edit that repository.

## What it must do
`export default class FathomPreferences extends ExtensionPreferences` with `override async fillPreferencesWindow(window: Adw.PreferencesWindow)`.
Runs in its own process, so synchronous GSettings use is fine, D-Bus calls are still asynchronous.
Pages (`Adw.PreferencesPage` with an icon each):
1. **Top bar** (`view-continuous-symbolic`)
   - Group "Shown metrics": one `Adw.ActionRow` for each id in `pinned`, in order. Title = translated device + label, subtitle = id.
     Suffix: flat icon buttons up, down, remove (`go-up-symbolic`, `go-down-symbolic`, `user-trash-symbolic`), with tooltips; first row cannot go up,
     last cannot go down. An id that is not in the catalog stays in the list with subtitle "Not on this machine at the moment".
     Last row or header suffix: button "Add…" that opens an `Adw.Dialog` with a `Gtk.SearchEntry` and a list of all metrics not pinned yet
     (use `search()`; show at most 200), a click adds the metric and closes the dialog.
   - Group "Place": `panel-box` (combo: Left, Center, Right), `panel-index` (spin).
   - Group "Look": `show-icons`, `fixed-width`, `highlight` (switches), `panel-interval` (spin, seconds).
2. **Menu** (`view-list-symbolic`): group "Cards": one row for each of `CARDS`, shown ones first in their order, with a switch (shown or not) and
   up/down buttons, writing `cards`; group "Behavior": `menu-interval`, `hide-inactive`, `monitor-app` (`Adw.EntryRow`, apply button).
3. **Units** (`preferences-desktop-locale-symbolic`): combos for `temperature-unit`, `network-unit`, `size-unit`; switch `extra-digit`.
4. **About** (`help-about-symbolic`): service state (version from the D-Bus property `Version`, or "Not installed" / "Does not answer"), button "Take
   over settings of Vitals again" that sets `vitals-imported` to false and resets `pinned` (the extension does the rest), link to
   https://github.com/hotamago/fathom, switch `debug-logging`.

Details
- One small helper for each kind of row, no repetition. Switches and spins use `gsettings.bind(...)`; combos and lists react to `changed::<key>`
  so that changes made elsewhere show up. Disconnect those handlers on the window's `close-request`.
- Spin limits come from `SETTINGS[key].min/max`.
- All visible texts through `_()` imported from `resource:///org/gnome/Shell/Extensions/js/extensions/prefs.js`; metric names through `translate(text, _)`.
- `GetCatalog` with `Gio.DBus.session.call`, timeout 8000 ms; when it fails the window still works, only names of metrics are missing (show the id)
  and "Add…" shows a sentence that the service is not running.
- Every row, button and entry can be reached with the keyboard; icon buttons have `tooltip_text`.
- TypeScript is strict, relative imports end in `.ts`, no enums, no parameter properties. Lines up to 130 characters, 4 spaces, single quotes.
- No comments that repeat the code.

Do not run commands. When finished, append a section `## Report` here: what is done, what you are not sure about.
