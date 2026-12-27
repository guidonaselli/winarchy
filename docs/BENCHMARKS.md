# Benchmarks

Numbers for the native shell (`winarchy-shell.exe`), the file index and the copy and archive engines
of Winarchy Files. Everything here is reproducible with the commands below; nothing is estimated. Read the caveats before quoting a number.

## Resource use in a live session

`scripts/Measure-Shell.ps1` samples process counters (working set, private bytes, handles,
threads, CPU) for N seconds. It only reads counters: it never starts or stops anything.

```powershell
pwsh -NoProfile -File scripts\Measure-Shell.ps1 -Name winarchy-shell,explorer,komorebi,AutoHotkey64 -Seconds 30
```

Measured on Windows 11 (24 logical cores), 30 s window, normal desktop use, shell with dock and
cluster on:

| Process | Working set | Private bytes | Handles | Threads | CPU (% of one core) |
|---|---|---|---|---|---|
| `winarchy-shell` | 53 MB | 32 MB | 943 | 38 | 0.38 |
| `komorebi` | 52 MB | 133 MB | 810 | 44 | 3.29 |
| `AutoHotkey64` | 24 MB | 8 MB | 275 | 4 | 0.16 |
| `explorer` (same machine, same window) | 294 MB | 392 MB | 5837 | 199 | 2.58 |

The table is from an earlier version, with a smaller binary; the current shell is measured in the next section.

The release binary is 2.9 MB (`opt-level = 3`, LTO, stripped). With `opt-level = "s"` it was 2.1 MB; level 3 paints in 25-55 % less time.

## Session without Explorer (same machine, 2 monitors)

Explorer was stopped with its own clean-exit message and the shell restarted with `--session-shell`; 30 s windows with `scripts/Measure-Shell.ps1`. Explorer was restored afterwards.

| Process | Explorer running | Without Explorer (idle) |
|---|---|---|
| `winarchy-shell` | 50 MB, 0.44 % CPU | 72 MB, 0.6 % CPU |
| `komorebi` | 44 MB, 0.6 % | 66 MB, 0.38 % |
| `AutoHotkey64` | 14 MB, 0.22 % | 22 MB, 0.0 % |
| `explorer` | 252 MB, 0.6 % | not running |

In that run the stack without Explorer held about 160 MB against about 360 MB with it. The shell grows because it then draws the desktop and owns the tray. With the dock set to `hide`, a mouse at the bottom edge revealed it listing the open apps.

Measured again on 2026-12-24 with the current version, in a session shell in use for hours, 30 s window. Explorer was not measured again:

| Process | Working set | Private bytes | CPU (% of one core) |
|---|---|---|---|
| `winarchy-shell` | 147 MB | 98 MB | 0.71 |
| `AutoHotkey64` | 33 MB | 10 MB | 0.0 |
| `komorebi` | 14 MB | 18 MB | 0.98 |
| `winarchy-uwphost` (optional, Store apps) | 65 MB | 14 MB | 0.0 |

The first three hold 194 MB, 259 MB with the UWP host. The shell uses more memory than in the first run.

Finding: komorebi in `Cloak` mode aborts when Explorer is absent (`Class not registered`, HRESULT 0x80040154, `MoveContainerToWorkspace`), because `Cloak` goes through Explorer's ImmersiveShell COM server. With the custom shell installed, `komorebi.json` is therefore generated with `window_hiding_behaviour: "Hide"`.

## Copying, archives and file search

`scripts/Measure-Files.ps1` makes its own files, times every tool in turn (interleaved, median of three rounds; 120 searches
each) and removes them. 7-Zip, WinRAR and Everything are measured only if they are installed. It takes about two minutes, most
of it waiting for the copy of Windows and for 7-Zip.

```powershell
pwsh -NoProfile -File scripts\Measure-Files.ps1
```

Measured on an i7-13700K with an NVMe disk, Windows 11, Microsoft Defender on. The small files are 2,100 of 4 KB of text.

| | Winarchy | Others |
|---|---|---|
| Copy the small files | **0.31 s** | `robocopy /MT:16` 0.42 s, Windows 12.5 s |
| Zip the small files | 0.17 s | **7-Zip 0.15 s**, `tar.exe` 0.33 s, WinRAR 0.45 s |
| Zip one 64 MB file, half of it text | **0.17 s** | WinRAR 0.56 s, `tar.exe` 2.76 s, 7-Zip 3.23 s |
| 7z the small files | **1.70 s** | 7-Zip 2.16 s |
| Unzip the small files | **0.24 s** | `tar.exe` 0.44 s, 7-Zip 0.84 s |
| Search every disk, median (p95) | **5 ms (10 ms)** | Everything 51 ms (75 ms) |
| Memory of the index, working set | **303 MB** | Everything 550 MB |

The archives come out the same size within 2 %, except `tar.exe` with the small files (6 % larger).

- Winarchy loses to 7-Zip by about 25 ms zipping the small files. The archive rows are the median of five rounds (`-Only archive -Rounds 5`).
- "Windows" is `SHFileOperation`, the copy of the shell, without its window. Winarchy Files uses its own engine from 200 files up.
- A search is one question with up to 200 answers, asked through each program's own interface, over about 5.5 million names. The Everything rows come from an earlier run the same day.
- Winarchy checks an archive before publishing it, and extracts to a hidden folder that takes its name at the end; both are in its times.
- The copy is timed in a debug build, because its driver is a test.

## Everyday commands

`scripts/Measure-LoadTimes.ps1` times the terminal, the CLI and the last sign-in. `-Theme` applies the current theme again and `-Keys` presses the menu hotkey.

```powershell
pwsh -NoProfile -File scripts\Measure-LoadTimes.ps1 -Theme -Keys
```

Same machine, in normal use:

| | Median |
|---|---|
| `winarchy theme set`, end to end | 1.36 s (1.16-1.90) |
| `winarchy doctor` | 230 ms (212-250) |
| `winarchy theme list` | 22 ms (20-25) |
| Menu, from the hotkey to the window | 24 ms (22-40) |
| Terminal, from launch to the first prompt | 509 ms (496-529) |

PowerShell alone, without a profile, takes 213-310 ms of the terminal time, depending on the load. One earlier menu run did not open it within 3 s; it did not happen again and the cause is unknown.

### Sign-in

Last sign-in after a restart, session shell mode, seconds after Windows accepts the password:

| | Two restarts |
|---|---|
| AutoHotkey (hotkeys) | under 0.1 s |
| Shell (bar, dock, desktop) | 4.5-4.9 s |
| komorebi (tiling) | 6.0-6.3 s |
| First startup app | 11.5-11.9 s |
| Last startup app | 13.5-13.9 s |

In the trace, Windows launches the session shell about 5 s after sign-in; what it does before that is outside Winarchy.

## Hot-path microbenchmarks

```powershell
cd shell
cargo test --release --offline bench_ -- --ignored --nocapture --test-threads=1
```

Median of 15 runs. These are pure CPU functions, so they do not include GDI or DWM time.

| Operation | Time |
|---|---|
| `hit_test`, dock with 30 apps | 16 ns |
| `layout_for`, 30 apps on a 4K monitor at 200% | 88 ns |
| `fill_round_a`, dock pill 608x48 (100%) | 186 us |
| `fill_round_a`, dock pill 1216x96 (200%) | 1.2 ms |

The pill fill is the heaviest primitive. It runs only when the dock changes (hover, animation
tick, new window), never on an idle frame.

## Caveats

- `explorer.exe` also hosts the desktop, file windows and search. It does more than the Winarchy
  shell, so the comparison shows the cost of the whole stock shell, not a like-for-like feature
  match. In this session Explorer was still running for the files it hosts.
- The shell figures come from one live session, not a controlled machine. The CPU number is the
  average over the window, so it moves with what the user is doing.
- Frame time through GDI/DWM and behavior under mixed-DPI hotplug were not
  measured. They need a harness that drives a clean session; `tests/sandbox/` is the place for it.

## Windows Sandbox: before and after installing (coexistence mode)

`tests/sandbox/Start-WinarchySandbox.ps1 -Scenario benchmark -WorkingTree`: clean sandbox (4 GB), Git and PowerShell installed, 60 s settle, 30 s idle sample as baseline; then `install.ps1` without activating the custom shell, 90 s settle, same sample. Explorer keeps running in both, so this measures what Winarchy adds, not the Explorer-less session.

| | Before | After |
|---|---|---|
| Memory in use | 1742 MB | 2015 MB (+273 MB, of which about 133 MB is the installer's own `pwsh` still alive) |
| Processes | 86 | 91 |
| Handles | 39 188 | 42 742 |
| CPU, whole machine, idle | 0.01 % | 0.12 % |
| `install.ps1` wall time | n/a | 956 s (includes downloading and installing the pinned components with winget) |

Resident Winarchy processes after the settle: `winarchy-shell` 14 MB, `komorebi` 33 MB, `AutoHotkey64` 16 MB (63 MB together).

Caveats: one run, one sandbox, no GPU (vGPU disabled), so the numbers show order of magnitude, not variance. The sandbox cannot run the shell as the session shell, so logon time and the Explorer-less saving above are only measured on the real machine.
