# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## What this is

Unofficial Windows port of the macOS [SnowTale](https://github.com/zeyu-snowtale/SnowTale) desktop
snow overlay. The platform and rendering layers are rewritten in Rust against raw Win32
(D3D11 + Direct2D + DirectComposition); the original visuals, physics constants and interaction
ideas are kept. MIT-licensed, with the original copyright preserved in `LICENSE-SnowTale.md`.

Binary crate `snowtale-win`, library crate `snowtale_win` (exists only so the diagnostic binaries
can share the same rendering/windowing modules), plus four diagnostic binaries (`apppath`,
`capture`, `dcomptest`, `update_server`).

## Working agreement

**Never commit or push code unless the user explicitly asks you to.** Making edits is fine;
creating a git commit (or any other repository-visible action) requires clear, explicit permission
in the current request. Do not infer permission from past commits or from the task being finished.

## Build, run, verify

The toolchain is `x86_64-pc-windows-gnu` (rustup) and requires MinGW-w64 binutils for linking and
for `embed-resource`. In cmd, `build.bat` prepends the WinLibs toolchain to `PATH` (plus
`%USERPROFILE%\.cargo\bin`) and runs:

```
cargo build --release --bin snowtale-win
```

In Git Bash, prepend the converted MinGW path yourself; Windows-style `C:\...` entries in `PATH`
break on the colon. `cargo build` builds all four binaries at once.

Run and test the real app (release builds have no console — `windows_subsystem = "windows"` —
so use the log and the flags):

```
cargo run --release --bin snowtale-win -- --seconds 20          # 20s perf sample, writes exe-dir snowtale.log
cargo run --release --bin snowtale-win -- --small --seconds 30  # 600x400 debug window, not full-screen
```

Debug flags: `--count N` (flakes, 1–5000), `--fps N` (5–240), `--full` (cover taskbar too),
`--clear-only`, `--red` (solid red frame), `--no-update` (disable update checks), `--log`
(write a log file), `--stats` / `--no-stats` (show/hide the top-left stats overlay; Debug
builds show it by default, Release builds hide it by default). `--version` logs the build
version and exits.

Logging: Debug builds always append `snowtale.log` next to the exe. Release builds write nothing
by default; `--log` writes `%LOCALAPPDATA%\SnowTale\snowtale.log` instead. `log::Log` also prints
to stdout (visible only in debug builds).

Pure update logic (version comparison, JSON parsing, SHA-256, file swap, single-instance wait) has
unit tests:

```
cargo test --lib
```

The rest is verified manually plus the diagnostic binaries, which build in seconds and exercise the
real `Gfx`/`Surface` code:

```
cargo run --release --bin dcomptest            # 10s 600x400 D3D red probe; `-- d2d` uses D2D green
cargo run --release --bin apppath -- content   # 12s 800x500 full Surface render
cargo run --release --bin capture -- out.bmp   # DXGI Desktop Duplication -> top-down 32bpp BMP
cargo run --bin update_server -- <dir> <port>   # local HTTP server for update E2E tests
```

Update E2E needs a Debug build: `--update-api <loopback url>` and `--update-yes` only exist in
Debug, and Debug builds use a separate single-instance mutex (`...SingleInstance.Debug`) so a test
copy can run alongside the user's release build. Point `--update-api` at a local `latest.json`;
the fake release's asset URL must be HTTPS or loopback HTTP.

`capture` is the way to verify what actually reaches the screen: GDI `CopyFromScreen` misses
DirectComposition content, Desktop Duplication includes it.

## Architecture

One overlay window per monitor, created and shown **before** any graphics objects. `Gfx` is the
device-level singleton (D3D11 device, DXGI device/factory); each `Surface` owns one swap chain,
D2D device context, `WindowTracker`, snow field, snowballs, and all festive entities.

- [src/main.rs](src/main.rs) — app lifetime: monitor enumeration, overlay windows, tray, Ctrl+Alt+Q
  hotkey, single-instance mutex, wndproc, and the frame loop. `App::frame` advances one tick,
  draws every surface, then sleeps on a high-resolution waitable timer. `dt` is clamped to 0.1s.
- [src/render.rs](src/render.rs) — `Gfx`/`Surface`, all D2D/DComp setup and drawing, the festive
  simulation (`step_festive`: meteors, Santa, gift drops, sleigh/plow, buddies, sparkles), tree
  geometry and interaction, snowman decoration, garland drawing, procedural sprites.
- [src/windows.rs](src/windows.rs) — `WindowTracker`: enumerates visible top-level windows via
  `EnumWindows`/DWM, excludes shell/cloaked/tiny/fullscreen windows, and maintains a `Pile` of
  per-column snow heights on every tracked window top and on the ground
  (`GROUND_INDEX = usize::MAX`). Polls at ~20 Hz (`POLL_INTERVAL`); while the left button is held
  it follows only the foreground window every frame so dragged windows shed snow responsively.
- [src/snow.rs](src/snow.rs) — three depth layers; far/mid flakes land on window tops, the near
  layer only on the ground. `Landing`s feed the tracker's piles. Custom xorshift `Rng`; no `rand`.
- [src/balls.rs](src/balls.rs) — balls roll when the cursor moves along a snow band, consume pile
  height (`Consume` -> `tracker.consume`), grow, push each other, fall, stack; a chain of 3+
  becomes a snowman (`decor` 1/2). Balls carry a `Host` (`Ground` or `Window(hwnd)`).
- [src/stats.rs](src/stats.rs) — once-per-second FPS, process CPU/working set, and PDH
  `\GPU Engine(*)\Utilization Percentage` summed over `engtype_3D` counters (thread-local meter).
- [src/update/](src/update/) — update subsystem. `mod.rs` orchestrates `check_for_update`, the
  background worker, and `WM_UPDATE_EVENT`; `json.rs` is the hand-written GitHub release parser;
  `http.rs` is WinHTTP GET/streaming download; `sha256.rs` is CNG hashing; `install.rs` performs
  the running-exe rename, relaunch, rollback, and cleanup. No extra crates.
- [src/single_instance.rs](src/single_instance.rs) — named-mutex guard. `--after-update` retries
  for 15s so the new process starts only after the old one exits and releases the hotkey/tray.
- [src/tray.rs](src/tray.rs) / [src/log.rs](src/log.rs) — tray icon (resource id 1 generated by
  `build.rs`, snowflake fallback), balloon/tooltip updates, and the minimal append-only logger.

### Per-frame order in `Surface::draw`

1. `tracker.poll` (throttled) and buffer shaken-off clumps
2. `balls.update(cursor_local, ...)` and apply collected snow to piles
3. `snow.update(dt, tracker, landings)` and deposit landings into piles
4. `update_clumps`
5. `BeginDraw` → clear transparent, then back-to-front: piles, balls, garlands, trees, buddies,
   plow, meteors, Santa, gifts, sparkles, clumps, flakes → `EndDraw` → `Present(1, 0)`

`Present` returns a raw HRESULT which is logged when non-zero (`DXGI_STATUS_OCCLUDED` is expected
occasionally); draw errors are counted and only the first five are logged.

### Input model (click-through overlay)

The windows are `WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP`
and the wndproc returns `HTTRANSPARENT`, so normal mouse input never reaches them. Interaction is
driven by a global low-level mouse hook (`WH_MOUSE_LL`) on its own thread with its own message
loop. Each frame the render thread publishes `click_targets()` into the `HOOK_BALLS` static; the
hook swallows a left-click only if it lands on one of those circles, and signals
`HOOK_GRAB`/`HOOK_RELEASE`. `App::process_hook` then calls `mouse_down`/`mouse_move`/`mouse_up`,
converting screen coordinates to surface-local by subtracting `surface.rect.left/top`.
Keep the hook callback allocation- and lock-light: it must answer immediately.

### Coordinates and scaling

Everything in `Surface`, `WindowTracker`, snow and balls is **surface-local** (0..width,
0..height). Only the hook and `GetCursorPos` deal in screen coordinates. Window rects are converted
to local during enumeration. Visual sizes scale from `height / 1080` with clamped factors; pile
capacity and tree count also depend on surface size.

### Graphics initialization order — do not reorder

`Surface::new` must go: swap chain → `DCompositionCreateDevice` / target / visual / `Commit` →
D2D factory/device/context → `CreateBitmapFromDxgiSurface` + `SetTarget` → remaining D2D/DWrite
resources. Creating the D2D device/target before the composition target is wired makes `Present`
return success while nothing ever appears (documented in the README). The same order is mirrored
in `src/bin/dcomptest.rs` for isolation.

## Constraints and gotchas

- The `windows` crate is 0.101 with `default-features = false`; every new Win32 API used requires
  adding its feature to `Cargo.toml` `[dependencies.windows].features`.
- Release profile is `lto`, `codegen-units = 1`, `panic = "abort"`, `strip`; there is no console.
  Release builds are silent by default, so use `--log` (writes to LocalAppData) or the diagnostic
  binaries when troubleshooting.
- The app is single-instance via a named mutex (`Local\SnowTaleWin.SingleInstance`; Debug builds
  use `...SingleInstance.Debug` so test copies coexist with a release instance). A second launch
  exits silently.
- Idle throttling reduces the effective FPS from the target (60) to 30 after 60s of no input and
  15 after 5min; while hidden it renders at 30. `reassert_topmost` runs once per stats sample.
- The exe/tray icon and `VERSIONINFO` are resource id 1, generated by `build.rs` into
  `OUT_DIR/snowtale.rc` (embedded with `embed-resource`); if the icon resource is missing, `Tray`
  draws a snowflake icon itself.
- Version identity: `Cargo.toml`'s `version` is the single source of truth, `build.rs` exports it
  as `SNOWTALE_VERSION` and copies its numeric parts into `FILEVERSION`. Release tags must be
  `v{version}`. The first release with the updater is **v0.1.2**; `v0.1.1` users must install it
  manually once.
- Update security: assets are only accepted over HTTPS (loopback HTTP is allowed for Debug tests),
  must have a SHA-256 from the asset `digest` or a `SHA256SUMS` asset, and never install without a
  user confirmation. The build is unsigned; do not add `WinVerifyTrust` assumptions until a
  certificate exists.
- `--update-api` and `--update-yes` are compiled only in Debug and the API URL is limited to
  loopback. `--after-update` is internal, used by the relaunched process.
- Size budget: the release exe must stay ≤ 10 MiB. The updater uses only system `winhttp.dll` and
  `bcrypt.dll`, no new crates.
- Published release assets must never be overwritten. Prefer 2FA/passkeys and GitHub immutable
  releases; a compromised repository can otherwise ship a malicious "update".
- User-facing strings (tray menu, startup error) are Chinese; comments and log lines are English.
  Keep it that way.
- No external simulation/rendering crates: the RNG and sprites are hand-built. Preserve the
  original project's MIT attribution; the original's Kevin MacLeod music (CC BY 4.0) is **not**
  ported, and any future audio must carry its attribution.
- `dist/` holds local release artifacts and is git-ignored.

## Releasing

1. Set `Cargo.toml` `version`, commit, and tag `vX.Y.Z`.
2. Build with `build.bat` (or `cargo build --release --bin snowtale-win`).
3. Create a GitHub Release that is **not** a draft or prerelease, with asset name
   `SnowTale-Windows-x64.exe` (stable, unversioned; the updater also still accepts
   the older `SnowTale-Windows-vX.Y.Z-x64.exe` name). Updating a copy whose file
   name is the old versioned pattern migrates it to the stable name once.
4. Confirm the release asset API exposes a `digest`, or upload a `SHA256SUMS` asset; without
   either, clients fall back to opening the release page instead of auto-installing.
5. Verify a Debug copy can check → download → verify → replace → restart against the local
   `update_server` before publishing. The first real `v0.1.2 → v0.1.3` path is the first true
   update test; `v0.1.1` cannot drive the updater.
