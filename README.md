<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/img/hero-light.png">
    <img src="docs/img/hero-dark.png" alt="Strom-Widget: what your PC costs, right now. The collapsed taskbar strip and the open panel with live watts, cost per hour, chart and breakdown.">
  </picture>
</p>

<p align="center">
  <a href="https://github.com/Nfinds/strom-widget/actions/workflows/ci.yml"><img src="https://github.com/Nfinds/strom-widget/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <img src="https://img.shields.io/badge/Windows-10_%C2%B7_11-0B0B0C" alt="Windows 10 and 11">
  <img src="https://img.shields.io/badge/portable-4.0_MB_%C2%B7_no_admin-10936B" alt="4.0 MB portable exe, zero admin default">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-0B0B0C" alt="MIT license"></a>
</p>

**Strom-Widget** is a native Rust + Win32 Direct2D/egui power and telemetry monitor for your
Windows taskbar. It reads live CPU and multi-vendor GPU power (NVIDIA NVML, AMD ADL2, Intel IGCL)
without admin rights or kernel drivers, models PSU efficiency and monitor sleep, and offers an
optional one-click Admin Mode for real-time per-app network rates.

<p align="center">
  <a href="https://github.com/Nfinds/strom-widget/releases/latest/download/Strom-Widget.exe"><b>Download Strom-Widget.exe</b></a>
  &nbsp;·&nbsp; single ~4.0 MB portable exe &nbsp;·&nbsp; no installer &nbsp;·&nbsp; zero-admin default
</p>

- **Real wattage, honest provenance.** Multi-socket CPU RAPL via English PDH counters (with
  exponential backoff and sleep/wake recovery), multi-vendor GPU telemetry (NVIDIA NVML, clean-room
  AMD ADL2, Intel IGCL, plus PDH fallback), laptop battery discharge metering, 80 PLUS PSU curves,
  and real DPMS display-sleep awareness — every component marked *measured* or *estimated*.
- **Native Direct2D taskbar pills &amp; 5 live hover cards.** Minimalist Win32 Software-Direct2D /
  DirectWrite pill strip (`0` GPU wakeups while collapsed, live Win11 Dark/Light taskbar sync, 3
  one-click strip presets). Hovering **Power**, **CPU**, **RAM**, **GPU**, or **Network** opens
  crisp native popover cards with 48-second sparklines, top-5 grouped apps with real icons, per-PID
  GPU engine tags (`3D`, `Video Decode`, `Copy`), and clickable jump actions.
- **Costs, forecasts and exports.** Live ct/h, EU energy class A–G, interactive hover charts with
  session min/avg/max and spike causes, 4-week weekday × hour heatmap, monthly budget alerts, and
  RFC 4180 CSV + JSON exports.
- **System, network and optional 1-click Admin Mode.** Anti-VPN `GetIfTable2` network throughput,
  daily data volume, searchable processes and IPv4/IPv6 listeners, zero unsolicited background HTTP
  probes (manual **Scan Web UIs** with a 5-layer safety shield), and an optional one-click **Admin
  Mode** toggle in Settings via Windows Task Scheduler (`\Strom-Widget\Elevated`, no permanent
  service, no kernel driver) unlocking real-time ETW per-app `MB/s` and system-process icons while
  keeping external URLs and folders unelevated (Medium IL).
- **Barely there in the taskbar.** Event-driven z-order guard, Software-Direct2D collapsed strip
  (`~8–12 MB` working set when collapsed), lazy hover surface release, Windows EcoQoS throttling,
  and zero bundled third-party fonts.

<p align="center"><img src="docs/img/tabs.png" alt="The Now, History and System tabs of the open panel side by side"></p>

## Measured footprint

Collapsed taskbar strip on Windows 11 (AMD Ryzen 7 7700X + NVIDIA RTX 4070 Ti SUPER, dual 3440×1440
displays, measured over 30 s with [`tools/measure.ps1`](tools/measure.ps1)):

| Metric | v2.2.0 | v2.3.0 | Change |
|---|---:|---:|---:|
| Portable release binary | 4.99 MB | **3.56 MB** | −28.7 % |
| Idle CPU (all cores, 30 s) | 0.039 % | **0.003 %** | −92.3 % |
| Thread wakeups / sec (30 s) | 67.9 / s | **14.3 / s** | −78.9 % |
| Working set (collapsed) | 92.7 MB | **10.6 MB** | −88.6 % |
| Private commit | 471.4 MB | **102.5 MB** | −78.3 % |
| Background probes to OAuth port `53682` | active `GET /` | **0** | eliminated |

<details>
<summary><b>Install, verify and remove</b></summary>

1. Download [`Strom-Widget.exe`](https://github.com/Nfinds/strom-widget/releases/latest) and run
   it. It docks into the taskbar automatically (no installer, no admin prompt, no kernel driver).
2. **SmartScreen:** Because the exe is not code-signed, Windows may warn on first launch. Click
   **More info**, then **Run anyway**.
3. **Verify:** Releases are built by GitHub Actions from this repository; `SHA256SUMS.txt` and
   `THIRD_PARTY_NOTICES.md` ship alongside the binary.
4. **Remove:** Quit the widget and delete `Strom-Widget.exe` and `%APPDATA%\Strom-Widget`.

</details>

<details>
<summary><b>How it measures &amp; what stays local</b></summary>

- **Measured without admin:** CPU package power via Windows PDH `\Energy Meter(*)\Power`
  (`RAPL_Package*_PKG`), GPU board power via NVIDIA NVML, clean-room AMD ADL2 (`atiadlxx.dll`), and
  Intel IGCL (`ControlLib.dll`), plus laptop battery discharge via Win32 battery IOCTL when
  unplugged.
- **Estimated transparently:** Older or unsupported GPUs without vendor power APIs fall back to
  Windows PDH `\GPU Engine(*)\Utilization Percentage` scaled to your card's idle/max range;
  mainboard/RAM/SSDs, 80 PLUS PSU conversion loss (`Standard` through `Titanium` or `Adapter`), and
  monitors (scaled by real Windows DPMS state) come from your settings. Full breakdown:
  [how it measures](docs/how-it-measures.md).
- **Optional 1-click Admin Mode (ETW):** By default everything runs unelevated without kernel
  drivers (network hover card shows active connection counts). Toggling **Admin Mode** in Settings
  registers a Windows Task Scheduler entry (`\Strom-Widget\Elevated`, no permanent service) to run
  a lightweight real-time ETW network session for per-app `MB/s` and system-process icons. External
  URLs and folders still launch unelevated at Medium IL.
- **Local-only privacy:** Settings, daily totals and sessions live in `%APPDATA%\Strom-Widget`
  with atomic durable writes and `.bak` recovery. Nothing is sent to the internet; local HTTP
  probing never runs in the background and only probes allowlisted dev servers on demand (never
  ephemeral/OAuth ports). If you use **Ask Claude**, it calls the local `claude` CLI on your PC.

</details>

<details>
<summary><b>All views, keyboard shortcuts &amp; themes</b></summary>

- **Now:** Live watts, ct/h, EU class A–G, interactive hover power chart (15 min / 1 h / Session),
  measured vs. estimated split bar, session min/avg/max, spike list, and optional high-wattage
  alert threshold.
- **History:** Day, week, month and year cost bars, 14-day hourly-profile month forecast, monthly
  budget alert (`>= 80 %` amber, `>= 100 %` red), 4-week weekday × hour heatmap, archived sessions,
  and one-click CSV + JSON export.
- **Network:** Live download/upload speed with binary base-2 chart ticks, gap breaks, and daily
  data volume.
- **System &amp; Ports:** Live search across ports and processes, IPv4 + IPv6 listeners, passive
  dev-server hints, on-demand **Scan Web UIs**, copy URL/PID, and RAM / CPU / Name process sorting.
- **Shortcuts &amp; Skins:** `Esc` collapses the panel; `1`–`6` switch tabs. Includes 7 skins —
  *Obsidian Instrument*, *Silent Rail*, *Ultrawide Cockpit* (each in Dark &amp; Light) and *Energy
  Label (EU A–G)* — with modular taskbar strip toggles, all verified to WCAG 2.1 AA (`>= 4.5:1`),
  in German and English. Full visual tour: [features](docs/features.md).

</details>

<details>
<summary><b>Build from source &amp; license compliance</b></summary>

Requires Rust (MSVC) on Windows:

```powershell
cargo test --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
.\build-release.ps1
```

Every compiled Windows dependency (154 crates) is strictly permissive (zero `GPL`, `LGPL`, `MPL-2.0`,
`OFL-1.1` or `UFL-1.0` crates; zero bundled font binaries), enforced by [`deny.toml`](deny.toml)
and documented in [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md). Architecture map, self-test
screenshots and release steps: [development](docs/development.md).

</details>

<p align="center"><img src="assets/icon.svg" width="68" alt="Strom-Widget sculptural lightning monolith with emerald core"><br>MIT · Made by <a href="https://github.com/Nfinds">Nfinds</a></p>
