# checking-protocol

Wire format of the telemetry that the [`checking`](https://github.com/wc0x2c/checking)
app sends from the iRacing computer to its GUI.

`TelemetryFrame` is one telemetry sample, with the drivers in the session. A
frame starts with `PROTOCOL_VERSION`, and `TelemetryFrame::decode` gives an
error for a frame of a different version. On TCP, a 4-byte big-endian length
comes before each frame.

The format can change in each release, so use the same version on both sides.
