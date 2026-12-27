# Winarchy Island (the default bar)

- a notch glued to the screen edge (flat on the edge, rounded below) with workspace dots and a clock;
  it opens on hover (120 ms) or `SUPER+I` into a panel with what is left of today's agenda, media controls with the cover art, the
  weather and only the notes that matter (battery, game mode)
- two modes, switched live from the Winarchy menu, with a right-click on the clock or an empty part of the island,
  or with `winarchy bar island dynamic|fixed`:
  - **dynamic** (default): the full notch while no window is under it; a thin line when one is. It grows back for a
    meeting, a volume change, a workspace change or the mouse
  - **fixed**: always visible, on a strip komorebi leaves free (on every monitor). Over a natively maximized window,
    which ignores that strip, it becomes a line
- while something is full screen on the island's monitor it hides. 5 min before a meeting it comes back for a few
  seconds with "Meeting soon" (no title, no sound, no focus), unless game mode, Do Not Disturb or an exclusive full-screen app is on; turn it off
  with `{"meeting_notice": false}` in `config/shell/user.json`
- the dock's icon size is `dock_icon` (16 to 32) in the same file; the far end of the dock's right pill shows the
  desktop and brings the windows back
- there is one island, on the monitor Windows marks as main, and its workspaces are the ones of that monitor;
  focusing another screen does not move it. The dock is on every monitor
- the focused workspace's mark shows its mode (square: tiling, circle: scrolling, triangle: floating); click it to
  cycle the mode, right-click any dot or the mode mark to pick a layout (grid, columns, stacks and more)
- click a workspace dot to switch to it, the pin button to keep the panel open (it stays until you press it
  again), the weather row to open the forecast panel; scroll over the island for volume, middle-click to mute;
  with `position = bottom` the notch sits on the bottom edge instead
- the weather comes from Open-Meteo (no key); set your place with `{"location": {"lat": -34.6, "lon": -58.4}}`
  in `config/shell/user.json` (without it, the shell falls back to the location YASB cached, if any)
  (an out-of-range location is ignored, and edits apply within ~30 min)
- click the clock for a month calendar with the day's agenda. The current temperature sits next to the dots (click
  it for the forecast panel: when it rains next, the hours ahead and the week; click again, press Esc or click
  elsewhere to close it)
- calendars: in the clock panel choose "Add a calendar", copy the calendar's iCal link and click to paste it; the
  panel says where to find it in Google, Outlook, iCloud, Todoist and others. The link is read-only, is checked
  before it is saved and is stored encrypted for your Windows user in `state/calendars.dat` (a `calendar` key left
  in `user.json` is moved there). Calendars refresh every 15 min and events in other time zones are shown in local
  time. From 15 min before a meeting until 10 min after it starts the bar counts it down, and events with a
  meeting link get a "Join" button
- world clock: list cities in `config/shell/user.json` as `{"clocks": [{"city": "NYC", "tz": "Eastern Standard Time"}]}` (Windows zone names, see `tzutil /l`);
  one row with their time appears at the bottom of the clock panel, `+1d`/`-1d` when it is another day there. Without `clocks` nothing is shown
- all island text is translated (English/Spanish): it follows `winarchy lang` or the Windows display language (`WINARCHY_LANG` wins over both); new texts go in `shell/src/i18n.rs`
- sizing and motion without recompiling, same file, each a factor over the built-in value (`1` leaves it as is):
  `ui_density` (0.9–1.3: menu and Start rows, spacing in the island panel), `ui_radius` (0–2: rounded corners, the island included; pills and
  circles keep their shape) and `ui_motion` (0.5–2: animation speed; to turn animations off use `{"dock_motion": false}`
  or the Windows setting). Example: `{"ui_density": 1.1, "ui_radius": 0.5}`. It applies to the shell only, not to the
  AHK palette or Files, and a change is picked up within a second. On a short screen with high scaling, Start at high density can reach the dock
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
| `Ctrl`+`←` `→` | widen or narrow the panel (or drag its left edge); the width is remembered |
| `Tab`, `Esc` | walk the buttons, close |

The shell downloads the feeds from their own sites only while you open the panel or press refresh, keeps the last 72 hours and
sends no account, location or identifier. Photos named by the feeds are downloaded with the headlines (HTTPS only, JPEG and PNG, size-capped) and kept shrunk in `state/news-images`. Your country comes from Windows. Change it, add feeds or turn one off in
`config/shell/user.json`:

```json
{"news": {"country": "AR", "sources": [
  {"id": "my-blog", "name": "My blog", "url": "https://example.com/feed.xml", "scope": "INT", "topic": "tech"},
  {"id": "verge", "enabled": false}
]}}
```

`scope` is `INT` or a two-letter country code; `url` must be `https`; `topic` is `local`, `world`, `business`, `tech`, `science`, `health` or `sports`.
The built-in list is `shell/src/news_sources.json` (feeds for Argentina, Spain, the United Kingdom and the United States).
