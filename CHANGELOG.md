# Changelog

## 0.5.2 (beta)

- Fix Tilework not starting on a Windows without the Microsoft Visual C++ runtime ("VCRUNTIME140.dll was not found"). The runtime is now built into the program.

## 0.5.1 (beta)

- Fix silent installation from an administrator process, for example by package managers such as winget. Setup still refuses to be run by hand as administrator, and never starts Tilework with administrator rights.

## 0.5.0 (beta)

- One settings window (tray menu **Settings...**) replaces "Open settings file": general settings, programs that are not tiled, keyboard shortcuts and an About page, applied without a restart, in light or dark mode like Windows.
- Keep programs out of the tiles (**Don't tile <program>**, or pick them from the open programs) and float single windows with a shortcut.
- **Make all tiles equal** in the tray menu and as a shortcut.
- Move the focus and swap windows with the keyboard, also across monitors. Every shortcut can be changed; combinations that do not work are shown.
- A welcome window on the first start; after an update a short "What's new" appears once. Both are in the tray menu under **Help and shortcuts...**.
- The tray icon is grey and struck through while tiling is off on the current desktop. The tray menu is shorter; the other options moved into the settings window.
- Fix windows changing places when a new window opens or after a restart or update. Older windows keep their positions and the layout is remembered. The first update to 0.5.0 can still reorder windows once, because older versions saved no layout.
- Better handling of several monitors: tile size limit and frame width follow each monitor's scale, and windows return to their places after a monitor is plugged in again.

## 0.4.2 (beta)

- The frame around the focused window is 2 px instead of 3 px and adjustable: tray menu **Window border** (1, 2, 3, 4 or 6 px) or `border_width` in `config.ini`.

## 0.4.1 (beta)

- Retry update downloads and release checks when GitHub briefly answers with a server error, which happens right after a release is published.
- Remove downloaded update installers on the next start instead of keeping them until the next update.

## 0.4.0 (beta)

- Give the program, its Start menu shortcut and the installer a Tilework icon.
- Check for updates automatically (about a minute after start, then at most once a day; tray toggle **Check for updates automatically**, `check_updates` in `config.ini`, default on). New releases are announced once a day per version by a tray notification and an **Install update** menu item.
- One-click update: download the official installer, verify its SHA-256 against the release's `SHA256SUMS.txt`, then close Tilework, run the per-user installer and restart the new version. Portable copies open the release page instead.
- Allow starting Tilework with administrator rights. An elevated Tilework also tiles elevated windows; a normal one keeps leaving them alone.
- Add **Restart as administrator** to the tray menu, show "Running as administrator" and an "(Administrator)" tooltip suffix when elevated.
- Treat a Tilework instance with other elevation as already running instead of logging an error.
- Re-check cached window elevation after 30 seconds so reused process ids are not misclassified.
- Make the drag preview and focus frame cheaper and steadier: unchanged previews cost no window calls, paints allocate no GDI objects, and the focus frame follows its window immediately and hides on minimize, close or cloak.
- Fix drops onto a monitor whose tiles are all minimized, the focus frame staying hidden after a drag without a drop, and a UTF-8 byte order mark hiding the first setting in `config.ini`.
- Harden against failed window creation, an unreadable monitor work area during display changes, a partially written Snap recovery marker, Explorer timing out when the tray icon is added at sign-in, and lost virtual desktop information after Explorer restarts.
- Let the installer detect a running elevated Tilework, accept tray clicks in an elevated Tilework, and never open the browser elevated.

## 0.3.0 (beta)

- Prepare the V3 tiling layout and focus frame for a standalone per-user Windows installer and portable distribution.
- Replace the elevated scheduled logon task with opt-in standard-user sign-in. Earlier development builds require manual migration.
- Replace executable self-replacement with stable-release discovery and a link to the official release page.
- Fix focus frames on stale foreground events and fullscreen transitions, delayed cross-monitor placement, stale learned minimum sizes after DPI changes, and divider resizing when windows in the same container are minimized.
- Leave windows of elevated (administrator) programs alone instead of retrying blocked placements.
- Improve desktop detection with one visible application when shell information is unavailable.
- Add the interactive V3 browser simulation, screenshots, and the release verification matrix.

## 0.1.0

- Initial tagged development version of Tilework's automatic tiling and drag preview.
