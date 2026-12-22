# ShotMeter

USB-powered peak meter for comparing suppressed shots: ESP32-S3, PCM1808 ADC, PUI AOM-5035L mic, web UI over its own Wi-Fi.

- Build guide, parts and wiring: [ShotMeter/README.md](ShotMeter/README.md)
- Sketch: `ShotMeter/` (Arduino, esp32 core 3.x, PSRAM on)
- Detector tests on the PC: `test/dsp_test.cpp`
- Rust port on esp-idf-svc, same hardware and web page: [rust/README.md](rust/README.md)

Status: untested prototype. Compiles on esp32 core 3.3.12, and the detector passes simulated tests. Nothing has run on hardware yet.
