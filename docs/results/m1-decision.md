# M1 decision: go on Servo

**Verdict: GO.** Rustron builds the rest of stage 1 on Servo.

The rule (M1 plan, Task 6 Step 4): go if, on Windows, HML renders with no breakage a user would
notice, and `completed runs`, `launch`, `scroll frame median`, `long frames` and `JS errors`
pass. The known must-fix rows (memory, typing p95, JSON, sort) may fail and go to M4.

## Go rows on Windows

| Row | Rustron | Electron | Result |
|---|---|---|---|
| HML renders without visible breakage | yes | | PASS |
| completed runs | 6 | 6 | PASS |
| launch to first screen (ms) | 496 | 518 | PASS |
| scroll frame median (ms) | 20.0 | 20.0 | PASS |
| long frames | 0 | 0 | PASS |
| JS errors | 0 | 0 | PASS |

Details: [Windows results](2026-11-m1-windows.md), [Linux results](2026-11-m1-linux.md).

## M4 input: rows that fail

| Row | Windows (Rustron vs Electron) | Linux (Rustron vs Electron) |
|---|---|---|
| memory | 795 vs 374 MB private bytes (+112%) | 511 vs 346 MB PSS (+48%) |
| JSON round trip | 38.6 vs 28.8 ms (+34%) | 43.8 vs 31.3 ms (+40%) |
| sort with localeCompare | 4.9 vs 2.3 ms (2.1×) | 5.1 vs 1.9 ms (2.7×) |

Typing p95 passes on both (30.9 vs 39.9 ms Windows, 11.9 vs 32.8 ms Linux), so it leaves the
must-fix list.

## Other work this found

- Windows install must ship ANGLE's two DLLs; real size 112.5 MB vs Electron 367.0 MB (M2).
- The host panics under X11/XWayland on Linux (surfman); native Wayland works (M2 window work).
- Servo highlights the autofocused input's placeholder; Rustron shows no overlay scrollbar at rest
  (cosmetic, report upstream).
