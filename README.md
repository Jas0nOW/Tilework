# Tilework

[![Windows CI](https://github.com/Jas0nOW/Tilework/actions/workflows/ci.yml/badge.svg)](https://github.com/Jas0nOW/Tilework/actions/workflows/ci.yml) [![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

Tilework automatically arranges Windows apps into tiles. Drag by the title bar to swap two windows, split one tile, or make a zone along a screen edge. The preview shows the resulting layout before you release.

![Browser simulation of Tilework (not the real app): five windows arrange themselves, then one is dragged and the drop preview appears](docs/demo/tilework.gif)

> **0.5.1 beta.** See the [release verification matrix](docs/RELEASE.md) for tested behavior and open Windows checks.

## Try the interactive V3 demo

Open [the browser demo on GitHub Pages](https://jas0now.github.io/Tilework/demo/) (a simulation, not the real app).

The demo is a single-monitor simulation. Add five windows to see the layout progression, then drag one to a different tile or a screen edge.

| Automatic layout | Drag preview |
|---|---|
| ![Five simulated windows with a third full-height column](docs/demo/layout.png) | ![Simulated drop preview for splitting a single tile](docs/demo/drop-preview.png) |

## Install on Windows

**Just three steps, no technical knowledge needed:**

1. Open the **[latest release](https://github.com/Jas0nOW/Tilework/releases/latest)** and click **`Tilework-Setup-x64.exe`** to download it.
2. Open the downloaded file. If Windows says *"Windows protected your PC"*, click **More info** and then **Run anyway**. This warning appears because the app is new and not yet signed with a paid certificate.
3. Click **Next** until it finishes, then start **Tilework** from the Start menu. A small icon appears next to the clock, and your windows arrange themselves.

That's it. Works on Windows 10 (22H2) and Windows 11, 64-bit. No administrator rights needed. To also tile administrator windows, see [Administrator windows](#administrator-windows).

**Handy to know**
- **Start together with Windows:** tick **Start Tilework with Windows** in the welcome window, or later in **Settings → General** (installed version only).
- **Pause:** press `Win + Y` or click the icon.
- **Uninstall:** open **Settings → Apps**, pick **Tilework** and click **Uninstall**.
- **No installation wanted?** Download `Tilework-Portable-x64.exe` instead and just open it.

<details>
<summary><b>Advanced: verify the download, update, roll back, migrate from the old version</b></summary>

#### Verify the download (optional)

Download `SHA256SUMS.txt` from the same release. In PowerShell run `Get-FileHash -Algorithm SHA256 .\Tilework-Setup-x64.exe` and compare the result with the matching line in that file. Identical values mean the file arrived unchanged.

#### Where data lives

Both variants store settings and logs in `%LOCALAPPDATA%\Tilework`. Setup installs to `%LOCALAPPDATA%\Programs\Tilework`. Autostart is off by default.

#### Migrate from the earlier development build

1. Exit the old Tilework from the tray.
2. In **Task Scheduler**, check the root **Task Scheduler Library** for a task named exactly `Tilework`. The old task had **Run with highest privileges** enabled, one **At log on** trigger, and one **Start a program** action pointing to the old Tilework executable. Match the full action path to the copy you previously started, and check that the task runs under the account that enabled it. Then disable and delete that task. Use administrator approval if Windows requires it. Check the task even if the executable has already been removed or was run from a portable location. Leave unrelated or uncertain tasks in place and have their owner review them.
3. Remove the old Start menu shortcut if it remains. Remove `tilework.exe` and `tilework.exe.old` from `%LOCALAPPDATA%\Tilework` if present. Keep `config.ini` to carry your settings forward.
4. Run the new installer and re-enable **Start with Windows** if desired.

Setup stops when it finds legacy executable files or a visible scheduled task matching the old name and structure. Setup leaves tasks untouched. If the previous task was registered from an elevated account, check Task Scheduler from that account before installing.

#### Update or roll back

Tilework checks GitHub for a newer public stable release about a minute after it starts and then at most once a day. It only talks to GitHub, never blocks while doing so, and stays silent when there is nothing new or the network is down. When a release is available, a tray notification appears (at most once a day per version) and the tray menu gains **Install update vX.Y.Z** (portable copies: **Download update vX.Y.Z**).

**One-click install** (installed copies): click the notification or the menu item. Tilework downloads the official `Tilework-Setup-x64.exe` and `SHA256SUMS.txt` of that release over HTTPS into `%LOCALAPPDATA%\Tilework\updates`, checks the installer against its published SHA-256, and only then closes itself, runs the installer for your user account and starts the new version again. If the check fails, nothing is installed and you get a message. The binaries are not code-signed, so this checksum is the integrity check. The portable exe cannot be replaced by the installer, so it opens the release page instead. A Tilework started as administrator only shows the release address; start it normally to install.

- **Turn automatic checks off:** untick **Check for updates once a day** in **Settings → General**, or set `check_updates=false` in `config.ini`. **Check for updates** on the **About** page still works manually, and `--check-update` checks from a terminal.
- If notifications are hidden by Windows Focus Assist, use the tray menu item.
- Beta testers can check the Releases page for prereleases; they are never offered automatically.

To roll back, exit Tilework, verify the checksum of the desired version's installer and run it. Keep a backup of `config.ini` if you need one.

#### Uninstall

1. Select **Exit** from the Tilework tray menu.
2. In **Settings → Apps**, select **Tilework → Uninstall**. The uninstaller removes the program, shortcuts, and Tilework's sign-in entry.
3. To remove retained user data, first restore Windows Snap if a previous crash left it disabled. Then remove `%LOCALAPPDATA%\Tilework` if you no longer need its settings or logs. If you used the former **CosmicTile** build, you can also remove its old settings folder. Portable users can remove the downloaded executable after exiting.

</details>

## Use Tilework

| Action | Control |
|---|---|
| Pause or resume for this desktop | Tray icon or `Win + Y` |
| Keep a program out of the tiles | Tray menu **Don't tile <program>** or **Settings → Not tiled** |
| Float or tile the current window | `Ctrl + Alt + Win + F` |
| Make all tiles equal | Tray menu **Make all tiles equal** or `Ctrl + Alt + Win + E` |
| Go to the neighbouring window | `Ctrl + Alt + Win + arrow` |
| Swap with the neighbouring window | `Ctrl + Shift + Win + arrow` |
| Swap tiles | Drag the title bar to the centre of another tile |
| Split one tile | Drag to the edge of another tile |
| Create a full-length zone | Drag to the screen edge |
| Resize a divider | Drag a boundary of a tiled window |
| Change settings and shortcuts | Tray menu **Settings...** |
| See the introduction and shortcuts again | Tray menu **Help and shortcuts...** |

The settings window follows the light or dark mode of Windows and has four pages: **General** (focus on hover, frame width, smallest tile size, update check, window titles in the log, start with Windows), **Not tiled** (the programs you excluded; pick from the open ones or type a file name), **Shortcuts** (change, clear or reset every key combination) and **About** (version, updates, links, log folder). Changes apply at once. A combination that Windows or another program already uses is shown there as not working.

Settings default to focus on hover after 300 ms, minimum tile size 260×160 px, a 2 px focus frame, and verbose logging off. They are stored in `config.ini`; edits made in that file by hand apply when the settings window is opened or Tilework restarts. Diagnostic files include `tilework.log` and one rotated backup. See [DESIGN.md](docs/DESIGN.md) for the layout and recovery rules.

App minimum sizes, foreground restrictions, and ambiguous virtual desktop information can also limit tiling. Verify mixed-DPI monitors, pinned windows, and Explorer recovery before depending on those workflows.

### Diagnostics

| Argument | Effect |
|---|---|
| `--version` | Show the executable version |
| `--dump` | Print eligible windows and proposed bounds without moving them |
| `--filter TEXT` | Run with management restricted to matching window titles |
| `--check-update` | Check GitHub once for a newer stable release and print the result |
| `--snap-status` | Read the current Windows Snap setting |
| `--restore-snap` | Enable Windows Snap and clear a recovery marker after Tilework has exited |
| `--autostart-on`, `--autostart-off`, `--autostart-status` | Manage or inspect the current user's sign-in entry |

Review diagnostic output before sharing it. `--dump` can contain window titles.

## Build

Use Rust 1.100.0 with the Windows MSVC toolchain. The locked dependency graph is checked in.

```powershell
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo build --locked --release
```

See the [release runbook](docs/RELEASE.md) for packaging and live tests, [CONTRIBUTING.md](CONTRIBUTING.md) for contributions, and [SECURITY.md](SECURITY.md) for private vulnerability reporting. Tilework uses the [MIT license](LICENSE).

## Administrator windows

Tilework starts with normal rights by default. To tile administrator windows too, start it with administrator rights: right-click `tilework.exe` (or its Start menu entry) and choose **Run as administrator**, or right-click the tray icon and choose **Restart as administrator** (Windows asks for confirmation; if you cancel, Tilework keeps running as before). The tray tooltip then ends with "(Administrator)". **Start with Windows** always starts Tilework with normal rights; it never asks for administrator approval at sign-in. Settings and logs stay in your own `%LOCALAPPDATA%\Tilework` folder and remain editable without administrator rights.

## Known limitations

- Started normally, Tilework cannot move windows of elevated (administrator) programs, for example a "Run as administrator" PowerShell. Windows forbids it, so Tilework leaves those windows alone and keeps them out of the layout. To include them, start Tilework as administrator (see [Administrator windows](#administrator-windows)).
- **Start with Windows** always starts Tilework with normal rights. After sign-in, elevated windows therefore stay untouched until you start Tilework as administrator yourself.
