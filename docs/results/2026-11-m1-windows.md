# M1 results: Windows

Bench run on 2026-12-05 on the Windows test machine, over SSH, started as an interactive
scheduled task so both engines open real windows in the console session. `rustron-bench --runs 6`,
HML fixture, Rustron host from CI run 47519538073 (`m1-servo-host` at 8680d49, release build),
Electron 44.7.2 (HML's version). Display scaling 100% (96 DPI), one 3440×1440 screen. No games or
other heavy apps were running.

## Report

- OS: Windows 11 (26300)
- CPU: AMD Ryzen 7 7735HS with Radeon Graphics (16 threads)
- RAM: 61.7 GB
- Runs per engine: 6
- Tolerance: 0.05
- Memory kind: private bytes
- Rustron install size: 105.9 MB
- Electron install size: 367.0 MB

| Measure | Rustron | Electron | Result |
|---|---|---|---|
| completed runs | 6.0 | 6.0 | PASS |
| launch to first screen (ms) | 496.0 | 518.0 | PASS |
| scroll frame median (ms) | 20.0 | 20.0 | PASS |
| long frames | 0.0 | 0.0 | PASS |
| typing median (ms) | 16.0 | 33.3 | PASS |
| typing p95 (ms) | 30.9 | 39.9 | PASS |
| JSON round trip (ms) | 38.6 | 28.8 | FAIL |
| sort with localeCompare (ms) | 4.9 | 2.3 | FAIL |
| plain loop (ms) | 71.8 | 84.7 | PASS |
| memory (MB) | 795.0 | 374.2 | FAIL |
| JS errors | 0.0 | 0.0 | PASS |

The bench's Rustron install size counts only `rustron-host.exe`. On Windows the host also needs
ANGLE's `libEGL.dll` and `libGLESv2.dll` next to it (6.6 MB), so the real install is **112.5 MB**
against Electron's 367.0 MB. The bench should count them (M2 packaging).

Scroll frame median is 20.0 ms in both engines: this looks like the frame pacing of the
display/compositor on this machine, not either engine.

## Rendering

Screenshots of HML's game grid in each engine were taken the same day (Rustron through the
host's `RUSTRON_SCREENSHOT` hook, Electron with a window capture). They are kept locally in
`results/screenshots/` and not committed: they show third-party game art from the fixture.

Rustron renders the game grid the same as Electron: custom title bar with the HML logo and
window buttons, "Choose a game" header, search box with its focus ring, "Add a game by folder"
button, settings icon, the "338 games, 23 installed on this PC" count line, and the cover grid
with "Installed" badges and titles. Fonts, colours, spacing and rounded corners match. Rustron's
grid shows 7 columns against Electron's 6 only because the Electron window in the capture had a
native frame and menu bar, leaving less room.

Differences seen:

- The autofocused search box shows its placeholder ("Search games") highlighted as if selected,
  the same as on Linux. Cosmetic; a Servo bug to report.
- Electron draws an overlay scrollbar on the grid; Rustron shows none at rest. Scrolling works.

Neither is breakage a user would notice in normal use.

## Other findings

- ANGLE logs an HLSL compiler warning (`X4000: use of potentially uninitialized variable`) to
  stderr on each run. Harmless, but noisy; silence it in M2.
- Memory is the largest gap: 795 MB private bytes against Electron's 374 MB (2.1×), larger than
  on Linux (1.5× PSS). Recorded for M4.
