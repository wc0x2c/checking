# checking
[<img alt="github" src="https://img.shields.io/badge/github-wc0x2c/checking-8da0cb?style=for-the-badge&labelColor=555555&logo=github" height="20">](https://github.com/wc0x2c/checking)
[<img alt="crates.io" src="https://img.shields.io/crates/v/checking-cli.svg?style=for-the-badge&color=fc8d62&logo=rust" height="20">](https://crates.io/crates/checking-cli)
[<img alt="build status" src="https://img.shields.io/github/actions/workflow/status/wc0x2c/checking/main.yml?branch=master&style=for-the-badge" height="20">](https://github.com/wc0x2c/checking/actions?query=branch%3Amaster)

> [!NOTE]
> Coding agents wrote much of this code.

An iRacing telemetry app and overlay. It shows the fuel strategy, the relative
and a radar of the cars alongside.

It also has [tools for the Dallara IR18](#dallara-ir18-tools) on ovals: an
anti-roll bar chart, ride height graphs and weight jacker buttons.

Run it on the Windows computer that runs iRacing. The screenshots below show
simulated data.

## Installation
Most people should use the ready-made program:

1. Download the Windows zip from the
   [latest GitHub release](https://github.com/wc0x2c/checking/releases/latest).
2. Extract it and run `checking.exe`. The program is not signed, so Windows can
   show a warning at the first start.

### Build from source
Build it yourself only if you want to change the code or to use Linux. The build
needs Rust 1.101 or later. On Windows, it also needs the Windows SDK, because
`fxc.exe` compiles the shaders.
```
$ cargo install checking-cli --locked
```

On Linux, the app shows telemetry from a Windows computer. The Sender page tells
how to connect the two. To install the libraries that the build needs on Ubuntu:
```
$ sudo apt install gcc pkg-config libfontconfig1-dev libssl-dev \
    libxcb1-dev libxkbcommon-dev libxkbcommon-x11-dev
```

## Problems
The Errors page shows problems with the connection and the settings. The log is
in `%APPDATA%\checking\checking.log`. On Linux, the app writes its log to the
terminal, and its settings are in `~/.config/checking/overlay_config.toml`.

## Fuel page
The chart shows the fuel use of each lap. The timeline shows when to stop for each
fuel rate, and what happens if you stop at the end of this lap.

![Fuel page with the fuel use chart and the stint timeline](docs/pages/fuel.png)

## Overlays
Turn on each overlay on the Options page. Unlock the overlays there to move them.
Locked overlays show only while the app gets data from iRacing.

| Overlay | Contents | Screenshot |
|---------|----------|------------|
| Laps Remaining | Laps to the end of the race | ![Laps Remaining overlay](docs/overlays/laps-remaining.png) |
| Fuel to Add | Fuel that the pit menu adds, and the fuel that each strategy needs | ![Fuel to Add overlay](docs/overlays/fuel-to-add.png) |
| AVG, PUSH, LOW and MAX Laps Left | Laps on the current fuel, and the spare or missing fuel at the finish. Each strategy has its own overlay. | ![AVG, PUSH, LOW and MAX Laps Left overlay](docs/overlays/laps-left.png) |
| Relative Standings | Time gaps to the cars near you on the track, with a minimap | ![Relative Standings overlay](docs/overlays/relative.png) |
| Pedal Inputs | Graph of the throttle, brake and clutch for the last 20 seconds. You can change the time. | ![Pedal Inputs overlay](docs/overlays/pedal-inputs.png) |
| Radar Left and Radar Right | Position of a car that is alongside | ![Radar Left and Radar Right overlay](docs/overlays/radar.png) |

## Dallara IR18 tools
These tools are made for the Dallara IR18 on ovals.

| Tool | Contents |
|------|----------|
| Bars page | Grid of all the front and rear anti-roll bar settings, from very loose to heavy push. Save the setting where your car feels neutral, and the grid shows the others relative to it. |
| Telemetry page | Ride height and tire surface temperature (°C) of each corner over a lap, with the speed and the weight jacker. A table shows the mean tire temperatures of each lap, and how many times each corner went to 0 mm or less. |
| Weight jacker buttons | One wheel button press moves the weight jacker many steps. Set the buttons on the Options page. |

The weight jacker buttons work only on Windows, and the app sends the keys only
while iRacing has the focus.

The Telemetry page reads the `.ibt` files in `Documents\iRacing\telemetry`. To
record one, push Alt+L in the car. When you leave the car, click Refresh.

![Telemetry page with the ride heights and tire temperatures of a lap](docs/pages/telemetry.png)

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
just check-screenshots       # are the images of this README up to date?
just screenshots             # make the images again
```

These commands need [just](https://github.com/casey/just) and
[cargo-nextest](https://nexte.st). `just lint` also needs the MinGW compiler
(`gcc-mingw-w64-x86-64` on Ubuntu). `just release-assets` also needs Docker,
[cross](https://github.com/cross-rs/cross), `jq` and `zip`. The screenshot commands
need Docker and `jq`, and they work only on x86-64 Linux.

## License
MIT or Apache-2.0, at your option.
