# checking
[<img alt="github" src="https://img.shields.io/badge/github-wc0x2c/checking-8da0cb?style=for-the-badge&labelColor=555555&logo=github" height="20">](https://github.com/wc0x2c/checking)
[<img alt="crates.io" src="https://img.shields.io/crates/v/checking-cli.svg?style=for-the-badge&color=fc8d62&logo=rust" height="20">](https://crates.io/crates/checking-cli)
[<img alt="build status" src="https://img.shields.io/github/actions/workflow/status/wc0x2c/checking/main.yml?branch=master&style=for-the-badge" height="20">](https://github.com/wc0x2c/checking/actions?query=branch%3Amaster)

> [!NOTE]
> Coding agents wrote much of this code.

An iRacing telemetry app and overlay. It shows the fuel strategy, the relative
and a radar of the cars alongside.

The app reads the iRacing shared memory on the Windows machine that runs
iRacing. It sends the telemetry over TCP to port 5555, so the GUI can run on
the same machine or on a second machine.

## Installation
Either build from published source in crates.io.
```
$ cargo install checking-cli --locked
```

Or download the Windows binary from [github releases](https://github.com/wc0x2c/checking/releases).

## Overlays
Turn on each overlay on the Options page. Unlock the overlays there to move them.

| Overlay | Contents |
|---------|----------|
| Laps Remaining | Laps to the end of the race |
| Fuel to Add | Fuel that the pit menu adds, and the fuel that each strategy needs |
| AVG, PUSH, LOW and MAX Laps Left | Laps on the current fuel, and the spare or missing fuel at the finish. Each strategy has its own overlay. |
| Relative Standings | Time gaps to the cars near you on the track, with a minimap |
| Pedal Inputs | Graph of the throttle, brake and clutch for the last 20 seconds. You can change the time. |
| Radar Left and Radar Right | Position of a car that is alongside |

On Windows, the app can also make one wheel button press move the weight jacker
many steps. Set the buttons on the Options page.

## Setup pages
The main window has two pages that help with the car setup. They are made for
the Dallara IR18 on ovals.

| Page | Contents |
|------|----------|
| Bars | Grid of all the front and rear anti-roll bar settings, from very loose to heavy push. Save the setting where your car feels neutral, and the grid shows the others relative to it. |
| Telemetry | Ride height of each corner over a lap, with the speed and the weight jacker. A table shows how many times each corner went to 0 mm or less on each lap. |

The Telemetry page reads the `.ibt` files in `Documents\iRacing\telemetry`. To
record one, push Alt+L in the car. When you leave the car, click Refresh.

## Crates
You can use the libraries to read iRacing telemetry in your own tool.

| Crate | Contents |
|-------|----------|
| [`checking-protocol`](https://crates.io/crates/checking-protocol) | Wire format of the telemetry frames that the sender sends to the GUI |
| [`checking-iracingio`](https://crates.io/crates/checking-iracingio) | Read iRacing telemetry from shared memory and send it over TCP. Read `.ibt` recordings. |
| [`checking-fuel`](https://crates.io/crates/checking-fuel) | Fuel strategy calculations |

## Development
All patches/merge requests are welcome!

```
just quick-test              # the unit tests
just lint                    # rustfmt and clippy
just release-assets v0.1.0   # the Windows zip of a release, with cross
```

## License
MIT or Apache-2.0, at your option.
