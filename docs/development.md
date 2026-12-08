# Development

[Back to the README](../README.md) · [Features](features.md) · [How it measures](how-it-measures.md)

Strom-Widget is written in Rust with [egui](https://github.com/emilk/egui). The interface uses the
Windows system fonts; no fonts are bundled.

## Build it yourself

You need the stable Rust toolchain (MSVC).

```powershell
git clone https://github.com/Nfinds/strom-widget.git
cd strom-widget
.\build-release.ps1
```

The script builds a release exe with no local paths inside it and puts `Strom-Widget.exe` next to
the script. Plain `cargo build --release` works too.

Check a change with `cargo test` and `cargo clippy --all-targets -- -D warnings`. CI runs both on
every push.

## Rebuild the images

```powershell
Strom-Widget.exe --self-test-screenshots <folder> --demo-data --zoom 2
```

It opens every tab once, saves a PNG of each and exits. It can run next to a running widget, but
reads its data from `%APPDATA%`, so point `APPDATA` at a folder with example data first.
`--demo-data` swaps your ports and programs for example ones and fills the current session with
72 minutes of example readings and one spike.

The pictures in [`docs/img`](img) built from HTML are screenshots of their source pages at the
stated size:

| Image | Source | Size |
|---|---|---|
| `hero.png` | [`docs/hero/hero.html`](hero/hero.html) | 1600 × 860 |
| `tabs.png` | [`docs/hero/tabs.html`](hero/tabs.html) | 1600 × 950 |

The icon is [`assets/icon.svg`](../assets/icon.svg); sizes of 32 px and below in `icon.ico` use
[`assets/icon-small.svg`](../assets/icon-small.svg).

## What is in this repository

| Path | Content |
|---|---|
| `src/main.rs` | The app state, the sensor thread, the window geometry and start-up |
| `src/ui/strip.rs` | The collapsed strip, in the taskbar or in a screen corner |
| `src/ui/flyout.rs`, `chart.rs`, `bars.rs` | The expanded panel: header, tab bar, footer, the power chart and the bar charts |
| `src/ui/live.rs`, `history.rs`, `net.rs`, `system.rs` | One file per tab: Now, History, Network, System & Ports |
| `src/ui/spikes.rs` | The spike details, opened from the Now tab |
| `src/ui/settings.rs`, `summary.rs`, `claude_bar.rs` | The settings page, the session receipt and the questions to Claude |
| `src/power.rs` | The power model: measured and estimated watts, settings |
| `src/sensors.rs` | RAPL, NVML, network, RAM, listening ports and the probe for local web interfaces |
| `src/procs.rs` | All processes with CPU and memory from one Windows call |
| `src/session.rs` | Sessions, spikes, the session index, and saving them continuously |
| `src/daybook.rs` | Energy, cost and network volume per day and hour (`days.json`), and the forecast |
| `src/endsession.rs` | Notices shutdown, sign-out and sleep, so a session says how it ended |
| `src/taskbar.rs` | Docking into the Windows taskbar and the corner placements |
| `src/theme.rs` | Colours, the energy label and the drawn icons |
| `src/claude.rs` | Asking the local Claude CLI, off the UI thread |
| `src/i18n.rs`, `src/autostart.rs` | German and English, start with Windows |
| `src/format.rs` | Money, time and size formatting |
| `src/selftest.rs` | The screenshot self-test and its example data |
| `assets/` | The icon |
| `docs/` | These pages, the images and the sources of the hero and tabs pictures |

## How a release is made

Raise `version` in `Cargo.toml` (through a pull request), then push a tag with the same number:

```powershell
git tag v2.1.2
git push origin v2.1.2
```

GitHub Actions checks that the tag matches `Cargo.toml`, builds the exe with
`build-release.ps1` and publishes it with `SHA256SUMS.txt`.
