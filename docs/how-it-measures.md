# How it measures

[Back to the README](../README.md) · [Features](features.md) · [Development](development.md)

The number in the strip is the whole PC at the wall socket. Two parts of it are measured, the rest
is estimated from your settings, and every line in the widget says which of the two it is.

| Part | Source | |
|---|---|---|
| Processor | Windows "Energy Meter" counter (RAPL), no admin rights | measured |
| Graphics card | NVML board power, load and temperature (NVIDIA) | measured |
| Mainboard, RAM, drives, fans | the rest-of-system value in your settings | estimated |
| Power supply loss | from the load and the PSU rating you choose | estimated |
| Monitors | your list of monitors and their draw | estimated |

A second model runs alongside, built only from CPU and GPU load, and the Now tab shows how far
apart the two are.

## Getting exact figures

Plug the PC into a wall-socket power meter once and adjust the rest-of-system value in the
settings until the two match. After that the estimate follows your real machine.

## What it cannot see

- **Monitors.** Windows reports no power draw for monitors, so the widget uses the values you
  enter. It can count them as off after ten minutes without input.
- **Other graphics cards.** Only NVIDIA cards report their board power and load (NVML). On other
  cards the graphics card counts with the idle value from your settings.
- **Usage per program.** Network use per program would need admin rights, so the widget does not
  show it. CPU load per program is shown for spikes and on the receipt.
