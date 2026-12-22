// Shot detection and peak measurement. No Arduino dependencies, so it can be tested on a PC.
#pragma once
#include <stdint.h>
#include <math.h>
#include <string.h>

static const int FS = 96000;
static const int PRE = 1920;     // 20 ms kept before the trigger
static const int POST = 17280;   // 180 ms kept after it
static const int CAP = PRE + POST;

// Nominal scaling: PUI AOM-5035L-HD3-LW100-R is -35 dBV/Pa. Its output goes to the left ADC
// input and its ground to the right, and each sample is (L - R) / 2. PCM1808 full scale is
// 1.5 V peak per input, so sample full scale (3.0 V) is never reached: the left input
// clips at half scale, about 132.5 dB peak.
static const float MIC_V_PER_PA = 0.0178f;
static const float ADC_FS_VPEAK = 3.0f;
// The mic circuit on 5 V and the ADC both run out near 132 dB peak. Warn about 4 dB before.
static const float HOT_DB = 128.0f;

inline float toDb(float x) {   // x = fraction of ADC full scale, returns nominal dB SPL peak
  if (x < 1e-7f) x = 1e-7f;
  return 20.0f * log10f(x * ADC_FS_VPEAK / MIC_V_PER_PA / 20e-6f);
}
inline float fromDb(float db) {
  return powf(10.0f, db / 20.0f) * 20e-6f * MIC_V_PER_PA / ADC_FS_VPEAK;
}

struct Biquad {
  float b0, b1, b2, a1, a2, z1 = 0, z2 = 0;
  void lowpass(float fc, float q) {
    float w = 2.0f * (float)M_PI * fc / FS, c = cosf(w), al = sinf(w) / (2 * q), a0 = 1 + al;
    b0 = b2 = (1 - c) / 2 / a0; b1 = (1 - c) / a0; a1 = -2 * c / a0; a2 = (1 - al) / a0;
  }
  float run(float x) {
    float y = b0 * x + z1;
    z1 = b1 * x - a1 * y + z2;
    z2 = b2 * x - a2 * y;
    return y;
  }
};

struct Capture {
  int32_t *pcm;       // CAP samples, 24-bit data left-aligned in 32 bits, unfiltered
  float peak;         // 20 kHz low-passed peak, fraction of full scale
  float rawPeak;      // unfiltered peak, used for the overload warning
};

struct Detector {
  Biquad f1, f2;
  int32_t ring[PRE];
  float ringF[PRE];
  int rp = 0, warm = 0, n = 0;
  Capture *cur = nullptr;
  volatile float threshold = 0.01f;

  void begin() {      // 4th-order Butterworth low-pass at 20 kHz
    f1.lowpass(20000, 0.5411961f);
    f2.lowpass(20000, 1.3065630f);
    memset(ring, 0, sizeof ring); memset(ringF, 0, sizeof ringF);
  }
  void track(int32_t s, float y) {
    float r = fabsf(s / 2147483648.0f), a = fabsf(y);
    if (a > cur->peak) cur->peak = a;
    if (r > cur->rawPeak) cur->rawPeak = r;
  }
  // Feed one sample. `spare` is an empty buffer, or nullptr if none is free.
  // Returns a finished capture, or nullptr.
  Capture *feed(int32_t s, Capture *spare, bool &tookSpare, bool &missed) {
    tookSpare = missed = false;
    float y = f2.run(f1.run(s / 2147483648.0f));
    Capture *done = nullptr;
    if (cur) {
      cur->pcm[n++] = s;
      track(s, y);
      if (n == CAP) { done = cur; cur = nullptr; warm = 0; }
    } else if (warm >= PRE && fabsf(y) > threshold) {
      if (spare) {
        cur = spare; tookSpare = true;
        cur->peak = cur->rawPeak = 0;
        for (int i = 0; i < PRE; i++) {
          int k = (rp + i) % PRE;
          cur->pcm[i] = ring[k];
          track(ring[k], ringF[k]);
        }
        n = PRE;
        cur->pcm[n++] = s;
        track(s, y);
      } else { missed = true; warm = 0; }
    }
    ring[rp] = s; ringF[rp] = y;
    rp = (rp + 1) % PRE;
    if (warm < PRE) warm++;
    return done;
  }
};
