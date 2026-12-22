# ShotMeter in Rust

A port of `../ShotMeter` (Arduino C++) to Rust on [esp-idf-svc](https://github.com/esp-rs/esp-idf-svc). The hardware, wiring, web page and behaviour are the same, so the build guide in `../ShotMeter/README.md` still applies. Only "Load the sketch" changes.

**Status:** untested on hardware, like the C++ version. The library tests pass on a PC, and the firmware builds.

| Crate | What it holds |
|---|---|
| `shotmeter/` | Detector, 20 kHz filter, dB scaling, WAV packing, form parsing. Plain Rust, no ESP dependencies. |
| `firmware/` | ESP32-S3 binary: I2S capture, sampler thread, Wi-Fi access point, web server, saved settings. |

## Test (on the PC)
```
cd shotmeter && cargo test
```
`tests/sim.rs` covers the same cases as `../test/dsp_test.cpp`, and checks that the result matches the C++ number (120.97 dB on the reference blast).

## Build
```
./build.sh
```
This runs `cargo build --release` in the `espressif/idf-rust:esp32s3_latest` container, with nothing installed on the host. The first run downloads ESP-IDF v5.5.5 into `firmware/.embuild` and takes a while.

Before building, set `UNIT` and `AP_PASS` at the top of `firmware/src/main.rs`. `sdkconfig.defaults` assumes an N16R8 board: 16 MB flash, 8 MB octal PSRAM. For quad PSRAM, replace `CONFIG_SPIRAM_MODE_OCT` with `CONFIG_SPIRAM_MODE_QUAD`.

## Flash
Install [espflash](https://github.com/esp-rs/espflash) (`cargo install espflash`), connect the board and run:
```
cd firmware
espflash flash --monitor --partition-table partitions.csv target/xtensa-esp32s3-espidf/release/shotmeter-firmware
```
To flash from the container instead, pass the serial device with `--device /dev/ttyACM0` added to the `podman run` line in `build.sh`.

## Differences from the C++ version
- If a Trigger level or Offset field is empty or not a number, saving keeps its current value. The C++ version saved 80 dB and 0 instead.
- If a recording's WAV slot is being downloaded when a new shot arrives, that shot gets no WAV, and the download finishes intact. In the C++ version, new shots waited in the queue until the download finished.
- Settings saved by the C++ firmware are not read. They start again at 110 dB and 0 offset.
- WAV and CSV downloads are sent chunked, without a length, so browsers show no progress bar.
