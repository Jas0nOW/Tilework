# Changelog

## Unreleased

- Fix **Not tiled**: after the list of open programs changed, **Don't tile it** could act on a different program than the one chosen.
- Fix the welcome window ignoring the keyboard after switching away and back.
- Fix **Start with Windows** in the settings window not following a change made in the welcome window.
- A welcome window on the first start (dragging, shortcuts, start with Windows); after an update a short "What's new" appears once. Both are in the tray menu under **Help and shortcuts...**.
- The settings and welcome windows follow the light or dark mode of Windows.
- The tray icon is grey and struck through while tiling is off on the current desktop.
- **Not tiled** offers the programs that are open right now; typing a file name still works.
- New **About** page: version, update check, links to the project, releases and problem reports, and the log folder.
- Shorter tray menu. Focus on hover, window border, start with Windows, the automatic update check and the list of excluded programs are now changed in the settings window.
- Fix releasing a window (float or "don't tile") doing nothing visible after a restart, a window that had no room never returning, excluding one Store app excluding all of them, hand edits of the excluded programs being overwritten, names with a dot such as `Microsoft.Photos` never matching, the tray menu acting on a window of another virtual desktop, and an older order coming back after a taskbar or resolution change.
- One settings window (tray menu **Settings...**) replaces "Open settings file": general settings, programs that are not tiled and keyboard shortcuts, applied without a restart.
- Keep programs out of the tiles (**Don't tile <program>** in the tray menu) and float single windows with a shortcut.
- **Make all tiles equal** in the tray menu and as a shortcut.
- Move the focus and swap windows with the keyboard, also across monitors. Every shortcut can be changed; combinations that do not work are shown.
- Fix windows changing places when a new window opens or after a restart or update. Older windows keep their positions; the layout is remembered.
- Better handling of several monitors: tile floor and frame width follow the monitor's scale, and windows return to their places after a monitor is plugged in again.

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
