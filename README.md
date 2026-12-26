<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/img/hero-light.png">
    <img src="docs/img/hero-dark.png" alt="Strom-Widget in the Windows 11 taskbar: six live pills for Power, CPU, RAM, GPU, Disk, and Network with floating Power and GPU hover cards.">
  </picture>
</p>

<p align="center">
  <a href="https://github.com/Nfinds/strom-widget/actions/workflows/ci.yml"><img src="https://github.com/Nfinds/strom-widget/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <img src="https://img.shields.io/badge/Windows-10_%C2%B7_11-0B0B0C" alt="Windows 10 and 11">
  <img src="https://img.shields.io/badge/portable-4.5_MB_%C2%B7_no_admin-10936B" alt="4.5 MB portable exe, zero admin">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-0B0B0C" alt="MIT license"></a>
</p>

**Strom-Widget** sits in your Windows taskbar and shows what your PC draws in watts and money — alongside live CPU, RAM, GPU, Disk, and Network pills with instant hover cards. One portable exe, no installer, no admin rights, no kernel drivers.

<p align="center">
  <a href="https://github.com/Nfinds/strom-widget/releases/latest/download/Strom-Widget.exe"><b>Download Strom-Widget.exe</b></a>
  &nbsp;·&nbsp; 4.5 MB portable exe &nbsp;·&nbsp; Windows 10 &amp; 11
</p>

- **Taskbar pills &amp; instant hover cards.** Glance at watts, cost/h, CPU, RAM, GPU, Disk, and Network right in the taskbar — hover any pill for a live sparkline and top apps.
- **Real power, honestly labeled.** Reads CPU and GPU wattage (NVIDIA, AMD, Intel) without admin rights, works with an optional local smart plug (Shelly or Tasmota), and marks every component *measured* or *estimated*.
- **Cost history &amp; forecasts.** Track daily, monthly, and yearly costs with a clickable timeline, power spikes, monthly budget alerts, and CSV/JSON export.
- **Process manager &amp; safe local ports.** Sort or end processes and open local dev servers in one click without interfering with OAuth logins.
- **Tiny footprint &amp; local AI (`--mcp`).** Uses ~11 MB RAM and zero GPU wakeups while collapsed, and ships a read-only `--mcp` server for Claude, Cursor, or any MCP client.

<p align="center"><img src="docs/img/tabs.png" alt="Click any pill to open Pulse (zero-scroll Bento overview), History, System, or Horizon (flat panorama dock in Dark and Light)"></p>

<details>
<summary><b>Install, verify &amp; remove</b></summary>

1. Download [`Strom-Widget.exe`](https://github.com/Nfinds/strom-widget/releases/latest) and run it. It docks into your taskbar automatically.
2. **SmartScreen:** Because the exe is not code-signed, Windows may warn on first launch. Click **More info**, then **Run anyway**.
3. **Verify:** Releases are built by GitHub Actions from this repository; `SHA256SUMS.txt` and `THIRD_PARTY_NOTICES.md` ship alongside the binary.
4. **Remove:** Quit the widget and delete `Strom-Widget.exe` and `%APPDATA%\Strom-Widget`.

</details>

<details>
<summary><b>Connect to AI agents (<code>--mcp</code>)</b></summary>

Run `Strom-Widget.exe --mcp` from Claude Desktop, Cursor, VS Code, or T3 Code. It starts a strictly **read-only**, **zero-admin** JSON-RPC 2.0 stdio server (~4–5 MB RAM) cleanly alongside the taskbar widget.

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

| Tool | Returns |
|---|---|
| `get_overview` | Live watts, cost/h, CPU, RAM, Disk, Network, today's totals, and monthly projection |
| `list_processes` | Running processes (grouped or per-PID) sorted by `ram`, `cpu`, `disk`, or `name` |
| `list_ports` | Passive IPv4 + IPv6 listening TCP ports (`all`, `web`, `dev`, `db`; zero network probes) |
| `get_spikes` | Recorded power spikes with extra Wh, extra cost, and active apps |
| `get_history` | Daily/monthly/yearly totals, session list, or per-minute timeline for a session |

</details>

<details>
<summary><b>How it measures &amp; privacy</b></summary>

- **Measured without admin:** CPU package power (Windows RAPL), GPU board power (NVIDIA NVML, AMD ADL2, Intel IGCL), physical Disk I/O, and laptop battery discharge.
- **Optional LAN smart plug:** Poll a local **Shelly Gen2/3** or **Tasmota** plug on your private LAN for exact wall-socket watts.
- **Optional Admin Mode:** Toggle once in Settings to add per-app network `MB/s` via Windows ETW (no permanent service, no kernel driver).
- **Local-only:** Settings and history stay in `%APPDATA%\Strom-Widget`. Nothing is sent to the internet.

Full breakdown: [Features](docs/features.md) · [How it measures](docs/how-it-measures.md)

</details>

<details>
<summary><b>Footprint &amp; build from source</b></summary>

Measured on Windows 11 while collapsed in the taskbar (30 s via [`tools/measure.ps1`](tools/measure.ps1)): **4.5 MB** static exe · **~11 MB** RAM · **0.003 %** idle CPU · **0** GPU wakeups.

```powershell
cargo test --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
.\build-release.ps1
```

All compiled dependencies use strictly permissive licenses (enforced by [`deny.toml`](deny.toml), listed in [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)). Architecture &amp; self-tests: [Development](docs/development.md).

</details>

<p align="center"><img src="assets/icon.svg" width="56" alt="Strom-Widget icon"><br>MIT · Made by <a href="https://github.com/Nfinds">Nfinds</a></p>
