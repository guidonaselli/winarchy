# Winarchy — Keybindings (SUPER scheme, owner: AHK v2)

`SUPER` = Windows key. Hotkeys stay active in game mode, like the Windows key itself.

## Apps
| Keybinding | Action |
|---|---|
| `SUPER+Return` | WezTerm (the default terminal) |
| `SUPER+D` | Show/restore the desktop (only when Winarchy is the session shell; Explorer handles it otherwise) |
| `Win` (tap) | Start menu (session shell only): pinned apps and pinned folders/files (drop them on the dock logo; right-click or Shift+F10 to unpin), all apps, search by typing, power menu. Right-click an app (here or on the dock) to run it as administrator, or `Ctrl+Shift`+click it (here `Ctrl+Shift+Enter` too); Store apps do not offer it. Clicking the dock logo opens the same menu. Outside the session shell it opens Flow Launcher |
| `SUPER+Space` | Launcher: apps, the window in front and every Winarchy action in one search, drawn by the native shell. Type to search, `Enter` runs, `→`/`←` go in and out of a submenu, `Esc` undoes one step. Restart, shut down, sign out, updates and quitting ask for a second `Enter`. Without the shell (YASB, or if it does not answer) it opens Flow Launcher |
| `SUPER+S` | Search files and folders by name through Winarchy's own index, inside the same menu; `SUPER+Space` shows them too, under apps and actions. `Enter` opens, `Ctrl+Enter` lists the rest: open its location, copy its path, run it as administrator. Same fallback: Flow scoped to files |
| `SUPER+Shift+Return` or `SUPER+Shift+B` | Default browser |
| `SUPER+Shift+F`, `SUPER+E` | Winarchy Files if installed (`winarchy files` installs it), else Explorer |
| `SUPER+N` | Notification center (Windows native; with the Winarchy session shell it opens or closes the shell's own panel, as the dock clock does) |
| `SUPER+Shift+N` | News panel (native shell): headlines from the built-in sources for the world and your country, by topic. `↑`/`↓` move, `Enter` opens in the browser, `←`/`→` change place, `0`-`9` topic, `M` read, `U` unread only, `R` refresh. Your own sources go in `config/shell/user.json`, see [island.md](island.md#news) |
| `SUPER+Shift+M` | Music (Spotify, fallback YT Music webapp) |
| `SUPER+Shift+O` | Obsidian |
| `SUPER+Shift+Q` | Calculator |
| `SUPER+K` | Keybindings list: searchable, auto-generated from winarchy.ahk, themed, on the active monitor |
| `SUPER+I` | Native shell only (`winarchy bar use native`): opens the island panel (media, CPU/RAM/volume, workspaces) for a few seconds |
| `SUPER+CapsLock` (hold) | Push-to-talk to the voice assistant: speak while held, release to send (only with `winarchy assistant on`) |

## Menu (popup, Omarchy-style)
| Keybinding | Action |
|---|---|
| `SUPER+Alt+R` | Run dialog (Win+R is retile; works without Explorer) |
| `SUPER+Alt+Space` | Winarchy menu (This window/Appearance/Capture/Tiling/Bar/Winarchy/Windows tools/Update/System) — same content as right-clicking the tray icon, or the rightmost button on the YASB bar |
| `Ctrl+Shift+Esc` | Task manager: Argus (`winget install Ray-lea.Argus`) if installed, else the Windows one |
| `SUPER+Esc` | System / power submenu directly (Lock/Screensaver/Sleep/Hibernate/Switch user/Sign out/Restart/Shut down/Project; Screensaver and Hibernate only when the machine has them). Restart and Shut down let Windows sign you in locked on the next boot, so startup apps load before you unlock (Settings > Accounts > Sign-in options > "Use my sign-in info"); other apps reopen only if "Automatically save my restartable apps" is on, as in the Windows menu |

In the Winarchy menu, the system menu, the keybindings viewer and the theme and wallpaper pickers, `Home` and
`End` jump to the first and last selectable entry while the search box is empty.

Typing `app ` in Flow Launcher scopes it to the `Program` plugin
(action keyword `app`), and typing `f ` (what `SUPER+S` does when the shell is not there) to the `Explorer` plugin's
file search (action keyword `f`, files only; on the Windows index, or on Everything if you have it). `Set-WinarchyFlowKeywords` adds both
additively — the default `*` stays, so plain Flow keeps searching
everything. This mirrors Omarchy's Walker-based Apps list without curating a
manual app list: Flow already indexes installed programs.

## Webapps (browser `--app=` windows, tileable)
| Keybinding | Action |
|---|---|
| `SUPER+Shift+A` | ChatGPT |
| `SUPER+Alt+Shift+A` | Claude |
| `SUPER+Shift+Y` | YouTube |
| `SUPER+Shift+X` | X |
| `SUPER+Shift+C` | Google Calendar |
| `SUPER+Alt+Shift+G` | WhatsApp Web |

## Clipboard
| Keybinding | Action |
|---|---|
| `SUPER+A` | Select all |
| `SUPER+C` | Copy |
| `SUPER+V` | Paste |
| `SUPER+X` | Cut |
| `SUPER+Ctrl+V` | Clipboard history (Windows' own Win+V panel) |

In WezTerm and Windows Terminal, copy and paste send `Ctrl+Shift+C` / `Ctrl+Shift+V`,
so `Ctrl+C` still interrupts.

## Windows
| Keybinding | Action |
|---|---|
| `SUPER+W` or `SUPER+Q` | Close window |
| `SUPER+F` | Toggle monocle (logical fullscreen) |
| `SUPER+Alt+F` | Toggle maximize |
| `SUPER+M` | Minimize the focused window |
| `SUPER+T` | Toggle float |
| `SUPER+P` | Pause/resume tiling |
| `SUPER+R` | Force re-tile |
| `SUPER+Shift+R` | Reload the whole stack (`winarchy reload`) |
| `SUPER+Ctrl+L` | Lock the Windows session |

## Focus and movement
| Keybinding | Action |
|---|---|
| `SUPER+←/→/↑/↓` | Move focus directionally (in a scrolling workspace ←/→ walk its columns and never cross to another monitor) |
| `SUPER+Shift+←/→/↑/↓` | Move window within the layout |
| `SUPER+=` / `SUPER+-` | Horizontal resize +/- |
| `SUPER+Shift+=` / `SUPER+Shift+-` | Vertical resize +/- |
| `SUPER+Alt+=` / `SUPER+Alt+-`, `SUPER+Alt+Shift+=` / `SUPER+Alt+Shift+-` | The same resizes in small steps |
| `SUPER+Ctrl+=` / `SUPER+Ctrl+-`, `SUPER+Ctrl+Shift+=` / `SUPER+Ctrl+Shift+-` | The same resizes in big steps |
| `SUPER+LButton` (drag) | Move the window under the cursor; drop it on another tile to swap |
| `SUPER+RButton` (drag) | Resize: grab near an edge or corner and drag (the centre grows right and down) |

## Stacks (komorebi draws them as tabs in the stackbar)

| Key | Action |
|---|---|
| `SUPER+Alt+←/→/↑/↓` | Stack the focused window onto its neighbour |
| `SUPER+Alt+u` or `SUPER+Alt+G` | Unstack the focused window |
| `SUPER+Ctrl+S` / `SUPER+Ctrl+U` | Stack every window in the workspace / unstack the whole container |
| `SUPER+Alt+,` / `SUPER+Alt+.` | Previous / next tab in the stack |
| `Alt+Tab` / `Alt+Shift+Tab` | Sin Explorer: recorre las ventanas por uso, como Windows. Un toque vuelve a la última usada, aunque esté en otro workspace; con Alt sostenido, cada Tab (o `←`/`→`) solo mueve la selección y `Esc` cancela (sin cambiar de ventana) y la shell muestra un conmutador con la miniatura en vivo, el ícono y el título de cada ventana; la elegida se activa al soltar Alt, o al hacer clic sobre ella. Incluye las ventanas de todos los workspaces: las de uno oculto salen con el ícono en grande y elegirlas te lleva ahí, igual que un clic en el dock |
| `SUPER+Alt+Shift+Tab` / `SUPER+Alt+Tab`, `SUPER+Ctrl+←` / `SUPER+Ctrl+→`, `SUPER+Alt+WheelUp` / `SUPER+Alt+WheelDown` | Previous / next tab in the stack (Omarchy's group keys) |
| `SUPER+Alt+1..5` | Go to tab N of the stack |

## Workspaces (komorebi, per monitor)
| Keybinding | Action |
|---|---|
| `SUPER+1..0` | Go to workspace N (1–10) of the monitor under the cursor |
| `SUPER+Shift+1..0` | Move window to workspace N |
| `SUPER+Ctrl+Shift+1..9` | Open or focus the Nth app of the dock (the pinned ones, in order) |
| `SUPER+Ctrl+1..0` or `SUPER+Shift+Alt+1..0` | Send window to workspace N without following it |
| `SUPER+Tab` / `SUPER+Shift+Tab` | Next / previous occupied workspace (empty ones are skipped, wraps around) |
| `SUPER+Ctrl+Tab` | Back to the workspace you came from |
| `SUPER+WheelUp` / `SUPER+WheelDown` | Scroll to the next / previous occupied workspace (stops at the ends) |
| `SUPER+,` / `SUPER+.` or `Ctrl+Alt+Shift+Tab` / `Ctrl+Alt+Tab` | Focus previous / next monitor |
| `SUPER+Shift+,` / `SUPER+Shift+.` | Move window to previous / next monitor |
| `SUPER+Shift+Ctrl+Arrow` | Move window to the monitor on that side (nothing happens if there is none) |
| `SUPER+Ctrl+,` / `SUPER+Ctrl+.` | Send window to previous / next monitor without following it |
| `SUPER+Alt+Shift+,` / `SUPER+Alt+Shift+.` | Move the whole workspace to the previous / next monitor |
| `SUPER+Shift+Alt+Arrow` | Move the whole workspace to the monitor on that side |

If komorebi loses track of a monitor after a display is powered off and on, Winarchy restarts it by
itself (`winarchy heal-monitors`, also part of `winarchy reload`). The restart regroups the windows of
each monitor on its visible workspace.

## Screenshots and screen recording (ShareX)
| Keybinding | Action |
|---|---|
| `SUPER+Shift+S` | Region capture |
| `SUPER+Shift+W` | Active window capture |
| `SUPER+Shift+P` | Full screen capture |
| `SUPER+Shift+V` | Screen recording |
| `SUPER+Shift+G` | GIF recording |
| `SUPER+Ctrl+Shift+V` | Stop the running recording |
| `SUPER+Ctrl+Q` | Decode a QR code from a screen region |
| `SUPER+Ctrl+O` or `SUPER+Ctrl+PrintScreen` | Read text from a screen region (OCR) |
| `SUPER+PrintScreen` | Colour picker |

The bar's tools drawer (the chevron left of the clock) has the same capture
actions as buttons, plus a colour picker.

## System panels
The bar widgets open their own richer popups on click (per-app audio mixer, device
pickers). These go to the native Windows panels, and mirror Quattro's `SUPER+CTRL`
control panels. `SUPER+Ctrl+W` is the wallpaper picker, so Network is on `N`.

| Keybinding | Action |
|---|---|
| `SUPER+Ctrl+A` | Sound |
| `SUPER+Ctrl+B` | Bluetooth |
| `SUPER+Ctrl+N` | Network |
| `SUPER+Ctrl+D` | Display |
| `SUPER+Ctrl+P` | Power and sleep |
| `SUPER+NumpadAdd` | Magnifier (without Explorer; otherwise Windows' own shortcut) |

In a session without Explorer `ms-settings:` links do not open: Sound, Network and Power open their classic
Control Panel applets, and Bluetooth and Display show a "needs Explorer" notice. The Winarchy menu has a
**Windows tools** submenu (Device, Disk and Task managers, network, power, Event viewer, admin terminal,
Magnifier, on-screen keyboard).

## Themes
| Keybinding | Action |
|---|---|
| `SUPER+Shift+T` | Next theme (`winarchy theme next`) |
| `SUPER+Ctrl+T` | Choose a theme, with previews (`winarchy theme gallery`) |
| `SUPER+Ctrl+W` | Choose a wallpaper of the active theme (`winarchy background gallery`) |
| `SUPER+Ctrl+Space` | Next background of the active theme (`winarchy background next`) |
| Winarchy menu → Appearance | The same two pickers: type to filter, arrows to preview, `Enter` applies, `Esc` goes back |
| `SUPER+Ctrl+Shift+A` | Launch the preferred coding agent (`winarchy agent launch`) |
| `SUPER+Ctrl+Shift+Return` | Promote the focused window to the largest tile |
| `SUPER+Ctrl+Return` | Focus the window at the top of the tree |
| `SUPER+Shift+H` / `SUPER+Shift+J` | Mirror the layout left/right or up/down |
| `SUPER+Shift+Z` | Stop tiling this workspace |
| `SUPER+Shift+L` / `SUPER+Alt+Shift+L` | Cycle this workspace's mode forward / back: tiling, scrolling, floating. Each workspace keeps its own and it survives a reload or restart (`winarchy mode`) |
| `SUPER+Alt+Space` → Tiling → Layout | Pick any layout (BSP, grid, columns, rows, the stacks, scrolling) or Floating |
| `SUPER+Ctrl+F` | Switch the tiling / floating layer (per window, not the workspace mode) |
| `SUPER+Ctrl+Shift+L` | Lock the focused tile in place |
| `SUPER+Alt+Home` | Remember the current tile sizes |
| `SUPER+Home` | Restore the remembered tile sizes |
| `SUPER+Shift+D` | Dim unfocused windows (toggle transparency) |
| `SUPER+Ctrl+Shift+L` | Lock the container so new windows do not displace it |
| `SUPER+Ctrl+F` | Switch between the tiling and floating layers |
| `SUPER+Ctrl+I` | Keep the machine awake (toggle) |
| `SUPER+Ctrl+E` | Emoji picker |

## Terminal (WezTerm, internal — not global hotkeys)
WezTerm registers **no** global hotkeys: AHK stays the sole owner of those. Everything
below only works inside a WezTerm window and lives behind the leader key `CTRL+Space`
(press the leader, release it, then the key), the same map as Omarchy's tmux. `CTRL+Space`
twice sends a literal `CTRL+Space` to the shell. `ALT+1`–`9` goes straight to a tab.

| Keybinding | Action |
|---|---|
| `LEADER+V` | Split the pane left/right |
| `LEADER+H` | Split the pane top/bottom |
| `LEADER+←/↓/↑/→` | Move focus between panes |
| `LEADER+Z` | Zoom the focused pane (toggle) |
| `LEADER+X` | Close the focused pane |
| `LEADER+C` | New tab |
| `LEADER+K` | Close the current tab |
| `LEADER+R` | Rename the current tab |
| `LEADER+N` / `LEADER+P` | Next / previous tab |
| `ALT+1`–`9` | Go to tab N |
| `LEADER+[` | Copy mode (keyboard selection) |
| `LEADER+Shift+C` | New workspace (a tmux session) |
| `LEADER+Shift+R` | Rename the workspace |
| `LEADER+Shift+N` / `LEADER+Shift+P` | Next / previous workspace |
| `LEADER+S` | Pick a workspace |
| `CTRL+Space` `CTRL+Space` | Send a literal `CTRL+Space` |

Selecting with the mouse already copies (WezTerm default), and so do WezTerm's own
`CTRL+SHIFT+C` / `CTRL+SHIFT+V`; scrollback search is `CTRL+SHIFT+F` and quick select `CTRL+SHIFT+Space` (WezTerm defaults). New tabs open PowerShell 7; right-clicking the new-tab
button lists the other shells (Windows PowerShell, Command Prompt).

Personalize it in `config\wezterm\user.lua` (gitignored, never touched by
`winarchy theme set` or `winarchy update`); `config\wezterm\user.lua.example` is the
starting point. The generated `config\wezterm\wezterm.lua` is managed by Winarchy and
gets overwritten on every theme change.

## User overrides
Create `config\ahk\user.ahk` (gitignored) to add your own hotkeys without touching
the managed script. To redefine an existing binding, use the `Hotkey()` function
(duplicate `::` definitions are a load error in AHK v2). Your hotkeys show up in
the `SUPER+K` overlay under "User", or under your own `; --- Section ---` headers.

## Reserved by Windows (not overridden)
- `Win+L` — lock (not interceptable; design decision).
- `Win+V` is overridden by universal paste; the native clipboard history moved to `SUPER+Ctrl+V`.
- Game Bar keeps `Win+G`; game mode does not suspend hotkeys.

## Elevated windows (known limit)
AHK runs un-elevated, and Windows (UIPI) does not let it see keys while an elevated
window has focus: Task Manager, regedit, an admin terminal, and any app that runs
"as administrator" (Revo Uninstaller, installers). There `Win+Shift+S` falls through to
the native Windows snipping tool and the other SUPER hotkeys do nothing. They work again
as soon as a non-elevated window is focused. AHK is not elevated on purpose: everything
it launches would inherit admin rights.
The dock's right-click menu does reach them: Close window and Close all windows behave like
the window's own close button, and End task kills the process at once, losing unsaved work.
End task is not offered for Store apps, Explorer or Winarchy's own session processes, nor
when the process also owns another dock cell (a browser and its installed web apps).

## Differences vs Omarchy
- The layout follows Omarchy 4.5. As in Omarchy, `SUPER+Space` holds apps and settings in one
  place; `SUPER+Alt+Space` is the same menu without the apps. Windows'
  native keyboard layout switcher on `Win+Space` is **overridden** — use the language bar if needed.
- Keys Omarchy 4.5 assigns to things Winarchy does not have (Maps, Photos, Signal, Docker,
  Omawrite, Activity on `SUPER+Shift+S/P/G/D/W/T`) keep Winarchy's own actions (ShareX
  captures, dim, next theme). `SUPER+L` is Windows' lock, so cycling modes stays on `SUPER+Shift+L`.
- The main menu and system/power submenu are native AHK popup menus (Windows
  context-menu styling), not a custom-themed translucent box like Omarchy's.
- Notifications: native Windows system (no mako equivalent).
