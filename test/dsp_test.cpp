// Host tests for ShotMeter/dsp.h. Build: g++ -O2 -std=c++17 -I../ShotMeter dsp_test.cpp -o dsp_test && ./dsp_test
#include "dsp.h"
#include <cstdio>
#include <cstdlib>
#include <vector>
#include <functional>

static int fails = 0;
#define CHECK(c, ...) do { if (!(c)) { fails++; printf("FAIL %s:%d: ", __FILE__, __LINE__); printf(__VA_ARGS__); printf("\n"); } } while (0)

static int32_t toS(double frac) {  // fraction of full scale -> left-aligned int32, as the sampler produces
  double v = frac * 2147483648.0;
  if (v > 2147483647.0) v = 2147483647.0;
  if (v < -2147483648.0) v = -2147483648.0;
  return (int32_t)v;
}

struct Rig {
  Detector det;
  std::vector<std::vector<int32_t>> mem;
  std::vector<Capture> bufs;
  std::vector<Capture *> freeL;
  std::vector<Capture> done;     // copies of finished captures (pcm copied)
  std::vector<std::vector<int32_t>> donePcm;
  std::vector<long> doneAt;      // sample index when finished
  int missed = 0;
  long t = 0;
  Rig(int n, float thDb) : mem(n, std::vector<int32_t>(CAP)), bufs(n) {
    for (int i = 0; i < n; i++) { bufs[i].pcm = mem[i].data(); freeL.push_back(&bufs[i]); }
    det.begin(); det.threshold = fromDb(thDb);
  }
  void feed(int32_t s, bool recycle = true) {
    Capture *spare = freeL.empty() ? nullptr : freeL.back();
    bool took, miss;
    Capture *d = det.feed(s, spare, took, miss);
    if (took) freeL.pop_back();
    if (miss) missed++;
    if (d) {
      done.push_back(*d); donePcm.emplace_back(d->pcm, d->pcm + CAP); doneAt.push_back(t);
      if (recycle) freeL.push_back(d);
    }
    t++;
  }
  void run(long n, std::function<double(long)> f, bool recycle = true) { for (long i = 0; i < n; i++) feed(toS(f(t)), recycle); }
};

static double noise() { return (rand() / (double)RAND_MAX - 0.5) * 2e-6; }

// Friedlander blast: peak p (fraction), positive phase duration td seconds, starting at t0 samples.
static double blast(long t, long t0, double p, double td) {
  if (t < t0) return 0;
  double x = (t - t0) / (double)FS;
  return p * (1 - x / td) * exp(-x / td * 1.5);
}

int main() {
  // 1. dB scaling round trip and the stated ~132.5 dB clip point (left input at 1.5 V = 0.5 of sample FS).
  for (float db : {90.f, 110.f, 128.f}) CHECK(fabsf(toDb(fromDb(db)) - db) < 0.01f, "round trip %.1f", db);
  printf("Left-input clip (0.5 FS) = %.2f dB peak\n", toDb(0.5f));
  CHECK(fabsf(toDb(0.5f) - 132.5f) < 0.3f, "clip point %.2f", toDb(0.5f));

  // 2. Filter response: sine peak through the detector's 20 kHz low-pass.
  for (double f : {1000.0, 5000.0, 10000.0, 20000.0, 30000.0}) {
    Detector d; d.begin(); double mx = 0;
    for (int i = 0; i < FS / 10; i++) { double y = d.f2.run(d.f1.run(0.1 * sin(2 * M_PI * f * i / FS))); if (i > FS / 20) mx = fmax(mx, fabs(y)); }
    double g = 20 * log10(mx / 0.1);
    printf("LPF gain at %5.0f Hz: %+.2f dB\n", f, g);
    if (f <= 10000) CHECK(fabs(g) < 0.2, "passband gain %.2f at %.0f", g, f);
    if (f == 20000) CHECK(fabs(g + 3.01) < 0.3, "-3 dB point %.2f", g);
  }

  // 3. Simulated suppressed shot at 120 dB peak: one capture, peak close to 120, not HOT.
  {
    Rig r(3, 110); long t0 = FS / 2;
    double p = fromDb(120);
    r.run(FS, [&](long t) { return blast(t, t0, p, 0.002) + noise(); });
    CHECK(r.done.size() == 1, "captures %zu", r.done.size());
    if (r.done.size() == 1) {
      float db = toDb(r.done[0].peak), raw = toDb(r.done[0].rawPeak);
      printf("120 dB blast (2 ms): filtered %.2f dB, raw %.2f dB\n", db, raw);
      CHECK(fabsf(raw - 120) < 0.1f, "raw %.2f", raw);
      CHECK(fabsf(db - 120) < 1.5f, "filtered %.2f", db);
      CHECK(raw <= HOT_DB, "should not be hot");
      // Pre-trigger: the blast onset should sit at index PRE (trigger sample) or just before it, with silence before.
      const auto &pc = r.donePcm[0];
      int first = -1; for (int i = 0; i < CAP; i++) if (abs(pc[i]) > toS(1e-4)) { first = i; break; }
      printf("Onset at pcm index %d (PRE=%d)\n", first, PRE);
      CHECK(first > PRE - 20 && first <= PRE, "onset index %d", first);
      // Captured samples must match the input stream exactly (ring ordering).
      long startT = r.doneAt[0] - CAP + 1; int bad = 0;
      srand(0);  // noise not reproducible; compare against blast only, within noise
      for (int i = 0; i < CAP; i++) { double e = pc[i] / 2147483648.0 - blast(startT + i, t0, p, 0.002); if (fabs(e) > 2e-6) bad++; }
      CHECK(bad == 0, "%d samples out of order", bad);
    }
  }

  // 4. Very short blast (0.2 ms) - shows how the 20 kHz filter understates fast peaks.
  {
    Rig r(3, 110); double p = fromDb(125);
    r.run(FS / 2, [&](long t) { return blast(t, FS / 4, p, 0.0002); });
    if (r.done.size() == 1) printf("125 dB blast (0.2 ms): filtered %.2f dB, raw %.2f dB\n", toDb(r.done[0].peak), toDb(r.done[0].rawPeak));
    CHECK(r.done.size() == 1, "captures %zu", r.done.size());
  }

  // 5. Ideal step (worst case for filter overshoot): 4th-order Butterworth overshoots ~11%.
  {
    Rig r(3, 110); double p = fromDb(120);
    r.run(FS / 2, [&](long t) { return t >= FS / 4 && t < FS / 4 + 200 ? p : 0; });
    if (r.done.size() == 1) printf("120 dB 2 ms square pulse: filtered %.2f dB, raw %.2f dB\n", toDb(r.done[0].peak), toDb(r.done[0].rawPeak));
  }

  // 6. Echo / second shot timing: 0.1 s apart -> one capture; 0.25 s apart -> two.
  for (double gap : {0.1, 0.19, 0.21, 0.25}) {
    Rig r(3, 110); double p = fromDb(120); long a = FS / 4, b = a + (long)(gap * FS);
    r.run(FS, [&](long t) { return blast(t, a, p, 0.002) + blast(t, b, p, 0.002); });
    printf("Two shots %.2f s apart -> %zu capture(s)\n", gap, r.done.size());
    if (gap <= 0.1) CHECK(r.done.size() == 1, "gap %.2f: %zu", gap, r.done.size());
    if (gap >= 0.25) CHECK(r.done.size() == 2, "gap %.2f: %zu", gap, r.done.size());
  }

  // 7. Below threshold -> nothing; noise floor -> nothing.
  {
    Rig r(3, 110);
    r.run(FS, [&](long t) { return blast(t, FS / 2, fromDb(105), 0.002) + noise(); });
    CHECK(r.done.empty(), "below-threshold triggered");
  }

  // 8. No free buffers -> missed counted, no crash, recovers when a buffer is back.
  {
    Rig r(1, 110); double p = fromDb(120);
    r.run(FS, [&](long t) { return blast(t, FS / 4, p, 0.002) + blast(t, FS / 4 + FS / 2, p, 0.002); }, false);
    printf("One buffer, not returned: captures %zu, missed %d\n", r.done.size(), r.missed);
    CHECK(r.done.size() == 1 && r.missed >= 1, "captures %zu missed %d", r.done.size(), r.missed);
  }

  // 9. HOT: 130 dB raw peak flagged.
  {
    Rig r(3, 110);
    r.run(FS / 2, [&](long t) { return blast(t, FS / 4, fromDb(130), 0.002); });
    CHECK(r.done.size() == 1 && toDb(r.done[0].rawPeak) > HOT_DB, "hot not flagged");
  }

  // 10. Trigger right after start-up: no capture before the pre-trigger ring is full.
  {
    Rig r(3, 110);
    r.run(FS / 2, [&](long t) { return blast(t, 100, fromDb(120), 0.002); });
    printf("Blast 1 ms after start: %zu capture(s)\n", r.done.size());
  }

  printf(fails ? "\n%d FAILED\n" : "\nAll checks passed\n", fails);
  return fails != 0;
}
