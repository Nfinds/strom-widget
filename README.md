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

**Strom-Widget** is a native Rust + Win32 Direct2D/egui power, process, and system telemetry
monitor for your Windows taskbar. It measures live CPU and multi-vendor GPU power (NVIDIA NVML,
AMD ADL2, Intel IGCL) — plus optional true wall-socket watts via a local LAN smart plug — without
admin rights or kernel drivers, models 7-point 80 PLUS PSU droop and DPMS display sleep, and ships
a built-in read-only `--mcp` stdio server for AI coding agents.

<p align="center">
  <a href="https://github.com/Nfinds/strom-widget/releases/latest/download/Strom-Widget.exe"><b>Download Strom-Widget.exe</b></a>
  &nbsp;·&nbsp; single ~4.0 MB portable exe &nbsp;·&nbsp; no installer &nbsp;·&nbsp; zero-admin default
</p>

- **Real wattage, honest provenance &amp; opt-in LAN Smart Plug.** Multi-socket CPU RAPL via English
  PDH counters (with AMD multi-die deduplication, exponential backoff, and sleep/wake recovery),
  multi-vendor GPU telemetry (NVIDIA NVML, clean-room AMD ADL2, Intel IGCL, plus PDH fallback),
  laptop battery discharge metering, 7-point `<15%` low-load PSU droop curves, and real DPMS
  display-sleep awareness — plus an optional local LAN Smart Plug hook (**Shelly Gen2/3** &amp;
  **Tasmota**, locked down by an RFC 1918 + `.local` SSRF firewall with exact `Rest + PSU`
  partitioning). Every component is marked *measured* or *estimated*.
- **Self-healing taskbar strip, 6 Direct2D pills &amp; 6 instant hover cards.** Minimalist Win32
  Software-Direct2D / DirectWrite pill strip (`0` GPU wakeups while collapsed, live Win11 Dark/Light
  taskbar sync, Win11 centered-taskbar auto-positioning, multi-monitor offset clamping, and
  automatic cold-boot / Explorer-restart self-healing). Hovering **Power**, **CPU**, **RAM**,
  **GPU**, **Disk I/O**, or **Network** opens frame-0 warm-cached popover cards (`<= 90 ms` open,
  `0 ms` pill-to-pill switch) with 48-second sparklines, top-5 grouped apps with real icons,
  per-PID GPU engine tags (`3D`, `Video Decode`, `Copy`), and fast zero-flash flyout open.
- **Clickable process-linked timeline &amp; forecasts.** Live ct/h, EU energy class A–G, interactive
  hover &amp; click-to-pin power charts (Live and archived session receipts) showing the top active
  apps at any timestamp (plus one-click **Ask Claude** on pinned moments), 4-week weekday × hour
  heatmap, monthly budget alerts, and RFC 4180 CSV + JSON exports.
- **Actionable Process Manager, OAuth-safe Ports &amp; optional 1-click Admin Mode.** Searchable
  **Grouped | PID** process manager with live **RAM / CPU / Disk / Name** sorting, safe **End
  Task**, two-click **End Process Tree** (creation-time verified with hard OS &amp; self-PID
  guards), safe process **Priority** (`Idle`..`High`), unelevated **Open File Location**, and
  one-click **Jump to Ports**. Anti-VPN `GetIfTable2` network throughput, IPv4/IPv6 passive TCP
  listeners (zero background HTTP probes, 5-layer safety shield), and optional 1-click **Admin
  Mode** via Task Scheduler (`\Strom-Widget\Elevated`) for batched real-time ETW per-app `MB/s` and
  system-process icons.
- **Built-in read-only local MCP server (`--mcp`).** Early-exit JSON-RPC 2.0 stdio server (~4–5 MB
  RAM, zero GUI/taskbar conflict, 100% Zero-Admin, 100% read-only) exposing 5 structured tools
  (`get_overview`, `list_processes`, `list_ports`, `get_spikes`, `get_history`) to Claude Desktop,
  Cursor, VS Code, or T3 Code.
- **Barely there in the taskbar.** Event-driven z-order guard, Software-Direct2D collapsed strip
  (`~8–12 MB` working set when collapsed), lazy hover surface release, Windows EcoQoS throttling,
  and zero bundled third-party fonts.

<p align="center"><img src="docs/img/tabs.png" alt="The Now, History and System tabs of the open panel side by side"></p>

## Local MCP server (`--mcp`)

Connect AI agents (Claude Desktop, Cursor, T3 Code, or any MCP stdio client) directly to your live
telemetry and power history — strictly **read-only**, **Zero-Admin**, **OAuth-safe**, and running
cleanly alongside the docked GUI widget:

```json
{
  "mcpServers": {
    "strom-widget": {
      "command": "C:\\Path\\To\\Strom-Widget.exe",
      "args": ["--mcp"]
    }
  }
}
```

Exposed read-only tools:

| Tool | What it returns |
|---|---|
| `get_overview` | Live CPU, RAM, Disk I/O, Network, current/estimated watts, EU class, active session, today's totals, and monthly cost projection |
| `list_processes` | Running processes (grouped or per-PID) sorted by `ram`, `cpu`, `disk`, or `name` with optional filter and live CPU % / Disk Read &amp; Write B/s |
| `list_ports` | Strictly passive IPv4 + IPv6 TCP listening ports (`all`, `web`, `dev`, `db`; `oauth_safe: true`, zero network packets sent) |
| `get_spikes` | Recorded power spikes with extra Wh, extra cost, CPU/GPU delta, foreground app, and top apps (current session or archived `session_id`) |
| `get_history` | Daily/weekly/monthly/yearly totals and projections, session list, or per-minute timeline with embedded top apps for a specific `session_id` |

## Measured footprint

Collapsed taskbar strip on Windows 11 (AMD Ryzen 7 7700X + NVIDIA RTX 4070 Ti SUPER, dual 3440×1440
displays, measured over 30 s with [`tools/measure.ps1`](tools/measure.ps1)):

| Metric | v2.2.0 | v2.3.0+ | Change |
|---|---:|---:|---:|
| Portable release binary | 4.99 MB | **~4.0 MB** | single static exe |
| Idle CPU (all cores, 30 s) | 0.039 % | **0.003 %** | −92.3 % |
| Thread wakeups / sec (30 s) | 67.9 / s | **14.3 / s** | −78.9 % |
| Working set (collapsed) | 92.7 MB | **~10.6 MB** | −88.6 % |
| Private commit | 471.4 MB | **~102.5 MB** | −78.3 % |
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
  (`RAPL_Package*_PKG` with AMD multi-die deduplication), GPU board power via NVIDIA NVML,
  clean-room AMD ADL2 (`atiadlxx.dll`), and Intel IGCL (`ControlLib.dll`), physical Disk I/O via
  English PDH `\PhysicalDisk(_Total)` counters, plus laptop battery discharge via Win32 battery
  IOCTL when unplugged.
- **Optional LAN Smart Plug:** Enabling **Smart Plug (LAN)** in Settings polls a local **Shelly
  Gen2/3** or **Tasmota** plug over HTTP on RFC 1918 private IPs or `.local` mDNS hostnames only
  (strict post-DNS private-IP check, 16 KiB response cap, zero redirects) to replace estimated
  wall-socket total watts with true measured wall power while keeping exact `Rest + PSU` breakdown.
- **Estimated transparently:** Older or unsupported GPUs without vendor power APIs fall back to
  Windows PDH `\GPU Engine(*)\Utilization Percentage` scaled to your card's idle/max range;
  mainboard/RAM/SSDs, 7-point 80 PLUS PSU conversion loss (`Standard` through `Titanium` or
  `Adapter`, with `<15%` low-load droop), and monitors (scaled by real Windows DPMS state) come
  from your settings. Full breakdown: [how it measures](docs/how-it-measures.md).
- **Optional 1-click Admin Mode (ETW):** By default everything runs unelevated without kernel
  drivers (network hover card shows active connection counts). Toggling **Admin Mode** in Settings
  registers a Windows Task Scheduler entry (`\Strom-Widget\Elevated`, no permanent service) to run
  a lightweight batched real-time ETW network session for per-app `MB/s` and system-process icons.
  External URLs and folders still launch unelevated at Medium IL.
- **Local-only privacy:** Settings, daily totals and sessions live in `%APPDATA%\Strom-Widget`
  with atomic durable writes and `.bak` recovery. Nothing is sent to the internet; local HTTP
  probing never runs in the background and only probes allowlisted dev servers on demand (never
  ephemeral/OAuth ports). If you use **Ask Claude**, it calls the local `claude` CLI on your PC.

</details>

<details>
<summary><b>All views, keyboard shortcuts &amp; themes</b></summary>

- **Now:** Live watts (including Smart Plug wall-power badge when active), ct/h, EU class A–G,
  interactive hover &amp; click-to-pin power chart (15 min / 1 h / Session) with process-linked
  moment inspection, measured vs. estimated split bar, session min/avg/max, spike list, and
  optional high-wattage alert threshold.
- **History:** Day, week, month and year cost bars, 14-day hourly-profile month forecast, monthly
  budget alert (`>= 80 %` amber, `>= 100 %` red), 4-week weekday × hour heatmap, archived sessions
  with clickable process-linked frozen charts, and one-click CSV + JSON export.
- **Network:** Live download/upload speed with binary base-2 chart ticks, gap breaks, and daily
  data volume.
- **System &amp; Ports:** Live search across ports and processes, IPv4 + IPv6 listeners, passive
  dev-server hints, on-demand **Scan Web UIs**, copy URL/PID, and full actionable process manager
  (**Grouped | PID**, **RAM / CPU / Disk / Name** sort, End Task, 2-click End Tree, Priority,
  unelevated Open File Location, Jump to Ports).
- **Shortcuts &amp; Skins:** `Esc` dismisses pinned moments / Claude drawer or collapses the panel;
  `1`–`6` switch tabs. Includes 7 skins — *Obsidian Instrument*, *Silent Rail*, *Ultrawide Cockpit*
  (each in Dark &amp; Light) and *Energy Label (EU A–G)* — with modular 6-pill taskbar strip
  toggles, all verified to WCAG 2.1 AA (`>= 4.5:1`), in German and English. Full visual tour:
  [features](docs/features.md).

</details>

<details>
<summary><b>Build from source &amp; license compliance</b></summary>

Requires Rust (MSVC) on Windows:

```powershell
cargo test --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
.\build-release.ps1
```

Every compiled Windows dependency is strictly permissive (zero `GPL`, `LGPL`, `AGPL`, `MPL-2.0`,
`OFL-1.1` or `UFL-1.0` crates; zero bundled font binaries), enforced by [`deny.toml`](deny.toml)
and documented in [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md). Architecture map, self-test
screenshots and release steps: [development](docs/development.md).

</details>

<p align="center"><img src="assets/icon.svg" width="68" alt="Strom-Widget sculptural lightning monolith with emerald core"><br>MIT · Made by <a href="https://github.com/Nfinds">Nfinds</a></p>
