# Design: how the program is meant to work

This document describes the intended behaviour of the program, the reasons behind it, and where it
is going. It is the reference that code, tests and reviews are measured against. Sections marked
**(planned)** are not implemented yet.

Project name: *Tilework*.

## 1. Vision

Windows has no real automatic tiling. Snap Layouts and PowerToys FancyZones need manual work for
every window. The COSMIC desktop (Pop!_OS 24.04) shows how pleasant it can be: windows arrange
themselves, you rearrange them with the mouse, and there is no configuration to learn.

The goal is **that experience on Windows, as a small, free, trustworthy program**:

- Open a window and it lands in a sensible place. Close it and the others take its space.
- Rearrange everything by dragging, with a live preview of exactly what will happen.
- No gaps, a thin frame, no "layout language" to learn.
- Switch it on and off in one click, per virtual desktop.
- It never gets in the way: it cannot lose a window, cannot leave Windows in a changed state, and
  stays out of full-screen apps and dialogs.

Non-goals: scripting languages, a status bar, tiling-by-keyboard as the only way to work, replacing
the shell, workspaces that hide windows. The mouse is the primary tool; keyboard shortcuts are an
optional addition.

## 2. Core concepts

**Surface** – one virtual desktop on one monitor. Every surface has its own layout. Surfaces never
influence each other; moving a window to another monitor or desktop moves it to that surface's
layout.

**Zone tree** – the layout of a surface. The tree is made of containers and windows:

- a *container* holds 2–4 zones side by side (horizontal) or stacked (vertical);
- a *zone* is either a window or another container;
- each zone has a weight; zones stay equal until the user resizes one.

Invariants (checked by tests): no container has fewer than 2 or more than 4 zones, a zone is never
empty, the zones always cover the surface completely without gaps or overlaps.

**Work area** – the monitor without the taskbar. Windows are placed so that their *visible* edges
match the zone (the invisible resize borders of Windows 10/11 are compensated).

## 3. Automatic placement

New windows are placed cleanly and predictably according to the confirmed V3 layout progression:

1. The **first two windows** share the work area as two full-length main columns (halves).
2. The **3rd and 4th windows** are split vertically inside these existing columns, creating a balanced 2×2 grid.
3. Only with the **5th window** is a 3rd full-length column automatically created. A 6th window splits that 3rd column vertically, etc.
4. **Manual precedence:** If the user manually creates a column (e.g. by dragging a window to the outer screen edge) or rearranges zones, manual layout decisions take precedence over the automatic default. New windows prioritize filling available slots in open columns before generating additional main columns.
5. If every existing container is full (up to 4 zones per container, bounded nesting depth), automatic placement chooses the slot or leaf that minimizes minimum-size violations. Earlier placement choices also account for minima; a window is never left out of the layout (except full-screen windows, see 8).

Closing or moving a window to another desktop removes it; its neighbours grow into the
space. Restoring it places it like a new window.

## 4. Drag & drop

While a tiled window is dragged, an overlay shows **the complete layout that would result** (all
windows as thin frames, the dragged window filled). The overlay is computed by applying the move to
a copy of the tree, so it is exactly what happens on release.

Drop targets, by cursor position over the window below:

| Cursor on … | Result |
|---|---|
| centre of a window (28–72 %) | swap the two windows |
| edge band of a window | split **that window only** nested on that side; every other window keeps its place |
| outer 36 px of the screen | new full-length zone along that screen edge (takes precedence) |
| empty monitor | the window fills it |
| no valid target / would squeeze a window too small | nothing; the window snaps back |

Nested splits work within already divided zones. The tree maintains a bounded hierarchy (maximum nesting depth ≤ 5, container child limit ≤ 4) to ensure flexible yet stable and manageable layouts.
Dropping onto another monitor inserts the window into that monitor's layout. A centre drop across
monitors inserts below the target (trees cannot swap directly). Both source and destination layouts
are previewed. The outer 36 px are measured from the work-area edge, excluding the taskbar.
Release rechecks the cursor, window edges and target existence before committing the move.

## 5. Resizing

Dragging a window edge moves the **divider** behind it. Dividers belong to zones, not windows:
dragging the edge of one window inside a stack moves the divider for the whole stack. Outer screen
edges have no divider. After a manual resize, sizes are kept (proportionally) when windows are
added or removed; "Make all tiles equal" (tray menu or shortcut) gives every zone its equal share
again.

**Old windows keep their places.** A new, returning or restarted window never reorders the others.
The layout (window handle, process identity and position in the tree) is written to `layout.txt`
next to `config.ini`, so a restart or an update brings every window that still exists back to its
place. A window that was away (for example on a monitor that was unplugged) rejoins where it was.
While windows stay on a monitor, the newest arrangement wins: a taskbar or resolution change never
brings back an order remembered for the earlier work area.

## 6. Minimum sizes

Some apps refuse to get small (Chrome ≈ 502 px wide, Discord ≈ 802×501, ChatGPT ≈ 480×600). The
program does not fight them:

- Every zone has a global floor (default 260×160 px, configurable) so that part of the title bar
  always stays grabbable.
- Placement requests are asynchronous and skip hung and minimized windows. A displaced window is
  placed again with bounded retries and backoff. A larger result is considered a possible refusal
  only when its top-left corner matches the target within one pixel. An explicit replacement must
  yield the same larger size, followed by stable observations on separate polls after settling.
  Learned minima are capped at the monitor work area and forgotten when the window disappears.
- Sizes adapt first. If minima still do not fit, only the window that was added last may be moved;
  if the minima fit without it, it floats instead. Older windows are never reordered.
- The zone floor is given at 96 DPI and grows with the monitor's scale.

Physical limit: Windows does not let an app go below its own minimum; no tiling program can change
that. Rearranging (for example moving Discord into a column where its width hurts less) is the way
out.

## 7. Virtual desktops and monitors

- Each surface is tiled independently; the layout of a desktop you left is kept and verified when
  you come back.
- Tiling is switched **per virtual desktop** (tray icon click, `Win + Y`, tray menu). Desktops
  with tiling on and off can coexist. Paused trees preserve their manual weights for the process
  lifetime; enabling reconciles windows that have since closed or moved.
- Desktop identity uses the most common confirmed visible-window ID when at least two windows
  support it. Foreground evidence breaks ties between equally supported IDs. With sparse evidence,
  the shell's current desktop registry value takes precedence; a confirmed sole foreground window
  can serve as a last fallback. Results are cached briefly and invalidated on foreground or
  desktop-switch events. The shell value is undocumented and may change. When identity is unknown,
  placement and hover focus pause and Tilework restores any Snap change it owns.
- A desktop switch or disabling tiling cancels any active drag. Display/work-area notifications
  rebuild surface monitor keys from live windows and trigger a full reconcile.
- Windows that Windows itself hides (cloaked, ghost UWP frames on the shown desktop) are ignored.

## 8. Things the program leaves alone

- **Excluded programs** (`excluded_programs`, chosen in the tray menu or the settings window, never the Store app host
  `ApplicationFrameHost.exe`, which would stand for every Store app). Their
  windows are released at once, keep a sensible size and position, and are tiled again as soon as
  the program is removed from the list. Single windows can be floated with a shortcut.

  Known limit: **Open now** in the settings window can miss a minimized Store app. While minimized,
  its window can no longer be traced to the app's own process, only to that host; typing the file
  name, or restoring the app first, works.
- **Maximized and full-screen windows** already tiled keep their reserved tile and are left alone until restored, including across minimize/restore. Neighbours keep their positions. A newly adopted maximized window is restored into its tile; genuinely full-screen untracked windows are not adopted. Full-screen detection requires monitor coverage and a style without the normal caption. A normal maximized window on a monitor without a visible taskbar is adopted and restored. A tile matching the whole monitor is still a tile.
- Dialogs, tool windows, pop-ups, menus, tooltips, the taskbar and the desktop.
- Windows of elevated (administrator) programs, unless Tilework itself runs as administrator (section 11). A standard instance cannot move them, so it skips them.
- Minimized tracked windows keep their reserved tiles while they remain top-level windows; this preserves manual layouts across Win+D.

## 9. Windows' own snapping

Windows Snap fights with any tiling program (dragging to a screen edge triggers it). While tiling
is on for the shown desktop, the program switches Snap off through `SystemParametersInfo`
(`SPI_SETWINARRANGING`) **for the running session only** (nothing is written to the registry), and
restores the previous state on exit and on desktops where tiling is off. `--restore-snap` restores
it manually (enabling Snap and removing the recovery marker). Before disabling Snap, the original
state is read when ownership is taken and flushed to `%LOCALAPPDATA%\Tilework\snap-off.flag` as `1` or `0`. Normal shutdown,
a Rust panic, console control events and session end attempt restoration. A successful restoration
removes the marker; a failed one retains it. On the next managed startup, an existing marker is
recovered before changing Snap again. A forced process kill may leave Snap off until that recovery,
manual restoration or sign-in. Without a usable marker path, Snap is left unchanged.

## 10. Focus follows mouse

The tiled window under the cursor receives the keyboard focus after the cursor has rested on it for
a delay (default 300 ms, configurable, can be turned off). It is deliberately conservative: it only
acts when the focused window is one of ours or the desktop, never while a mouse button is held,
during drags, while menus (including foreground-thread popups), the Start menu, dialogs or any
other unmanaged window have the focus, or while the foreground window is full screen or maximized.
All five common mouse buttons suppress hover focus. A harmless zero-movement input precedes the
foreground request without joining input queues. Windows can still decline it; a failure is not
retried until the cursor moves to another window.

## 10a. Focus border accent overlay

Windows 10/11 apps (especially borderless, Electron, Terminal, and modern custom-rendered windows) frequently ignore DWM window border attributes. Tilework uses a layered, click-through overlay window (`TileworkFocusBorder`) to draw an accent around the focused tiled window. Its width is the setting `border_width` (1 to 10 px, default 2), changed on the General page of the settings window and applied at once. Eligibility follows the current foreground window and current desktop. Minimized, maximized, fullscreen and untracked windows clear the overlay.

The frame follows the focused window's own location, hide and cloak events (hooked for that window's
process only, to keep the event volume low), so it moves with asynchronous placements and disappears
at once on minimize, maximize, close or cloak instead of on the next poll. Both overlays remember what
they show: an unchanged drag preview or frame costs no window-manager call, a hide of a hidden overlay
is free, and only a new target re-asserts the topmost position. Painting uses the DC's stock brush,
so no GDI object is created per paint. A display change makes the next update unconditional.

## 10b. Keyboard shortcuts

| Action | Default |
|---|---|
| Turn tiling on or off for the desktop | `Win+Y` |
| Float or tile the current window | `Ctrl+Alt+Win+F` |
| Make all tiles equal | `Ctrl+Alt+Win+E` |
| Go to the window left, right, above, below | `Ctrl+Alt+Win+arrow` |
| Swap with the window in that direction | `Ctrl+Shift+Win+arrow` |

All of them work across monitors and can be changed, cleared or reset. They are registered with
`RegisterHotKey`; a refused or doubled combination is shown in the settings window and announced,
never dropped silently. While the window waits for new keys, the shortcuts are released and a
low-level keyboard hook reads the combination.

## 11. Architecture

```
main.rs      DPI awareness, single instance, CLI and diagnostics
setup.rs     per-user sign-in entry and stable-release checks against the fixed GitHub repository
update.rs    one-click install: download, SHA-256 check, hand-off to the installer
packaging/   per-user Inno Setup installer, Start Menu shortcut and uninstall registration
config.rs    key=value settings file (%LOCALAPPDATA%\<name>\config.ini), tolerant parser
tree.rs      pure logic, no Windows calls: zone tree, placement policy (V3 progression), drop zones,
             nested splitting, bounded depth, minimum-aware layout, previews
hotkeys.rs   shortcut actions, key combinations and the capture logic
platform.rs  thin Windows layer: window/monitor/virtual-desktop queries, placement, Snap control
app.rs       event loop: WinEvent hooks -> debounced reconcile -> apply; drag preview overlay;
             focus border accent overlay; tray menu; shortcuts; focus follows mouse
app/         commands.rs (exceptions, floating, equalise, keyboard moves, applying settings),
             memory.rs (remembered layouts), settings_ui.rs (settings window),
             welcome.rs (first-run and what's-new window), ui.rs (shared controls, light/dark)
```

Key design decisions:

- **Reconcile instead of event bookkeeping.** Window events only schedule a short, debounced
  reconcile. It compares the windows that really exist with the trees and fixes the difference. A
  missed event is healed by a 1.5 s safety poll.
- **Logic is pure.** Everything that decides where windows go lives in `tree.rs` without Windows
  dependencies; the previews are computed with exactly the same code as real moves.
- **Fail safe.** The program only ever moves and resizes windows; it never closes, hides or
  changes them. Settings it changes (Snap, window border colour) are session-only or restored.
- **Updates.** Release discovery uses HTTPS and validates the version and expected installer metadata. A background thread checks once per 24 h (state in `update-state.ini`; opt out with `check_updates=false`) and announces a new version with a tray balloon and menu item, at most once a day per version. One-click install (`src/update.rs`) fetches only `https://github.com/Jas0nOW/Tilework/releases/download/<vX.Y.Z>/` files with System32 `curl.exe` (HTTPS-only, size and time limits) into a fresh `%LOCALAPPDATA%\Tilework\updates\<attempt>` folder, hashes the installer with Windows CNG and compares it with `SHA256SUMS.txt`. Only then does Tilework quit through its normal shutdown (Snap restored, mutex released) and `main` starts the installer with `/SILENT /RelaunchTilework=1`; `Tilework.iss` relaunches the new exe. The checksum comes from the same release, so it guards against corruption and a tampered download path, not a compromised release (binaries are unsigned). Portable copies open the release page. An elevated Tilework keeps checking but never starts the installer (the per-user installer rejects an administrator running it by hand; silent runs are allowed for package managers and never start Tilework) or a browser; its notification, menu item and dialog show the release address and ask the user to start Tilework without administrator rights.
- **Dependencies.** The official `windows` bindings provide Windows APIs, and `serde_json` parses release metadata.

The tray icon is re-added after Explorer restarts. A named process mutex prevents a second manager in the same session. Tilework runs with the rights it was started with. A standard-user instance skips windows of elevated processes (UIPI blocks moving them); an elevated instance manages them. A standard instance that finds an elevated instance's mutex (access denied) treats it as already running. An elevated instance grants everyone in the session only SYNCHRONIZE access to its mutex, so the per-user installer and uninstaller still detect it. An elevated instance never launches the browser; it shows the address instead. The tray item "Restart as administrator" starts an elevated copy with the internal `--replace` flag, which waits up to 10 s for the old instance to release the mutex; the old instance exits only after the UAC prompt was accepted.

Diagnostics: a log at `%LOCALAPPDATA%\<name>\tilework.log` records adds, removals, drops,
learned minimum sizes and desktop switches. The log is capped at 1 MB with one rotated backup.
Timestamps include the UTC date. Window titles are omitted by default; `verbose_log=true` enables
sanitized titles limited to 40 characters. `--dump` prints the layout the program would apply,
without touching any window; `--filter TEXT` limits management to matching windows for safe tests.

## 12. Settings

Settings are changed in the settings window (tray menu **Settings...**, pages General, Not tiled,
Shortcuts and About) and apply at once. The tray menu holds only actions: tiling on/off, the actions
for the current window and layout, an available update, Settings, Help and shortcuts, About, restart
as administrator and Exit.

Returning to the settings or welcome window puts the keyboard focus back where it was (else on the
tabs or **Got it**) and shows the current **Start with Windows** state; typed numbers are kept. The
two program lists select nothing on their own: a chosen program stays chosen when a list changes,
and without a choice the button next to it is off.

**Introduction.** `intro_seen` in `config.ini` records which introduction was shown. A newly created
file carries `intro_seen=0` (welcome); a file without the line comes from an older version and gets
"What's new" once. The key is written when the window is shown, is not a setting and survives
"Reset all settings". `--filter` test runs show nothing.

**Look.** Both windows follow Windows' app light/dark mode (high contrast keeps the user's colours)
and switch while open. The tray popup menu stays native. When tiling is off on the shown desktop the
tray icon is grey and struck through and the tooltip says so.

**About.** An elevated instance opens no page or folder; it shows the address.
 Every change rereads the file and atomically updates only the selected keys, preserving unknown lines, comments and other manual edits. Edits made by hand apply when the window is opened or Tilework restarts. Read errors use defaults without replacing the unreadable file. If `LOCALAPPDATA` is unavailable, config writes and logging are disabled.

Keys in `config.ini`:

| Key | Default | Meaning |
|---|---|---|
| `verbose_log` | `false` | include sanitized window titles in the log |
| `focus_follows_mouse` | `true` | focus the window under the cursor |
| `focus_delay_ms` | `300` | how long the cursor must rest (50–5000) |
| `min_zone_width` / `min_zone_height` | `260` / `160` | smallest zone |
| `check_updates` | `true` | check GitHub once a day for a newer stable release |
| `border_width` | `2` | width of the frame around the focused window (1–10) |
| `excluded_programs` | empty | program file names that are never tiled, separated by `|` |
| `hotkey_toggle_tiling`, `hotkey_toggle_float`, `hotkey_equalise`, `hotkey_focus_left` … `hotkey_swap_down` | see 10b | a combination such as `Ctrl+Alt+Win+F`, or `none` |

## 13. Browser simulation and release verification

The [V3 browser demo](demo/index.html) exercises the layout and drop rules on one simulated monitor. The browser controls represent window transitions using local state. Native window sizing, handles, focus, accessibility permissions, mixed-DPI monitors, Explorer and the installer are covered by separate Windows checks.

The [release matrix](RELEASE.md) lists the current verification evidence. The `Win` test interface drives the same reconcile, drag and placement logic with simulated delayed moves, DPI changes, foreground changes, minimize and restore. Native behavior can differ where Windows or the target app declines a requested placement or focus change.

Per-monitor layouts use Windows monitor handles and monitor work areas. After a successful cross-monitor drop Tilework briefly allows queued positioning to complete before reconciling against the observed monitor. Learned physical window minima are invalidated when DPI changes. Resizing a divider uses the displayed layout and preserves the stored share of minimized siblings.

Virtual desktop detection uses visible window evidence and Explorer's registry fallback. With one visible app and no usable shell information, a confirmed foreground desktop can supply the result. A sole pinned window is ambiguous on systems without shell information. An empty desktop with no usable shell identity pauses until Tilework can identify it.

Tilework uses per-user storage. It runs elevated or not under the same user profile, so files an elevated instance creates inherit the profile's ACL and stay editable by the standard user. Sign-in autostart is a per-user Run entry and always starts without elevation. The previous development build requires manual removal of its elevated scheduled task before migration.
