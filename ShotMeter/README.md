# ShotMeter build guide

USB-powered peak meter for comparing suppressed shots. It makes its own Wi-Fi network and shows results on a web page.

**Status: untested prototype.** The peak math was tested on simulated blasts and the web page with sample data. The full sketch has not been compiled, and nothing has run on real hardware.

## Parts, per unit
| Part | Notes |
|---|---|
| ESP32-S3 dev board **with PSRAM** | For example, an N16R8 board. The original ESP32 and S3 boards without PSRAM won't work with this sketch. |
| PCM1808 ADC module | Common 24-bit I2S board, powered from 5 V and 3.3 V |
| PUI AOM-5035L-HD3-LW100-R mic (M1) | Comes with 100 mm wires |
| R1 100 ohm, C3 100 uF, C4 0.1 uF | Filter for the mic's 5 V supply |
| R2 5.6 kohm | Mic load resistor, from PUI's recommended circuit |
| C1, C2 2.2 to 10 uF | Leave out if your ADC module already has input capacitors. If electrolytic, C1's + side faces the mic (source sits near 3.4 V, ADC input near 2.5 V) and C2's + side faces the ADC (mic ground is 0 V) |
| USB power bank and cable | Any basic 5 V bank |
| Foam windscreen, stand, 2 to 3 m of cable | See Placement |

## Wiring
See `wiring.svg` for the same connections as a diagram.

| From | To |
|---|---|
| ESP32 5V (VBUS) | PCM1808 5V (VCC) |
| ESP32 3V3 | PCM1808 3.3V (VDD) |
| ESP32 GND | PCM1808 GND, mic GND |
| ESP32 GPIO4 | PCM1808 SCKI (may be marked SCK) |
| ESP32 GPIO5 | PCM1808 BCK |
| ESP32 GPIO6 | PCM1808 LRCK (may be marked LRC) |
| ESP32 GPIO7 | PCM1808 DOUT (may be marked OUT) |
| PCM1808 FMT, MD0, MD1 | GND (I2S format, slave mode) |
| ESP32 5V, through R1 | Mic RED (drain), with C3 and C4 from RED to GND |
| Mic YELLOW (source) | R2 to GND, and C1 to PCM1808 LIN |
| Mic BLACK (ground) | GND, and C2 to PCM1808 RIN |

Mount R2, C3 and C4 close to the mic. Use shielded cable from there to the electronics, and run the RIN wire from the mic's black wire, not from the ADC end.
Keep the four clock/data wires under about 10 cm. Fit about 33 ohm in series with SCKI if the signal is noisy.
Some PCM1808 modules have solder jumpers for FMT, MD0 and MD1. Check them before powering up.

## Load the sketch
1. In the Arduino IDE, install "esp32 by Espressif", version 3.x.
2. Open `ShotMeter.ino`. Keep all files in the `ShotMeter` folder.
3. Select ESP32S3 Dev Module and turn PSRAM on (OPI PSRAM for N16R8 boards).
4. Change `UNIT` for each meter, change the password, then upload.

## Use it
1. Plug in the power bank and join Wi-Fi `ShotMeter-1`. Stay connected if the phone says there is no internet.
2. Open `http://192.168.4.1`.
3. Type the setup name, press Use, then shoot.
4. Download the CSV before unplugging. Shots are held in memory and are lost when power is removed.

The last 20 shots can also be downloaded as WAV files. A shot marked HOT was too close to the limit of this mic circuit, about 132 dB peak. It is left out of the averages. Move the mic back.

## Placement
Start with the mic about 8 m to the side of the muzzle, never forward of it. This mic is not suited to unsuppressed rifles, which could need 100 m or more to stay under its limit. Put the electronics in a box and the mic flush on a small flat plate outside it, with foam over it. Don't recess the mic in a cavity.

## Bench checks before going to the range
1. Clap about 30 cm away. If nothing registers, lower the trigger level to 95.
2. "Audio gaps" should stay at 0 or stop rising after start-up.
3. Download a WAV and look for a clean spike, with no steps or repeated blocks.
4. At the range, move the mic from 8 m to 16 m. The peak should fall by about 6 dB.

## Matching several units
Put them side by side, record the same 5 shots, and enter each unit's difference as its offset. Do this on the power banks you will use at the range. PUI rates the mic about 3 dB less sensitive at 4.5 V than at 5 V, and many ESP32-S3 boards feed the 5V pin through a diode, so measure the 5V pin and keep each unit on the same supply.

## Limits
Readings are nominal, not calibrated, and units can differ by about 3 dB either way. PUI's response curve rises about 5 dB near 5 kHz and is down about 10 dB at 20 kHz, so sharp peaks are understated and tone affects the reading. Use them for comparison only, never to decide whether hearing protection is needed. A 20 kHz low-pass filter is applied to the peak reading but not to the WAV files. Shots less than 0.2 s apart are counted as one.

## Tests
`test/dsp_test.cpp` checks the peak detector on the PC with simulated blasts: `g++ -O2 -std=c++17 -IShotMeter test/dsp_test.cpp -o test/dsp_test && test/dsp_test`, run from the repository root.
