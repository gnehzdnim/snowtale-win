# SnowTale for Windows (port)

A Windows port of the macOS [SnowTale](https://github.com/zeyu-snowtale/SnowTale)
desktop snow overlay, written in Rust with DirectComposition + Direct2D.

## Features

- Transparent, click-through, always-on-top overlay covering the work area
- 1000 snowflakes in three depth layers with wind sway
- Snow accumulates on ordinary window tops and along the taskbar top edge;
  fast window drags shake it off
- Snowballs roll along snow bands as the cursor moves, collect snow and grow,
  push each other, fall off window edges, can be grabbed and thrown with the
  mouse, and three-ball stacks turn into decorated snowmen
- String lights under the screen top and on window tops (twinkling, brighter
  near the cursor)
- Two Christmas trees standing on the ground snow, with gifts and a glowing
  star; clicking a tree shakes it
- Occasional shooting stars; Santa's sleigh crosses the sky and drops
  clickable gifts
- An automatic snowplow periodically clears the snowiest window
- Two desktop buddies (puppy and penguin) walking the bottom edge; drag them
  around and they float down on a parachute
- Tray icon, Ctrl+Alt+Q to quit, idle frame-rate drop, live FPS/CPU/GPU/memory
  readout in the log and on screen

## Controls

- **Ctrl+Alt+Q** – quit
- Tray icon: left click pause/resume, right click menu
- Move the cursor along a window's snow band to roll a snowball; press on a
  snowball to grab it and release to throw it
- Click a dropped gift to collect it; click a tree to shake it

## Build

Requires `rustup` with the GNU toolchain and the WinLibs mingw64 binutils.
Double-click `build.bat`, or:

```
cargo build --release --bin snowtale-win
```

The exe is `target/release/snowtale-win.exe` (no runtime dependencies).

## Debug flags

`--seconds N` auto-quit, `--count N` flake count, `--fps N` target frame rate,
`--small` render into a small window, `--full` cover the whole monitor
(including taskbar), `--clear-only` skip drawing, `--red` solid red test frame.

## Architecture

| File | Purpose |
|---|---|
| `src/main.rs` | window/class, tray, hotkeys, mouse hook thread, frame loop |
| `src/render.rs` | D3D11/D2D/DComp surfaces and all drawing |
| `src/snow.rs` | snowflake simulation, landing on snow surfaces |
| `src/windows.rs` | window enumeration, piles, ground pile, occlusion |
| `src/balls.rs` | rolling / falling / stacked snowballs |
| `src/stats.rs` | FPS, process CPU/memory, GPU via PDH |
| `src/tray.rs` | generated tray icon |

Important: keep the DirectComposition/Direct2D initialization order in
`Surface::new`. Creating the D2D device/target before the composition target
is wired up yields a window that Present reports as successful but that never
shows anything.
