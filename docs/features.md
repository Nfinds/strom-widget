# Features

[Back to the README](../README.md) · [How it measures](how-it-measures.md) · [Development](development.md)

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="img/strip-pills-light.png">
    <img src="img/strip-pills-dark.png" width="613" alt="The native 6-pill taskbar strip: Power, CPU, RAM, GPU, Disk, and Network">
  </picture>
</p>

<p align="center">
  <img src="img/hover-power-dark.png" width="260" alt="Power hover card">
  <img src="img/hover-cpu-dark.png" width="260" alt="CPU hover card">
  <img src="img/hover-gpu-dark.png" width="260" alt="GPU hover card">
  <br>
  <img src="img/hover-disk-dark.png" width="260" alt="Disk hover card">
  <img src="img/hover-net-dark.png" width="260" alt="Network hover card">
</p>

The collapsed strip docks into the Windows taskbar (primary or secondary screen) as a native
Win32 Software-Direct2D / DirectWrite 6-pill strip (`0` GPU wakeups while collapsed, live Windows
11 Dark/Light taskbar sync, Win11 centered-taskbar auto-positioning, multi-monitor offset clamping,
and automatic self-healing across cold boots, Explorer restarts, and display changes), or floats in
a screen corner with tabular monospace numerals:

- **Obsidian Instrument & EU Energy Label:** Blitz-Monolith mark, live watts, stacked session cost
  and running time, optional stacked CPU & RAM mini-bars, and chevron.
- **Silent Telemetry Rail:** minimal capsule with a 3 px semantic status edge (green / amber /
  red), live watts, and running `ct/h`.
- **Ultrawide Cockpit:** wider instrument pill with a live filled 24-sample mini-sparkline, live
  watts, running `ct/h` & session cost, and live download rate / CPU %.
- **6 native Direct2D pills & 6 instant hover cards:** Hovering **Power**, **CPU**, **RAM**,
  **GPU**, **Disk I/O**, or **Network** opens a frame-0 warm-cached native Direct2D popover card
  (`<= 90 ms` open, `0 ms` pill-to-pill switch) with a 48-second sparkline, top-5 grouped apps with
  real icons, per-PID GPU engine tags (`3D`, `Video Decode`, `Copy`), Disk Read/Write columns,
  clickable footer jumps, and lazy surface release when closed.
- **Fast zero-flash flyout:** Clicking any pill lifts Windows EcoQoS before waking the UI thread
  and reveals the panel only after the expanded frame is painted.

Click the strip to open the panel; drag it sideways along the taskbar to reposition it, or reset to
**Auto-Position** at any time from Settings or the strip context menu.

## Now

<img align="right" src="img/expanded-live.png" width="300" alt="Now tab: power chart, breakdown per component, session totals and spikes">

The primary figures show wall-socket watts and live cost per hour side by side, accompanied by the
EU energy class badge (`A` below 150 W, +100 W per class up to `G` at 650 W+).

- **Clickable process-linked power chart.** Switch between **15 min**, **1 h**, and **Session**.
  Hover anywhere to scrub with a vertical crosshair and see exact timestamp, total watts, CPU W,
  GPU W, cost/h, and top active apps. Click any bucket to **pin a moment card** directly below the
  chart with the exact active apps (CPU % and RAM) plus a one-click **Ask Claude** link (dismiss
  via `×`, re-click, or `Esc`). Includes X-axis time ticks, a dashed average line, a peak marker
  pill, and high-contrast amber spike highlights.
- **Honest component breakdown & Smart Plug badge.** Splits total draw into processor, graphics
  card, rest of system, monitors (showing DPMS dimmed/off or active monitor count), and PSU loss
  with a segmented overview bar, harmonized 7 px category dots, horizontal meter bars, and crisp
  vector micro-icon badges (`Measured` vs. `Estimated`). When the opt-in LAN Smart Plug is active,
  a **Smart Plug** badge indicates true wall-socket metering with exact `Rest + PSU` partitioning.
  GPU temperature tints amber at `>= 80 °C` and red at `>= 90 °C`, and the footer lists the exact
  active sensor sources (`RAPL`, `NVML`, `ADL2`, `IGCL`, `PDH Est.`, `Battery`, PSU tier &
  efficiency).
- **Adaptive live header & 2-column Cockpit.** On vertical skins (`Instrument` / `Label`), switching
  to secondary tabs collapses live readings into a clickable `175 W · 6.1 ct/h` topbar pill so
  History, Network, System, and Settings keep maximum vertical space. In **Ultrawide Cockpit**, Now
  shows chart, breakdown, active session, monthly budget, latest spike, and action buttons side by
  side without scrolling.
- **Session totals & Min / Avg / Max.** Shows session cost, kWh, average, peak, plus session
  `Min · Avg · Max` total watts and `CPU avg · GPU avg`.
- **High-wattage alert.** Configure an optional watt limit in Settings; sustained draw above the
  limit (3 consecutive samples, clearing below 95% hysteresis) displays an alert banner and tints
  the strip and header.
- **Laptop battery badge.** On battery-powered devices, shows charge percentage and measured
  discharge/charge watts.

<br clear="right">

## History and forecast

<img align="right" src="img/history.png" width="300" alt="History tab: cost per day of the month, average, forecast, budget, heat map by hour and the session list">

Tracks energy and cost per **Day**, **Week**, **Month**, or **Year**, with average lines and period
comparisons.

- **Month & year forecast.** Uses your typical day from the last two weeks plus your hourly pattern
  for the rest of today to project month-end cost.
- **Monthly budget & proactive alerts.** Set a budget in your currency to see progress and pace,
  with an amber badge at `>= 80%` and a red badge at `>= 100%` (actual or projected).
- **When the PC draws power.** A 7 × 24 weekday-by-hour heat map over the last four weeks with
  hover tooltips.
- **Localized sessions & clickable archived charts.** Lists every completed session with duration,
  kWh, cost, average class, and localized end reason (Good night, Sleep, PC shut down, Signed out,
  Widget closed, or Ended unexpectedly). Click any session to open its receipt and frozen session
  chart — including clickable process-linked moment inspection and isolated archived-session
  **Ask Claude** context.
- **CSV & JSON export.** Export daily history as **RFC 4180 CSV** (UTF-8 BOM, locale-aware `;` in
  German / `,` in English, spreadsheet formula-injection safe) or export daily + session history as
  structured **JSON** to your `Downloads` folder (with a one-click **Open folder** link).

<br clear="right">

## Network

<img align="right" src="img/network.png" width="300" alt="Network tab: download and upload now, data volume per day, records">

Live download and upload speeds (anti-VPN `GetIfTable2` aggregation) with an interactive
15-minute sparkline (hover crosshair for exact timestamp and Down/Up rates, clean gap breaks
across pauses `> 10 s`), daily volume bars over a week or month using clean base-2 binary axes
(`8.0 MB/s`, `10.0 GB`), period records (fastest download and busiest day), and active network
adapter name.

In Zero-Admin mode, the Network hover card displays active connection counts per app without
kernel tracing. Enabling the optional 1-click **Admin Mode** in Settings unlocks batched real-time
ETW per-app `MB/s` and system-process icons.

<br clear="right">

## System, Process Manager & Ports (OAuth-safe)

<img align="right" src="img/system-ports.png" width="300" alt="System & Ports tab: detected local web interfaces, all listening ports with process and PID, actionable process manager">

Built for daily power users and developers running local servers, databases, and CLI tools —
without breaking local OAuth callbacks (`rclone`, `gh`, `gcloud`, `wrangler`, etc.).

- **Actionable Process Manager.** Toggle between **Grouped** (by app) and flat **PID** views,
  search simultaneously across processes (name, title, PID, executable path) and listening ports,
  and sort by **RAM**, **CPU**, **Disk**, or **Name** with a calm 6-KPI header (`CPU`, `RAM`,
  `GPU`, `Disk`, `Down`, `Up`). Click any row to expand its inline action drawer:
  - **End Task** and two-click **End Process Tree** (4-second armed confirmation, creation-time
    PID-reuse verification, cycle-safe bottom-up teardown, and hard guards blocking PID `0`, PID
    `4`, Strom-Widget itself, and critical Windows processes such as `csrss`, `lsass`, `wininit`,
    `services`, `winlogon`, and `dwm`).
  - **Priority** selector (`Idle`, `Below normal`, `Normal`, `Above normal`, `High`; `Realtime` is
    intentionally excluded to prevent system input lockups).
  - **Open File Location** launched strictly unelevated at Medium IL (even when Admin Mode is on,
    properly quoting paths with spaces), **Copy PID**, **Copy path**, and one-click **Jump to
    Ports** whenever the process owns listening sockets.
- **Zero background probing.** Port enumeration never runs while the widget is collapsed. Opening
  the System tab passively lists all IPv4 and IPv6 (`[::1]:port`, `[::]:port`) listening TCP
  sockets with zero network packets sent, and passively recognizes common dev servers (Vite,
  Next.js, Ollama, Grafana, ComfyUI, etc.) for one-click opening.
- **Safe on-demand Web-UI scan.** Click **Scan Web UIs** (or enable opt-in auto-scan in Settings,
  default **OFF**) to probe safe local ports through a five-layer safety shield:
  1. Hard process denylist (OAuth CLIs, browsers, IDEs, databases, tunnels, Windows services).
  2. Strict web/dev server allowlist for automatic probing.
  3. Ephemeral port (`>= 49152`) and known OAuth/DB port blocklist.
  4. 15-second continuous `LISTEN` dwell gate for automatic probing.
  5. `HEAD /` first (500 ms timeout), capped 8 KB `GET /` only for `200..=399` `text/html`, and
     socket-lifetime negative caching on bounded worker threads.
- **Filter Chips & tool pairs.** Filter listening ports instantly with interactive category chips
  (**All**, **Web-UIs**, **Dev**, **DBs**) plus a one-click **Reset** link alongside the
  `OAuth-safe` indicator. Each row pairs **Copy** with a direct **Open** button (or calm **DB**
  tag for databases).

<br clear="right">

## Local MCP server (`--mcp`)

Run `Strom-Widget.exe --mcp` from Claude Desktop, Cursor, VS Code, or T3 Code to expose a
newline-delimited JSON-RPC 2.0 stdio MCP server:

- **Zero-cost early exit:** `--mcp` branches before single-instance locking, GUI/OpenGL setup, or
  taskbar threads (~4–5 MB working set, zero conflict with the live widget, zero overhead on normal
  GUI launches).
- **100% read-only & Zero-Admin:** Reads state and history strictly read-only with `.bak` fallback
  (never modifies files or creates `.corrupt`/`.tmp`), performs zero active port probing, and never
  mutates processes.
- **5 tools:** `get_overview`, `list_processes`, `list_ports`, `get_spikes`, and `get_history`
  (including per-minute `top` apps for archived sessions).

## Spikes, sessions and the receipt

- **Spikes.** Power rises of at least 60 W and 35% above the two-minute rolling median baseline
  record a spike with extra Wh, extra cost, CPU/GPU delta, foreground app, and top busy programs.
- **Atomic crash-safe persistence.** Settings, `current.json`, `days.json`, and session archives
  are written atomically (`sync_all` + Win32 `MoveFileExW` write-through + `.bak` fallback and
  `.corrupt` quarantine) so power cuts never wipe history.
- **Clean session boundaries.** Sleep, shutdown, restart, and sign-out end sessions cleanly;
  sessions survive hard power-offs with at most ~30 s lost.
- **Good night.** Closes the running session and displays a receipt with clickable frozen session
  chart, kWh, cost, 4 h/day monthly projection, peak, spikes, top CPU programs, a clear red one-way
  consequence banner, and a solid coral-red **Shut down PC (60 s)** danger button
  (`%SystemRoot%\System32\shutdown.exe`, two-click confirm + instant cancel). Destructive actions
  stay strictly red while routine footer actions remain calm neutral.

## Settings, themes & shortcuts

<img align="right" src="img/settings.png" width="300" alt="Settings: position, tariff, monitors, smart plug, size, language, currency">

Configure your setup directly in the Settings tab:

- **Tariff, budget & alerts:** electricity price (`35`, `0,35`, `35 ct`, `$0.17`), monthly budget,
  and optional high-wattage alert threshold.
- **Hardware model & LAN Smart Plug:** measurement mode (Measured vs. Estimated), 80 PLUS PSU
  efficiency tier (`Standard` through `Titanium` + `Laptop / DC Adapter`), PSU rated wattage,
  rest-of-system watts, detected active displays with one-click **Use detected** sync, and opt-in
  local LAN **Smart Plug** (`Shelly Gen2/3` or `Tasmota`, private LAN IPv4 / `.local` host,
  non-blocking **Test** button, and "Monitors share this smart plug" toggle).
- **7 Nativ+ skins across 4 layouts (WCAG 2.1 AA verified `>= 4.5:1`):**
  - **Obsidian Instrument (`instrument` / `instrument_light`)** — `460 × 720` default vertical
    panel in deep cool obsidian (`#090B10` → `#10131A` → `#171B24`) or polished light
    (`#F4F6F9` / `#FFFFFF`), adaptive topbar live pill, graphic breakdown bars, and CPU/RAM
    mini-bar taskbar strip.
  - **Silent Telemetry Rail (`rail` / `rail_light`)** — `490 × 650` calm continuous surface with
    1 px hairlines (zero card cages), edge-to-edge area chart, bottom 4-tab keyboard dock
    (`1`–`4`), and minimal status-edge capsule strip.
  - **Ultrawide Cockpit (`cockpit` / `cockpit_light`)** — `730 × 520` zero-scroll 2-column
    workspace across every tab, centered inline command topbar, live mini-sparkline taskbar strip,
    and automatic work-area clamping on `1080p@150%` (`1280 × 720` logical) and smaller displays.
  - **Energy label EU A–G (`label`)** — `460 × 740` classic EU efficiency scale (`A`–`G`) and
    pointed class arrows refined with Nativ+ obsidian surfaces, graphic breakdown bars, and red
    danger semantics.
  - Existing `settings.json` files migrate automatically (`"brand"` → `"instrument"`,
    `"brand_light"` → `"instrument_light"`, `"label"` → `"label"`, and retired legacy skins fall
    back cleanly to `"instrument"`).
- **Strip presets, 6-pill toggles & optional Admin Mode:** 3 one-click taskbar strip presets
  (**All-in-One**, **Compact**, **Minimal**), individual toggles for Cost, CPU/RAM, GPU, **Disk**,
  Network, and Sparkline, **Auto-Position** reset, and an optional 1-click **Admin Mode** toggle
  backed by Windows Task Scheduler (`\Strom-Widget\Elevated`, no permanent service, no kernel
  driver) for batched real-time ETW per-app network `MB/s` and system-process icons.
- **Placement & behavior:** main or secondary taskbar (with centered Win11 auto-position, drag, or
  10 px offset controls), desktop corners (`tr`, `tc`, `br`), compact `XS`/`M` size, collapsed
  opacity, English/German, Euro/USD, DPMS monitor standby, OAuth-safe auto-probe toggle (default
  OFF), always on top, and per-user Start with Windows.
- **Keyboard shortcuts (when expanded):** `1`–`6` switch tabs (`Now`, `History`, `Network`,
  `System`, `Settings`, `Spikes`), `Ctrl+K` toggles the Claude prompt bar, and `Esc` dismisses a
  pinned chart moment / Claude drawer or collapses the panel.

**Optional: ask Claude.** If the [Claude CLI](https://docs.claude.com/en/docs/claude-code) is
installed and signed in, you can ask questions about your live session, an archived session, a
pinned chart moment, RAM usage, or a specific spike via `Ctrl+K` or the quick buttons. The widget
resolves `claude.exe` safely (never from the download folder or CWD), enforces a 90 s timeout with
instant cancel, and stores no API keys.

<br clear="right">
