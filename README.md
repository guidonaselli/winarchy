<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo/winarchy-mark.svg">
    <source media="(prefers-color-scheme: light)" srcset="assets/logo/winarchy-mark-ink.svg">
    <img src="assets/logo/winarchy-mark.svg" alt="Winarchy" width="160">
  </picture>
</p>

<h3 align="center">Windows 11, tiled, themed and driven from the keyboard.</h3>

<p align="center">
  <a href="https://winarchy.guidonaselli.workers.dev">Website</a> ·
  <a href="#install">Install</a> ·
  <a href="docs/keybindings.md">Keybindings</a> ·
  <a href="docs/BENCHMARKS.md">Benchmarks</a>
</p>

<p align="center"><img src="docs/img/loop.webp" alt="Opening tiled windows, finding a file from the menu and changing the theme of the whole desktop" width="960"></p>

Winarchy brings the [Omarchy](https://omarchy.org) way of working to Windows: tiling, one theme across every app and a
single CLI, with its own bar, dock, Start, menu and file manager written in Rust. It is for people who like that flow and
still need Windows for games and Windows-only software. It is not a clone or a Linux layer.

## Install

From a normal (non-admin) PowerShell window on Windows 11:

```powershell
irm https://raw.githubusercontent.com/guidonaselli/winarchy/release/boot.ps1 | iex
```

It runs next to your current desktop. `winarchy doctor` says what is wrong and how to fix it, and `.\uninstall.ps1` puts
Windows back.

## One command, every surface

`winarchy theme set tokyo-night` repaints the bar, the dock, the menu, Files, komorebi, WezTerm, Windows Terminal, Neovim,
btop and your editors in one atomic step, and can undo it. [34 themes](docs/themes.md) ship with it, `auto-accent`
follows the accent of Windows, and `winarchy style` switches the material: flat, terminal, glass, liquid glass or retro.

<table>
  <tr>
    <td><img src="docs/img/theme-tokyo-night.webp" alt="Tokyo Night" width="310"></td>
    <td><img src="docs/img/theme-gruvbox.webp" alt="Gruvbox" width="310"></td>
    <td><img src="docs/img/theme-catppuccin-latte.webp" alt="Catppuccin Latte" width="310"></td>
  </tr>
  <tr>
    <td><img src="docs/img/theme-everforest.webp" alt="Everforest" width="310"></td>
    <td><img src="docs/img/theme-rose-pine.webp" alt="Rosé Pine" width="310"></td>
    <td><img src="docs/img/theme-retro-82.webp" alt="Retro 82" width="310"></td>
  </tr>
</table>

## A menu that finds everything

`SUPER+Space` opens apps, themes, windows and settings; `SUPER+S` finds a file on any disk as you type, from Winarchy's own
index. `Ctrl+Enter` lists what you can do with a result.

<p align="center"><img src="docs/img/menu.webp" alt="The menu over the desktop, finding files by name" width="860"></p>

## A file manager that opens archives as folders

Winarchy Files goes inside a zip, 7z, tar or RAR as if it were a folder, and changes zip and 7z in place: drag, rename,
delete, or edit a file and send it back. The original is replaced only when the new one is complete and checked.

<p align="center"><img src="docs/img/files.webp" alt="Winarchy Files with a zip open as a folder" width="860"></p>

## Fast, and measured

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/img/speed-dark.svg">
    <img src="docs/img/speed-light.svg" alt="Copying 2,100 small files: Winarchy 0.31 s, robocopy 0.42 s, Windows 12.5 s. Zipping a 64 MB file: Winarchy 0.17 s, WinRAR 0.56 s, tar.exe 2.76 s, 7-Zip 3.23 s. Searching every disk: Winarchy 5 ms, Everything 51 ms. 7z of 2,100 small files: Winarchy 1.70 s, 7-Zip 2.16 s." width="830">
  </picture>
</p>

The shell is a 2.9 MB binary. Without Explorer, shell, tiling and hotkeys hold about 194 MB, against 360 MB in an earlier
session with Explorer. The menu opens in 24 ms and a theme applies in 1.4 s. The method, the commands and the caveats are in
[docs/BENCHMARKS.md](docs/BENCHMARKS.md).

## Also in the box

- **Tiling** with [komorebi](https://github.com/LGUG2Z/komorebi): tiling, scrolling or floating per workspace, and windows
  that go back to their place.
- **[The Island](docs/island.md) and a dock** on every monitor, with live thumbnails, a Start menu and an Alt+Tab that reaches
  every workspace.
- **SUPER keybindings**, owned by AutoHotkey v2: [reference](docs/keybindings.md), or `SUPER+K` in session.
- **A themed terminal**: WezTerm with starship, fzf, zoxide, eza and bat on PowerShell 7.
- **Game mode**: games are never tiled and the menu stays closed over a fullscreen one.
- **One update channel** for all of it.

## Two ways to run it

| | Coexistence (default) | Session shell (opt-in) |
|---|---|---|
| Explorer | stays | never starts |
| Desktop, Start, tray, notifications | Windows, plus the Winarchy dock and bar | Winarchy |
| Store apps | work as always | need the experimental UWP host, turned on with the session shell |
| How to switch | `.\install.ps1 -Activate` | `winarchy shell activate --yes`, then sign out |
| How to go back | `.\uninstall.ps1` | `winarchy shell deactivate` |

The session shell is newer and has gaps: read [what it covers and what it does not](docs/session-shell.md) before
activating it, and do not activate it on a machine you cannot recover.

<details>
<summary><b>Manual install, updates and uninstall</b></summary>

The one-liner installs Git and PowerShell 7 with winget if they are missing, clones Winarchy into `C:\winarchy` and runs
`install.ps1` in coexistence mode; `-Activate` turns on the desktop behavior (autostart, taskbar auto-hide). Running it again
updates the checkout. Set `$env:WINARCHY_DIR` for another folder, or `$env:WINARCHY_ACTIVATE = '1'` to activate right away.

Manual install (needs Git and PowerShell 7; run it from `pwsh`):

```powershell
git clone --branch release https://github.com/guidonaselli/winarchy.git C:\winarchy
cd C:\winarchy

.\install.ps1
.\install.ps1 -Activate

winarchy doctor
```

When something misbehaves, `winarchy logs` prints the last lines of every log of the stack
(CLI and AutoHotkey share `state\winarchy.log`: changes, warnings, errors, wallpaper, launcher placement).

If you are migrating from Seelen UI:

```powershell
.\scripts\migrate-from-seelen.ps1
```

Rollback:

```powershell
.\scripts\rollback-to-seelen.ps1
```

**Uninstall.** From `pwsh`, in the Winarchy folder:

```powershell
.\uninstall.ps1 -DryRun   # lists what it would do, changes nothing
.\uninstall.ps1
```

It stops the stack and removes the autostart, the taskbar and Windows tweaks, the environment
variables and PATH entry, the pwsh profile hook, the Start menu commands, the AI agent skill
and the winget pins. Run it from an admin PowerShell to also remove the Defender exclusions.
`-RemovePackages` also uninstalls komorebi and YASB; the other apps stay. Your backups stay in
`backups\`; delete the folder when you no longer need them.

</details>

<details>
<summary><b>CLI</b></summary>

```text
winarchy theme set <name> | next | list
winarchy background list | gallery | set <file> | next
winarchy agent list | set <id> | launch
winarchy bar position [top|bottom]
winarchy bar dock <on|float|hide|auto|off>
winarchy bar cluster <primary|off|N>   # dock that carries the clock, notifications and Quick Settings
winarchy bar use <native|yasb>
winarchy files [folder]                 # Rust file manager
winarchy shell status | activate --yes | deactivate   # Winarchy as the Windows shell (opt-in)
winarchy taskbar hide|autohide|show
winarchy lang [auto|es|en]             # language of every surface
winarchy heal-monitors
winarchy update [--core | --self | --all]
winarchy menu
winarchy webapp install <name> <url> | remove <name> | list
winarchy clean | disk                   # FluentCleaner / WinDirStat, installed on demand
winarchy pdf [file] | share             # PDF4QT (fill in, sign) / LocalSend, installed on demand
.\install.ps1 -WithBrowser              # installs Helium if there is no Chromium for webapps
winarchy screenshot [region|window|full|last|scrolling|record|record-gif|stop|ocr|qr|color|ruler|pin]
winarchy game-mode on|off|status|add <exe>|remove <exe>
winarchy layout save | apply | order | list | forget <exe>
winarchy mode [list | save | default [tiling|scrolling|floating]]
winarchy accent sync [--force] | status
winarchy uwphost [status|on|off|retry]  # Store apps inside the session shell
winarchy index [status|on|off]          # File search service behind the menu and Files
winarchy reload
winarchy doctor
winarchy health [scan|review]           # crashes and hangs by signature; review writes a proposal
winarchy logs [n]
```

</details>

[Guide](docs/guide.md): updates, terminal, game mode, workspace modes, window placement and application rules.

## Stack

| Omarchy idea | Winarchy |
|---|---|
| Hyprland | komorebi |
| Waybar | Winarchy shell (Island + dock), YASB optional |
| Walker | The shell's own menu, with files through its own index |
| compositor keybindings | AutoHotkey v2 |
| `omarchy-theme-set` / `omarchy-update` | `winarchy theme set` / `winarchy update` |

The repo is the source of truth: generated files come from `templates/*.tpl`, your overrides are untracked files
that updates never touch, runtime state lives in `state/`, snapshots in `backups/` and pinned versions in
`versions.lock.toml`. Changes are meant to be narrow and reversible.

## Limitations

- Windows foreground and focus rules sometimes need small workarounds.
- Apps that expose little theming stay only partly themed.
- Notifications are Windows toasts, listed in the shell's own panel (`SUPER+N`); a click is handed to the app that sent it when it registers a toast activator, follows the notification's own link when it has one, and otherwise just opens the app, without toast buttons.

## Credits

[Omarchy](https://omarchy.org) for the inspiration and the workflow taste, [komorebi](https://github.com/LGUG2Z/komorebi),
[AutoHotkey](https://www.autohotkey.com), [WezTerm](https://wezterm.org), [YASB](https://github.com/amnweb/yasb) for its tray
hook, and the projects in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

## License

[MIT](LICENSE)

The Winarchy name and logo are not covered by the MIT license. Forks are welcome; please
give them a different name and logo.
