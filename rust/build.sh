#!/usr/bin/env bash
# Builds the firmware in the esp-rs container. Extra arguments go to cargo, e.g.
#   ./build.sh            release build -> firmware/target/xtensa-esp32s3-espidf/release/shotmeter-firmware
# ESP-IDF is downloaded into firmware/.embuild on the first run.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
exec podman run --rm --userns=keep-id \
  -v "$here":/work:z \
  -v shotmeter-cargo-registry:/home/esp/.cargo/registry:U \
  -w /work/firmware \
  docker.io/espressif/idf-rust:esp32s3_latest \
  bash -lc "cargo build --release $*"
