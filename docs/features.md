# Features

[Back to the README](../README.md) · [How it measures](how-it-measures.md) · [Development](development.md)

<p align="center"><img src="img/compact-strip.png" width="496" alt="The collapsed strip in the taskbar: watts, session cost and time, CPU, RAM and network"></p>

The collapsed strip sits in the taskbar: watts, session cost and running time, and optionally CPU,
RAM and network. Click it to open the panel.

## Now

<img align="right" src="img/expanded-live.png" width="300" alt="Now tab: power chart, breakdown per component, session totals and spikes">

The number in the strip is the whole PC at the wall socket. The panel also shows it as cost per
hour, updating live.

The Now tab splits that number into processor, graphics card, rest of the system, power supply
loss and monitors. Each line says whether it is **measured** or **estimated**, so you always know
how much of the total is a guess.

The ring next to "Power now" is the EU energy class. Below 150 W you are in class A, and every
further 100 W moves you one class towards G. The three-phase mark in the title line turns faster
the more the PC draws.

Under the breakdown you get the session totals: start time, duration, kWh, average, peak and cost
so far. Above it is a chart for the last 15 minutes, the last hour or the whole session.

<br clear="right">

## History and forecast

<img align="right" src="img/history.png" width="300" alt="History tab: cost per day of the month, average, forecast, budget, heat map by hour and the session list">

What the PC cost per day, week, month or year, with the average and a comparison with the period
before.

- **Forecast for the month.** It takes your typical day from the last two weeks, adds what is
  still to come today from your usual hourly pattern, and does the same for the days left in the
  month. The year view works the same way from your first recorded day.
- **Monthly budget.** Set one and the forecast tells you whether you will stay under it.
- **When the PC draws power.** A heat map of the average watts per weekday and hour over the last
  four weeks.
- **Sessions** with start, end, duration, kWh and cost, and how each one ended: sleep, shut down,
  signed out or closed.
- **Export.** All days as CSV into your Documents folder.

<br clear="right">

## Network

<img align="right" src="img/network.png" width="300" alt="Network tab: download and upload now, data volume per day, records">

Download and upload right now with a chart for the last 15 minutes, and below it the data volume
per day for the week or month, with the daily average and a comparison with last month. Records
show the fastest download and the day with the most data.

Usage per program would need admin rights, so the widget does not show it.

<br clear="right">

## System & Ports

<img align="right" src="img/system-ports.png" width="300" alt="System & Ports tab: detected local web interfaces, all listening ports with process and PID, biggest programs">

On a developer's machine, half a dozen things listen on localhost and nobody remembers which. This
tab shows them.

- **Detected web interfaces.** The widget sends a plain HTTP request to each listening port, reads
  each page's title and lists what answers: your dev server, a dashboard, a local tool. One click
  opens it in the browser.
- **All listening ports**, each with the program behind it, its PID and the address it is bound to.
  You see what is blocking port 3000, and what is reachable from your network.
- **Biggest RAM and CPU consumers**, grouped by program rather than by process, so 24 browser
  processes show up as one line.

The tab label shows the count, so you notice when something new starts listening.

<br clear="right">

## Spikes, sessions and the receipt

- **Spikes.** When the draw is at least 60 W and 35 % above the load of the last two minutes, the
  widget records a spike and the programs that were busy at that moment. The Now tab lists them.
- **Sessions survive a power cut.** They are saved every 30 seconds, so even a hard power-off
  loses half a minute at most. The session is closed on the next start.
- **Sessions know how they ended.** Sleep ends a session and waking starts a new one, so a night
  of sleep does not count as one long session. Shutting down, restarting and signing out are noted
  too, and only a real crash or power cut shows up as "ended unexpectedly".
- **Good night.** One button closes the session and prints a receipt with duration, kWh, cost,
  average and peak, the spikes, the CPU load per program, and what a month like this would cost.

## Your setup, your numbers

<img align="right" src="img/settings.png" width="300" alt="Settings: position, tariff, monitors, size, language, currency">

The more you tell the widget about your PC, the better its estimates get. In the settings you
enter:

- your tariff in your currency (`20`, `0,20`, `20 ct` and `$0.20` all mean 20 cents per kWh)
- your monitors and what each one draws
- what the rest of your system draws
- your power supply's rating

You also choose how it looks and where it sits:

- **Place.** In the taskbar of your main or second screen, or in a corner (top right, top centre,
  bottom right). Drag the strip sideways along the taskbar, or move it in 10 px steps.
- **English or German, euro or dollar.** On first start both follow your Windows settings.
- **Colour scheme.** Black, emerald and white by default; the colourful EU energy label and
  eight other schemes are one click away.
- Two sizes, opacity when collapsed, always on top, start with Windows (current user, no admin
  rights).

**Optional: ask Claude.** If the [Claude CLI](https://docs.claude.com/en/docs/claude-code) is
installed and signed in, you can ask questions about the session or about a single spike. The
widget runs the CLI on your machine and stores no API key. Without the CLI the question field
simply stays unused.

<br clear="right">
