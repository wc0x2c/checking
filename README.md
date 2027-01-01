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

The app reads the iRacing shared memory on the Windows machine that runs
iRacing. It sends the telemetry over TCP to port 5555, so the GUI can run on
the same machine or on a second machine.

## Installation
Download the Windows zip from [github releases](https://github.com/wc0x2c/checking/releases),
extract it and run `checking.exe`. The binary is not signed, so Windows can show
a warning at the first start.

Or build from the published source in crates.io.
```
$ cargo install checking-cli --locked
```

The build needs Rust 1.101 or later. On Windows, it also needs the Windows SDK,
because `fxc.exe` compiles the shaders.

On Linux, the app shows telemetry from a Windows computer. To install the
libraries that the build needs on Ubuntu:
```
$ sudo apt install gcc pkg-config libfontconfig1-dev \
    libxcb1-dev libxkbcommon-dev libxkbcommon-x11-dev
```

## First session
1. Start `checking.exe`, and then go on track in iRacing. The status row turns
   green when telemetry arrives.
2. Turn on the overlays on the Options page. Run iRacing in a window or in a
   borderless window, because an overlay cannot show above exclusive full screen.
3. Drive some green laps. The fuel numbers show after two or three laps. Laps
   with a yellow flag or a pit stop do not count.

## A second computer
1. On the iRacing computer, change an option on the Options page, because the
   first change makes the settings file. Then close the app.
2. In `%APPDATA%\checking\overlay_config.toml`, set `sender_target` to the address
   of the second computer, for example `sender_target = "192.168.1.20:5555"`.
3. On the second computer, let the firewall accept TCP port 5555.
4. Start the same version of the app on both computers.

The connection has no password and no encryption, so use it only on a network
that you trust.

## Problems
The Errors page shows problems with the connection and the settings. The log is
in `%APPDATA%\checking\checking.log`. On Linux, the app writes its log to the
terminal, and its settings are in `~/.config/checking/overlay_config.toml`.

## Overlays
Turn on each overlay on the Options page. Unlock the overlays there to move them.
Locked overlays show only while the app gets data from iRacing.

| Overlay | Contents |
|---------|----------|
| Laps Remaining | Laps to the end of the race |
| Fuel to Add | Fuel that the pit menu adds, and the fuel that each strategy needs |
| AVG, PUSH, LOW and MAX Laps Left | Laps on the current fuel, and the spare or missing fuel at the finish. Each strategy has its own overlay. |
| Relative Standings | Time gaps to the cars near you on the track, with a minimap |
| Pedal Inputs | Graph of the throttle, brake and clutch for the last 20 seconds. You can change the time. |
| Radar Left and Radar Right | Position of a car that is alongside |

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

These commands need [just](https://github.com/casey/just) and
[cargo-nextest](https://nexte.st). `just lint` also needs the MinGW compiler
(`gcc-mingw-w64-x86-64` on Ubuntu). `just release-assets` also needs Docker,
[cross](https://github.com/cross-rs/cross), `jq` and `zip`.

## License
MIT or Apache-2.0, at your option.
