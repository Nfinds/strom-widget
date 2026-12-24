# How it measures

[Back to the README](../README.md) · [Features](features.md) · [Development](development.md)

The number in the strip is the whole PC at the wall socket. Every line in the Now tab says whether
its figure is **measured** or **estimated**, and the footer shows the exact active sensor sources.
Everything runs as a normal Windows user by default — no kernel drivers and no administrator
rights (an optional 1-click Admin Mode via Task Scheduler unlocks ETW per-app network rates).

| Part | Source | Type |
|---|---|---|
| Processor | Multi-socket Windows EMI RAPL (`\Energy Meter(*)\Power` summing `RAPL_Package*_PKG`, fallback `*_PP0`/`*_CORE`, `\Power Meter(_Total)\Power`, or concave load curve) | measured (fallback estimated) |
| Graphics card | Multi-GPU NVIDIA NVML (`nvml.dll`), clean-room AMD ADL2 (`atiadlxx.dll`), and Intel IGCL (`ControlLib.dll`) direct board power, utilization and temperature; PDH `\GPU Engine(*)\Utilization Percentage` fallback only when vendor APIs are unavailable | measured (NVML / ADL2 / IGCL) / load-estimated |
| Mainboard, RAM, drives, fans | The rest-of-system value in your settings | estimated |
| Power supply loss | Piecewise-linear 80 PLUS efficiency curve (Standard through Titanium, or Laptop/DC adapter) at the current DC load | estimated |
| Monitors | Configured monitor wattages scaled by active displays (`QueryDisplayConfig`) and true DPMS display power state (`GUID_CONSOLE_DISPLAY_STATE`) | estimated |
| Laptop / UPS battery | `GetSystemPowerStatus` + `IOCTL_BATTERY_QUERY_STATUS` discharge rate (used directly on battery, zero overhead on desktops) | measured (on battery) |

A second load-only model runs alongside in real time, built purely from CPU and GPU utilization,
and the Now tab shows how far apart the two models are.

## CPU power (language-independent multi-socket EMI RAPL)

Strom-Widget opens the English PDH wildcard counter `\Energy Meter(*)\Power` via
`PdhAddEnglishCounterW`, so it works identically on German, English, and all other localized
Windows installations without admin privileges:

1. **Tier 1 — Package RAPL (`RAPL_Package*_PKG`):** Sums all package instances across single- and
   multi-socket CPUs. Explicitly ignores `_Total` (which reports `0 W` on AMD Ryzen 7000 CPUs) and
   never double-counts per-core entries alongside package totals.
2. **Tier 2 — Core / PP0 RAPL (`*_PP0`, `*_CORE`):** Used only if no package instance is exposed.
3. **Tier 3 — ACPI Power Meter (`\Power Meter(_Total)\Power`):** Fallback for OEM laptops/servers
   exposing ACPI 4.0 power meters.
4. **Tier 4 — Boost-aware CPU utilization curve:** When no energy counter is available (or in
   Estimated mode), CPU draw follows a concave curve
   `idle + (max - idle) * (util / 100)^0.75` over Windows `% Processor Utility`.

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

## 80 PLUS PSU efficiency curves

DC power (`CPU + GPU + rest of system`) is divided by the PSU's efficiency at the current load
fraction `dc_w / psu_w`. You can choose your PSU's rated wattage and tier in Settings:

| Profile | 2% load | 10% load | 20% load | 50% load | 100% load |
|---|---:|---:|---:|---:|---:|
| `80+ Standard` | 62% | 75% | 80% | 82% | 80% |
| `80+ Bronze` | 66% | 79% | 85% | 88% | 85% |
| `80+ Silver` | 68% | 82% | 87% | 90% | 87% |
| `80+ Gold` *(default)* | 70% | 85% | 89% | 91% | 88% |
| `80+ Platinum` | 74% | 88% | 92% | 94% | 90% |
| `80+ Titanium` | 78% | 90% | 94% | 96% | 92% |
| `Laptop / DC Adapter` | 78% | 86% | 89% | 90% | 88% |

Below 2% load, efficiency tapers smoothly to account for standby controller overhead; above 100%
rated load, gentle thermal droop is modeled.

## Monitors: true DPMS state & active display detection

- **Display power state (DPMS):** Strom-Widget registers for Windows
  `GUID_CONSOLE_DISPLAY_STATE` notifications (zero polling):
  - **Off (`0`):** monitors count `0 W` (and collapsed repaints + z-order checks pause).
  - **Dimmed (`2`):** monitors scale to `50%` of their configured wattage.
  - **On (`1`):** monitors count `100%` — even while watching a movie without touching mouse or
    keyboard.
  If DPMS registration is unavailable, it falls back to `GetLastInputInfo` (10-minute idle cutoff).
- **Connected displays:** `QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS)` detects currently active
  monitors and their friendly names (with `EnumDisplayMonitors` fallback). Disconnected or disabled
  displays are excluded automatically, and Settings offers a one-click **Use detected** button.

## Laptop & UPS battery mode

On desktops (`BatteryFlag & 128`), battery polling is skipped with zero overhead. On laptops or
UPS-backed machines reporting a battery, Strom-Widget reads `GetSystemPowerStatus` and unprivileged
`IOCTL_BATTERY_QUERY_STATUS` charge/discharge rates:

- **On battery:** Measured battery discharge watts directly represent whole-system draw (including
  built-in display and DC-DC regulation), bypassing ATX PSU conversion loss.
- **On AC:** Shows battery percentage and charging watts as a status badge in the Now tab.

## Getting exact figures

Plug your PC into a wall-socket power meter once, pick your PSU's 80 PLUS tier, and adjust the
rest-of-system value in Settings until both numbers match. After that the widget tracks load
changes accurately.

## What it cannot see

- **Exact monitor wattage.** Windows does not expose live monitor power draw, so monitor wattage is
  always estimated from the values you enter (scaled by DPMS state and active display count).
- **Older / unsupported GPU board power.** AMD and Intel GPUs are measured directly via ADL2 /
  IGCL when vendor drivers expose board power; older or unsupported drivers (and many iGPUs) fall
  back to real WDDM PDH GPU engine utilization estimates.
- **Network usage per program (Zero-Admin mode).** By default, Strom-Widget runs without kernel
  ETW and shows active TCP/UDP connection counts per app in the Network hover card. Enabling the
  optional 1-click **Admin Mode** in Settings (Task Scheduler `\Strom-Widget\Elevated`, no
  permanent service) starts a lightweight real-time ETW session (`StromWidgetNetEtw`) for per-app
  `MB/s` and system-process icons. CPU and RAM usage per program are always shown without admin
  rights via `NtQuerySystemInformation`.
