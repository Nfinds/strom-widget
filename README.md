<p align="center"><img src="docs/img/hero.png" alt="Strom-Widget: what your PC costs, right now. The three-phase mark, the open panel and the collapsed strip."></p>

# Strom-Widget

**A power meter for your Windows taskbar, in watts and in money.** It shows what your PC draws
right now, what that costs per hour and what this session has cost so far.

<p align="center">
  <a href="https://github.com/Nfinds/strom-widget/releases/latest/download/Strom-Widget.exe"><b>Download Strom-Widget.exe</b></a>
  &nbsp;·&nbsp; Windows 10 and 11 &nbsp;·&nbsp; one 5 MB exe, no installer, no admin rights
</p>

<p align="center"><img src="docs/img/tabs.png" alt="The Now, History and System tabs of the open panel side by side"></p>

## What it shows

- **Now.** Watts and cost per hour, split into processor, graphics card, rest of the system, power
  supply loss and monitors, each marked measured or estimated. A chart, the session totals and
  every spike with the programs that caused it.
- **History.** Cost per day, week, month and year, a forecast for the month, a monthly budget and a
  heat map of when the PC draws power. Every session with how it ended.
- **Network.** Download and upload now, and the data volume per day.
- **System & Ports.** The local web interfaces it finds (dev servers, dashboards) with one click to
  open, every listening port with its program, and the biggest programs by RAM and CPU.
- **Good night.** One button ends the session and shows a receipt with cost, peak and spikes.

All of it, with pictures: [features](docs/features.md).

> [!NOTE]
> Processor and graphics card are measured (RAPL and NVML, no admin rights). Mainboard, power supply
> loss and monitors are estimated from your settings. This is not a wall-socket meter:
> [how it measures](docs/how-it-measures.md).

## Get it

Download the exe from the [latest release](https://github.com/Nfinds/strom-widget/releases/latest)
and start it. It docks into the taskbar.

- **First start.** The exe is not code-signed, so SmartScreen may warn you. Click **More info**,
  then **Run anyway**.
- **Check it.** GitHub Actions builds the exe from this repository; `SHA256SUMS.txt` next to it
  holds the checksum.
- **Remove it.** Delete the exe and the `%APPDATA%\Strom-Widget` folder.

## Your data stays on your PC

Settings and sessions live in `%APPDATA%\Strom-Widget`, and the widget sends nothing anywhere.
Local listening ports are listed passively (active local Web-UI checks only run when you click
**Scan Web UIs** or opt in, protected by an OAuth/DB safety shield), and if you ask it a question
it talks only to the Claude CLI on your machine.

## Build it yourself

Rust (MSVC), then `.\build-release.ps1`. Everything else, from the code map to making a release, is
in [development](docs/development.md).

## License

MIT, see [LICENSE](LICENSE) and [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md). Made by [Nfinds](https://github.com/Nfinds) together with
[Claude](https://claude.com/claude-code) (Anthropic), which wrote most of the code.
