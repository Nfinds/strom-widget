<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/img/hero-light.png">
    <img src="docs/img/hero-dark.png" alt="Strom-Widget: what your PC costs, right now. The collapsed taskbar strip and the open panel with live watts, cost per hour, chart and breakdown.">
  </picture>
</p>

<p align="center">
  <a href="https://github.com/Nfinds/strom-widget/actions/workflows/ci.yml"><img src="https://github.com/Nfinds/strom-widget/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <img src="https://img.shields.io/badge/Windows-10_%C2%B7_11-0B0B0C" alt="Windows 10 and 11">
  <img src="https://img.shields.io/badge/portable-3.7_MB_%C2%B7_no_admin-10936B" alt="3.7 MB portable exe, zero admin rights">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-0B0B0C" alt="MIT license"></a>
</p>

**Strom-Widget** is a native Rust/egui power meter for your Windows taskbar. It reads live CPU and
GPU power without admin rights or kernel drivers, models PSU efficiency and monitor sleep, and
shows what your PC costs in watts and money right now.

<p align="center">
  <a href="https://github.com/Nfinds/strom-widget/releases/latest/download/Strom-Widget.exe"><b>Download Strom-Widget.exe</b></a>
  &nbsp;·&nbsp; single ~3.7 MB portable exe &nbsp;·&nbsp; no installer &nbsp;·&nbsp; no admin rights
</p>

- **Real wattage, honest provenance.** Multi-socket CPU RAPL via English PDH counters, multi-GPU
  NVIDIA NVML with universal PDH GPU-engine fallback for AMD/Intel, laptop battery discharge
  metering, 80 PLUS PSU curves, and real DPMS display-sleep awareness — every component marked
  *measured* or *estimated*.
- **Costs, forecasts and exports.** Live ct/h, EU energy class A–G, interactive hover charts with
  session min/avg/max and spike causes, 4-week weekday × hour heatmap, monthly budget alerts, and
  RFC 4180 CSV + JSON exports.
- **System, network and OAuth-safe ports.** Live download/upload speed, daily data volume,
  searchable processes and IPv4/IPv6 listeners, and zero unsolicited background HTTP probes (manual
  **Scan Web UIs** with a 5-layer safety shield so local OAuth callbacks never break).
- **Modular taskbar strip &amp; 7 Nativ+ skins.** Watts pinned on the far left with toggleable
  modules for live cost (`ct/h` &amp; session total), CPU &amp; RAM load, Download/Upload rates, and
  an optional 45-second watt curve — across 7 WCAG 2.1 AA skins (*Obsidian Instrument*, *Silent
  Rail*, *Ultrawide Cockpit* in Dark/Light, plus *EU Energy Label A–G*).
- **Barely there in the taskbar.** Event-driven z-order guard, Windows EcoQoS throttling when
  collapsed, zero bundled third-party fonts, and minimal idle CPU &amp; RAM footprint.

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
  (`RAPL_Package*_PKG`), NVIDIA GPU board power via NVML, and laptop battery discharge via Win32
  battery IOCTL when unplugged.
- **Estimated transparently:** Non-NVIDIA GPUs use Windows PDH `\GPU Engine(*)\Utilization Percentage`
  scaled to your card's idle/max range; mainboard/RAM/SSDs, 80 PLUS PSU conversion loss
  (`Standard` through `Titanium` or `Adapter`), and monitors (scaled by real Windows DPMS state)
  come from your settings. Full breakdown: [how it measures](docs/how-it-measures.md).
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
