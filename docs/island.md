# Winarchy Island (the default bar)

- a notch glued to the screen edge (flat on the edge, rounded below) with workspace dots and a clock;
  it opens on hover (120 ms) or `SUPER+I` into a panel with media controls, CPU/RAM/volume meters,
  workspace chips, the weather and only the notes that matter (battery, game mode)
- there is one island, on the monitor Windows marks as main, and its workspaces are the ones of that monitor;
  focusing another screen does not move it. The dock is on every monitor
- the focused workspace's mark shows its mode (square: tiling, circle: scrolling, triangle: floating); click it to
  cycle the mode, right-click any dot, chip or the mode button to pick a layout (grid, columns, stacks and more)
- click a workspace dot or chip to switch to it, the pin button to keep the panel open (it stays until
  you press it again), the weather row to open the forecast panel, the VOL bar to set the
  volume, CPU or RAM to open Task Manager; scroll over it for volume, middle-click to mute; with
  `position = bottom` the notch sits on the bottom edge instead
- the weather comes from Open-Meteo (no key); set your place with `{"location": {"lat": -34.6, "lon": -58.4}}`
  in `config/shell/user.json` (without it, the shell falls back to the location YASB cached, if any)
  (an out-of-range location is ignored, and edits apply within ~30 min; clicking CPU/RAM opens Task Manager, which asks for UAC)
- click the clock for a month calendar with the day's agenda; add read-only ICS feeds (Google Calendar: Settings →
  your calendar → "Secret address in iCal format") with `{"calendar": ["https://…/basic.ics"]}` in `config/shell/user.json`
  (refreshed every 15 min; events in other time zones are read as local time). A meeting starting within 15 min
  shows a countdown in the bar. The current temperature sits next to the dots (click it for the
  forecast panel: when it rains next, the hours ahead and the week; click again, press Esc or click elsewhere to close it)
- world clock: list cities in `config/shell/user.json` as `{"clocks": [{"city": "NYC", "tz": "Eastern Standard Time"}]}` (Windows zone names, see `tzutil /l`);
  one row with their time appears at the bottom of the clock panel, `+1d`/`-1d` when it is another day there. Without `clocks` nothing is shown
- brightness: when PowerToys PowerDisplay is installed, a BRI meter appears in the panel (average of all monitors);
  scroll over it to change every monitor by 5 points, click the bar to set them all. Without PowerToys it is hidden
- all island text is translated (English/Spanish): it follows `winarchy lang` or the Windows display language (`WINARCHY_LANG` wins over both); new texts go in `shell/src/i18n.rs`
- Espectro, the assistant's spirit (a dark, glowing-eyed creature tinted with your theme's accent), shows in the pill only while the assistant listens, thinks or speaks; its eyes follow the mouse and its face changes with each state; `{"pet": false}` in
  `config/shell/user.json` hides it (that file survives `theme set` and updates)
- sizing and motion without recompiling, same file, each a factor over the built-in value (`1` leaves it as is):
  `ui_density` (0.9–1.3: menu and Start rows, spacing in the island panel), `ui_radius` (0–2: rounded corners, the island included; pills and
  circles keep their shape) and `ui_motion` (0.5–2: animation speed; to turn animations off use `{"dock_motion": false}`
  or the Windows setting). Example: `{"ui_density": 1.1, "ui_radius": 0.5}`. It applies to the shell only, not to the
  AHK palette or Files, and a change is picked up within a second. On a short screen with high scaling, Start at high density can reach the dock
- the voice assistant (`winarchy assistant on`) speaks Spanish or English, taken from your Windows display
  language or `winarchy lang`; it can run PowerShell and look at your screen when you ask. Speech uses
  Microsoft's Edge neural voices (the text is sent to Microsoft) with a local Piper voice as fallback;
  `WINARCHY_TTS=piper` keeps it fully local and `WINARCHY_EDGE_VOICE` picks another voice. The speech models load
  while you hold the key and are released after 10 idle minutes, so an idle assistant holds no VRAM
- news: `SUPER+Shift+N` opens a panel with the headlines of public RSS feeds, see [News](#news)
- source in `shell/` (Rust + Win32); `install.ps1` downloads the binary from the GitHub Release
  and installs it only if its SHA256 matches `versions.lock.toml`
- YASB is optional: `install.ps1 -WithYasb`, or `winarchy bar use yasb` (installs it if missing).
  Machines that already had YASB keep it after an update

## News

`SUPER+Shift+N` opens and closes the panel. Pick a place (Global or your country) and a topic, and open a headline in your browser.

| Key | Does |
|---|---|
| `↑` `↓` `PgUp` `PgDn` `Home` `End` | move |
| `Enter` | open the chosen headline and mark it as read |
| `M` | mark it as read or unread |
| `U` | show only what is unread |
| `←` `→` | change place |
| `0`–`9` | change topic (`0` is all) |
| `R` | refresh |
| `Tab`, `Esc` | walk the buttons, close |

The shell downloads the feeds from their own sites only while you open the panel or press refresh, keeps the last 72 hours and
sends no account, location or identifier. No images are downloaded. Your country comes from Windows. Change it, add feeds or turn one off in
`config/shell/user.json`:

```json
{"news": {"country": "AR", "sources": [
  {"id": "my-blog", "name": "My blog", "url": "https://example.com/feed.xml", "scope": "INT", "topic": "tech"},
  {"id": "verge", "enabled": false}
]}}
```

`scope` is `INT` or a two-letter country code; `url` must be `https`; `topic` is `local`, `world`, `business`, `tech`, `science`, `health` or `sports`.
The built-in list is `shell/src/news_sources.json` (feeds for Argentina, Spain, the United Kingdom and the United States).
