# How it measures

[Back to the README](../README.md) · [Features](features.md) · [Development](development.md)

The number in the strip is the whole PC at the wall socket. Every line in the Now tab says whether
its figure is **measured** or **estimated**, and the footer shows the exact active sensor sources.
Everything runs as a normal Windows user by default — no kernel drivers and no administrator
rights (an optional 1-click Admin Mode via Task Scheduler unlocks batched ETW per-app network
rates).

| Part | Source | Type |
|---|---|---|
| Whole-PC wall socket (optional) | Local LAN Smart Plug (**Shelly Gen2/3** `/rpc/Shelly.GetStatus` or **Tasmota** `/cm?cmnd=Status%208`, RFC 1918 / `.local` only) | measured (opt-in) |
| Processor | Multi-socket Windows EMI RAPL (`\Energy Meter(*)\Power` with AMD multi-die deduplication across `RAPL_Package*_PKG`, fallback `*_PP0`/`*_CORE`, `\Power Meter(_Total)\Power`, or concave load curve) | measured (fallback estimated) |
| Graphics card | Multi-GPU NVIDIA NVML (`nvml.dll`), clean-room AMD ADL2 (`atiadlxx.dll`), and Intel IGCL (`ControlLib.dll`) direct board power, utilization and temperature; PDH `\GPU Engine(*)\Utilization Percentage` fallback only when vendor APIs are unavailable | measured (NVML / ADL2 / IGCL) / load-estimated |
| Mainboard, RAM, drives, fans | Rest-of-system setting, or exact measured residual `(Wall - CPU - GPU - Monitors - PSU loss)` when a Smart Plug is active | estimated (or measured via Smart Plug) |
| Power supply loss | 7-point piecewise-linear 80 PLUS efficiency curve (Standard through Titanium, or Laptop/DC adapter) with `<15%` low-load droop at the current DC load | estimated |
| Monitors | Configured monitor wattages scaled by active displays (`QueryDisplayConfig`) and true DPMS display power state (`GUID_CONSOLE_DISPLAY_STATE`) | estimated |
| Disk I/O (telemetry) | English PDH `\PhysicalDisk(_Total)` Read/Write Bytes/sec & `% Disk Time` (clamped `0..=100%`) + per-process `ReadTransferCount`/`WriteTransferCount` via `NtQuerySystemInformation` | measured (Zero-Admin) |
| Laptop / UPS battery | `GetSystemPowerStatus` + `IOCTL_BATTERY_QUERY_STATUS` discharge rate (used directly on battery, zero overhead on desktops) | measured (on battery) |

A second load-only model runs alongside in real time, built purely from CPU and GPU utilization,
and the Now tab shows how far apart the two models are.

## CPU power (language-independent multi-socket EMI RAPL + AMD multi-die dedup)

Strom-Widget opens the English PDH wildcard counter `\Energy Meter(*)\Power` via
`PdhAddEnglishCounterW`, so it works identically on German, English, and all other localized
Windows installations without admin privileges:

1. **Tier 1 — Deduplicated Package RAPL (`RAPL_Package*_PKG`):** Queries physical CPU package count
   via `GetLogicalProcessorInformationEx(RelationProcessorPackage)`. Strips PDH `#N` duplicate
   suffixes, prefers whole-package counters over sub-die/CCD/node aliases, and detects mirrored
   multi-die EMI readings on single-socket AMD chiplet CPUs (within 2% tolerance) so a single
   socket is never double-counted while genuine multi-socket workstations still sum cleanly.
   Explicitly ignores `_Total` (which reports `0 W` on AMD Ryzen 7000 CPUs).
2. **Tier 2 — Core / PP0 RAPL (`*_PP0`, `*_CORE`):** Used only if no package instance is exposed.
3. **Tier 3 — ACPI Power Meter (`\Power Meter(_Total)\Power`):** Fallback for OEM laptops/servers
   exposing ACPI 4.0 power meters.
4. **Tier 4 — Boost-aware CPU utilization curve:** When no energy counter is available (or in
   Estimated mode), CPU draw follows a concave curve
   `idle + (max - idle) * (util / 100)^0.75` over Windows processor performance counters.

## GPU power (NVIDIA, AMD, Intel) and PDH fallback

- **NVIDIA (multi-GPU NVML):** Dynamically loads the user's installed `nvml.dll`, iterates all
  devices (`0..device_count()`), sums board power (`mW -> W`), and reports peak utilization and
  maximum GPU temperature. If NVML is not yet ready at autostart (or resets after a driver update),
  the sampler retries automatically every 60 seconds.
- **AMD Radeon (clean-room ADL2):** Dynamically loads `atiadlxx.dll` (GPUOpen ADL SDK v18 ABI)
  without admin rights to read discrete GPU board power, utilization, and temperature directly from
  the vendor driver.
- **Intel Graphics / Arc (clean-room IGCL):** Dynamically loads `ControlLib.dll` (IGCL v1.1 ABI)
  without admin rights to read GPU power, utilization, and temperature directly when exposed by the
  Intel driver.
- **PDH GPU Engine fallback & on-demand per-PID attribution:** When no vendor telemetry library
  exposes board power, Strom-Widget reads `\GPU Engine(*)\Utilization Percentage` over active 3D,
  Compute, and Video engines grouped per adapter LUID (taking the busiest adapter so an integrated
  GPU is never added on top of a discrete card) to drive the `gpu_idle_w .. gpu_max_w` estimate.
  On desktops with a discrete GPU and an iGPU, the fallback counter stays closed so the iGPU
  (already covered inside CPU RAPL package power) is never double-counted. Per-PID GPU engine
  breakdown (`3D`, `Video Decode`, `Copy`) in the GPU hover card opens PDH on demand only while
  hovered and closes it immediately after.

## Opt-in LAN Smart Plug wall-power hook (Shelly Gen2/3 & Tasmota)

If you own a local smart plug on your LAN, enable **Smart Plug (LAN)** in Settings to measure
true wall-socket watts directly without cloud accounts or external crates:

- **Supported devices:** Shelly Plus / Pro / Gen2 / Gen3 (`/rpc/Shelly.GetStatus`, reading
  `switch:0.apower`, `pm1:0.apower`, `em1:0.act_power`, or `em:0.total_act_power`, including
  chunked HTTP/1.1 transfer encoding) and Tasmota (`/cm?cmnd=Status%208`, reading scalar or
  multi-channel array `StatusSNS.ENERGY.Power`).
- **Strict SSRF & injection firewall:** Accepts only RFC 1918 private LAN IPv4 addresses
  (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`) or `.local` mDNS hostnames, re-validates every
  resolved IP after DNS lookup (blocking DNS rebinding, loopback `127.0.0.0/8`, link-local / cloud
  metadata `169.254.0.0/16`, CGNAT, and public IPs), enforces 1 s timeouts, follows zero redirects,
  and caps responses at 16 KiB.
- **Exact wall-power partition:** When a fresh reading (`<= 15 s` old, `0..=4000 W`) is available
  in Measured mode on AC power, total wall draw equals the smart plug reading (plus monitor
  estimate if monitors are not on the same plug), and the residual
  `Rest + PSU = max(0, Wall - CPU - GPU - Monitors)` is partitioned cleanly so all 5 breakdown rows
  sum exactly to the measured wall watts. If the plug becomes unreachable, polling backs off
  exponentially (`2..60 s`) and Strom-Widget falls back seamlessly to RAPL/NVML/PSU after 15 s.

## 7-point 80 PLUS PSU efficiency curves (`<15%` low-load droop)

DC power (`CPU + GPU + rest of system`) is divided by the PSU's efficiency at the current load
fraction `dc_w / psu_w`. The 7-point curve adds explicit `5%` and `15%` knees to accurately model
standby controller and PFC switching losses at desktop idle while keeping certified 20% / 50% /
100% 80 PLUS anchors exact:

| Profile | 2% | 5% | 10% | 15% | 20% | 50% | 100% |
|---|---:|---:|---:|---:|---:|---:|---:|
| `80+ Standard` | 52% | 64% | 72% | 77% | 80% | 82% | 80% |
| `80+ Bronze` | 56% | 69% | 77% | 82% | 85% | 88% | 85% |
| `80+ Silver` | 60% | 72% | 80% | 84% | 87% | 90% | 87% |
| `80+ Gold` *(default)* | 64% | 76% | 83% | 87% | 89% | 91% | 88% |
| `80+ Platinum` | 68% | 80% | 86% | 90% | 92% | 94% | 90% |
| `80+ Titanium` | 72% | 84% | 90% | 92% | 94% | 96% | 92% |
| `Laptop / DC Adapter` | 72% | 80% | 85% | 88% | 89% | 90% | 88% |

Below 2% load, efficiency tapers smoothly toward the standby controller floor; above 100% rated
load, gentle thermal droop is modeled.

## Disk I/O telemetry (Zero-Admin)

- **System-wide physical disk:** Uses locale-independent English PDH counters
  `\PhysicalDisk(_Total)\Disk Read Bytes/sec`, `\PhysicalDisk(_Total)\Disk Write Bytes/sec`, and
  `\PhysicalDisk(_Total)\% Disk Time` (clamped `0..=100%` so multi-NVMe `_Total` never exceeds
  100%). Poll-gated so zero PDH query opens when the Disk pill is disabled and the panel is closed.
- **Per-process I/O attribution:** Extracted from `ReadTransferCount` and `WriteTransferCount`
  inside the existing single `NtQuerySystemInformation(SystemProcessInformation)` snapshot (zero
  extra syscalls, keyed by `(pid, create_time)` so recycled PIDs never produce bogus deltas).

## Monitors: true DPMS state & active display detection

- **Display power state (DPMS):** Strom-Widget registers for Windows
  `GUID_CONSOLE_DISPLAY_STATE` notifications (zero polling):
  - **Off (`0`):** monitors count `0 W` (and collapsed repaints + z-order checks pause).
  - **Dimmed (`2`):** monitors scale to `50%` of their configured wattage.
  - **On (`1`):** monitors count `100%` — even while watching a movie without touching mouse or
    keyboard.
  If DPMS registration is unavailable, it falls back to `GetLastInputInfo` (10-minute idle cutoff).
- **Connected displays:** `QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS)` detects currently active
  monitors and their friendly names asynchronously (with `EnumDisplayMonitors` fallback) so opening
  the flyout never stalls. Disconnected or disabled displays are excluded automatically, and
  Settings offers a one-click **Use detected** button.

## Laptop & UPS battery mode

On desktops (`BatteryFlag & 128`), battery polling is skipped with zero overhead. On laptops or
UPS-backed machines reporting a battery, Strom-Widget reads `GetSystemPowerStatus` and unprivileged
`IOCTL_BATTERY_QUERY_STATUS` charge/discharge rates:

- **On battery:** Measured battery discharge watts directly represent whole-system draw (including
  built-in display and DC-DC regulation), bypassing ATX PSU conversion loss.
- **On AC:** Shows battery percentage and charging watts as a status badge in the Now tab.

## Getting exact figures

Connect a local **Shelly Gen2/3** or **Tasmota** smart plug in Settings for continuous wall-socket
accuracy — or plug your PC into a meter once, pick your PSU's 80 PLUS tier, and adjust the
rest-of-system value until both numbers match. After that the widget tracks load changes accurately.

## What it cannot see

- **Exact monitor wattage.** Windows does not expose live monitor power draw, so monitor wattage is
  always estimated from the values you enter (scaled by DPMS state and active display count) unless
  measured together via a Smart Plug.
- **Older / unsupported GPU board power.** AMD and Intel GPUs are measured directly via ADL2 /
  IGCL when vendor drivers expose board power; older or unsupported drivers (and many iGPUs) fall
  back to real WDDM PDH GPU engine utilization estimates.
- **Network usage per program (Zero-Admin mode).** By default, Strom-Widget runs without kernel
  ETW and shows active TCP/UDP connection counts per app in the Network hover card. Enabling the
  optional 1-click **Admin Mode** in Settings (Task Scheduler `\Strom-Widget\Elevated`, no
  permanent service) starts a lightweight batched real-time ETW session (`StromWidgetNetEtw`) for
  per-app `MB/s` and system-process icons. CPU, RAM, and Disk I/O per program are always shown
  without admin rights via `NtQuerySystemInformation`.
