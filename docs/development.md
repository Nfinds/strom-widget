# Development

[Back to the README](../README.md) · [Features](features.md) · [How it measures](how-it-measures.md)

Strom-Widget is written in Rust (edition 2021) with [egui](https://github.com/emilk/egui) /
`eframe` (`default-features = false`, `glow` + `accesskit`). **Zero fonts are bundled**:
`epaint_default_fonts` is excluded at build time, and the interface loads Windows system fonts
(`segoeui.ttf` / `seguisb.ttf` with `SegUIVar.ttf` / `segoeuib.ttf` fallback, `CascadiaMono.ttf` /
`consola.ttf`, `seguisym.ttf`) directly from `%WINDIR%\Fonts`.

## Build it yourself

You need the stable Rust toolchain (`x86_64-pc-windows-msvc`).

```powershell
git clone https://github.com/Nfinds/strom-widget.git
cd strom-widget
.\build-release.ps1
```

The script remaps local paths out of the binary and writes `Strom-Widget.exe` next to the script.
Plain `cargo build --release --locked` works too.

## Tests, linting & license compliance

Run the full local verification suite before opening a PR (CI enforces all four checks on Windows):

```powershell
cargo build --locked
cargo test --locked
cargo clippy --all-targets --locked -- -D warnings
cargo deny --locked check licenses
```

- **Unit tests (`cargo test --locked`):** 192 deterministic unit tests (plus 1 `#[ignore]` live HKCU round-trip) covering atomic `.bak`
  storage, all 7 PSU 80 PLUS efficiency curves, GPU `Nvml`/`PdhEstimated`/`IdleOnly` paths,
  battery discharge mode, DPMS scaling, legacy `settings.json` backwards compatibility (including
  `"brand"`/`"brand_light"`/`"graphite"` migration), the 7 Nativ+ skins (`THEMES`), WCAG 2.1 AA
  contrast across all 7 skins (surfaces, semantic/category tokens, soft badges, solid danger/action
  buttons, and EU A–G arrows), `PortFilter` (`All`/`Web`/`Dev`/`Db`) classification and reset,
  dynamic expanded/strip sizing with `1080p@150%` work-area clamping, headless `egui` multi-skin
  smoke rendering, the 5-layer OAuth port-probing shield (including a live loopback zero-probe
  test), UTF-8 `<title>` parsing, multi-socket RAPL filtering, IPv6 formatting, spike detection,
  hysteresis alerts, RFC 4180 CSV + formula-injection safety, JSON export schema, locale
  formatting, Claude CLI path safety, and multi-monitor/HiDPI taskbar geometry. Zero tests touch
  the live HKCU registry or `%APPDATA%\Strom-Widget` (the live HKCU round-trip test is `#[ignore]`).
- **Zero-warning hygiene:** Zero crate-level lint suppressions; `cargo clippy --all-targets --locked -- -D warnings` must pass with 0 warnings.
- **Permissive license policy (`deny.toml` & `THIRD_PARTY_NOTICES.md`):** `deny.toml` enforces a
  strict permissive-only SPDX allowlist (`MIT`, `Apache-2.0`, `BSD-2/3-Clause`, `0BSD`, `ISC`,
  `Zlib`, `Unlicense`, `BSL-1.0`, `Unicode-3.0`) and rejects `OFL-1.1`, `UFL-1.0`,
  `MPL-2.0`, `GPL-*`, `LGPL-*`, and non-OSI licenses. `THIRD_PARTY_NOTICES.md` documents every
  compiled Windows dependency and is published with every release.

## Visual self-test & screenshots

```powershell
.\Strom-Widget.exe --self-test-screenshots <folder> --demo-data --zoom 2
```

- **Auto-isolated `%APPDATA%`:** Before loading settings or spawning threads, `--self-test-screenshots`
  automatically redirects `%APPDATA%` to a temporary directory and deletes it on exit — it never
  reads or modifies your real `%APPDATA%\Strom-Widget` and can run safely beside a live widget.
- **Frozen deterministic demo data:** `--demo-data` disables live hardware polling completely and
  seeds a 72-minute session with a Blender spike, 28 days of history/network data, two archived
  sessions, and IPv4 + IPv6 demo ports.
- **Shot matrix & validation:** Captures 28 PNGs: 15 panel/skin shots (`expanded-live.png`,
  `history.png`, `network.png`, `system-ports.png`, `settings.png`, `summary.png`,
  `claude-open.png`, plus all 4 skin families and light modes), 4 native Direct2D 6-pill strip
  previews (`strip-pills-dark.png`, `strip-pills-light.png`, `strip-pills-minimal.png`,
  `strip-pills-sparkline.png`), and 9 native Direct2D hover card previews (dark & light). Verifies
  dynamic window resizing between `Instrument` (`460×720`), `Rail` (`490×650`), `Cockpit`
  (`730×520`), and `Label` (`460×740`), suppresses stray desktop cursor hover tooltips during
  capture, enforces a 60-second watchdog timeout, and validates every saved PNG on disk (`> 2 KB`,
  valid PNG decoding, expected minimum dimensions and orientation, and non-solid color content)
  before exiting `0`.

## Background footprint benchmarking

Measure idle CPU %, thread wakeups/s, working set, and private memory of a running collapsed
instance with the included PowerShell scripts:

```powershell
powershell -NoProfile -File tools\measure.ps1 -Seconds 30 -Name Strom-Widget
powershell -NoProfile -File tools\threads.ps1 -Seconds 10 -Name Strom-Widget
```

The composite images in [`docs/img`](img) built from HTML are screenshots of their source pages:

| Image | Source | Size |
|---|---|---|
| `hero-dark.png` | [`docs/hero/hero.html`](hero/hero.html) | 1600 × 680 |
| `hero-light.png` | [`docs/hero/hero.html?light`](hero/hero.html) | 1600 × 680 |
| `tabs.png` | [`docs/hero/tabs.html`](hero/tabs.html) | 1600 × 850 |

The sculptural lightning-monolith icon is [`assets/icon.svg`](../assets/icon.svg); sizes of 32 px
and below in `icon.ico` use [`assets/icon-small.svg`](../assets/icon-small.svg).

## What is in this repository

| Path | Content |
|---|---|
| `src/main.rs` | App state, Condvar-driven sensor thread, EcoQoS/WS trim, keyboard shortcuts, and start-up |
| `src/storage.rs` | Atomic durable writes (`sync_all` + `MoveFileExW`), `.bak` fallback recovery, `.corrupt` quarantine, and session ID validation |
| `src/power.rs` | Power model (measured/estimated/battery), 80 PLUS PSU curves, DPMS monitor scaling, and backwards-compatible settings |
| `src/sensors.rs` | Multi-socket PDH RAPL, multi-GPU NVML + PDH GPU Engine fallback, battery IOCTL, RAM/network, IPv4+IPv6 listeners, and 5-layer OAuth-safe Web-UI scanner |
| `src/procs.rs` | Bounds-checked `NtQuerySystemInformation` process sampler (CPU & working set in one syscall) |
| `src/session.rs` | Session energy integration, spike detection, Min/Avg/Max stats, localized reasons, and crash recovery |
| `src/daybook.rs` | Per-day and per-hour energy/cost/network totals (`days.json`) and month/year projections |
| `src/endsession.rs` | Hidden top-level Win32 watcher for `WM_ENDSESSION`, sleep, and `GUID_CONSOLE_DISPLAY_STATE` DPMS notifications |
| `src/taskbar.rs` | Event-driven z-order guardian, PID-verified HWND lookup, per-monitor HiDPI & work-area clamping, and `QueryDisplayConfig` active display detection |
| `src/theme.rs` | Nativ+ 7-skin registry (`Instrument`, `Silent Rail`, `Ultrawide Cockpit`, `EU Energy Label`), Obsidian Dark & Polished Light palettes, legacy migration, dynamic sizing, WCAG 2.1 AA contrast math, `egui::Visuals` sync, and vector micro-icons |
| `src/ui/mod.rs` | UI module wiring, shared `two_columns` Cockpit helper, and graphic meter bars |
| `src/ui/strip.rs` | Three Nativ+ collapsed taskbar strips (Instrument/Label with CPU/RAM mini-bars, Silent Rail capsule, Ultrawide Cockpit with 24-sample mini-sparkline) plus desktop corner mode |
| `src/ui/flyout.rs`, `chart.rs`, `bars.rs` | Four expanded flyout shells (Instrument, Rail with 1–4 dock, Cockpit 44 px command topbar, Label), filled area power chart, decimal/binary bar charts, and weekday × hour heatmap |
| `src/ui/live.rs`, `history.rs`, `net.rs`, `system.rs` | Now (vertical, hairline Rail & 2-col Cockpit), History (CSV/JSON export), Network (filled area chart), and System & Ports (Filter Chips, OAuth-safe badge & Copy/Open tool pairs) |
| `src/ui/spikes.rs`, `settings.rs`, `summary.rs`, `claude_bar.rs` | Spike details, Settings (7-skin selector), Good Night receipt (red shutdown danger semantics), and Claude prompt bar |
| `src/claude.rs` | Safe local `claude.exe` resolution, 90 s timeout, cancelable background runner |
| `src/i18n.rs`, `autostart.rs`, `format.rs` | German/English localization (incl. skin labels & subtitles), per-user HKCU autostart, and locale-aware formatting |
| `src/selftest.rs` | Auto-isolated 28-shot multi-skin + Direct2D strip/hover self-test harness, 60 s watchdog, PNG validator, and frozen demo data |
| `deny.toml`, `THIRD_PARTY_NOTICES.md` | Strict permissive SPDX license policy and compiled dependency notices |
| `tools/` | Live CPU, memory, and thread-wakeup measurement scripts (`measure.ps1`, `threads.ps1`) |
| `assets/`, `docs/` | App icon sources, documentation, and screenshot assets |

## How a release is made

Raise `version` in `Cargo.toml` (through a pull request), then push a tag with the same number:

```powershell
git tag v2.8.0
git push origin v2.8.0
```

GitHub Actions checks that the tag matches `Cargo.toml`, runs `cargo test --locked` and `cargo deny --locked check licenses`, builds the exe with `build-release.ps1`,
and publishes `Strom-Widget.exe`, `SHA256SUMS.txt`, and `THIRD_PARTY_NOTICES.md`.
