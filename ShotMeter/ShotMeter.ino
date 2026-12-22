// Shot meter: ESP32-S3 + PCM1808 I2S ADC + PUI AOM-5035L-HD3-LW100-R microphone.
// Arduino IDE, "esp32 by Espressif" board package 3.x. Enable PSRAM in the Tools menu.
// Join Wi-Fi "ShotMeter-1", then open http://192.168.4.1
#include <WiFi.h>
#include <WebServer.h>
#include <Preferences.h>
#include <driver/i2s_std.h>
#include <vector>
#include "dsp.h"
#include "page.h"

// Change UNIT for each meter you build. Change the password too (8+ characters).
#define UNIT "1"
static const char *AP_PASS = "changeme123";

// PCM1808 pins. Any free GPIOs work.
#define PIN_MCLK GPIO_NUM_4   // SCKI
#define PIN_BCLK GPIO_NUM_5   // BCK
#define PIN_WS   GPIO_NUM_6   // LRCK
#define PIN_DIN  GPIO_NUM_7   // DOUT

struct Shot { uint32_t id; float db; bool hot; char set[25]; };
static std::vector<Shot> shots;
static const size_t MAX_SHOTS = 200;
static const int NBUF = 3;
static Capture bufs[NBUF];
static QueueHandle_t freeQ, readyQ;
static Detector det;
static volatile uint32_t missedCount = 0, gapCount = 0;

static int nWav = 0;                 // recordings kept, newest overwrite oldest
static int32_t *wavMem[20];
static uint32_t wavId[20];
static uint32_t nextId = 1;
static char setName[25] = "Setup 1";
static float thDb = 110, offDb = 0;
static Preferences prefs;
static WebServer web(80);
static i2s_chan_handle_t rx;

static bool IRAM_ATTR onOverflow(i2s_chan_handle_t, i2s_event_data_t *, void *) {
  gapCount = gapCount + 1; return false;
}

static void sampler(void *) {
  static int32_t in[480 * 2];
  Capture *spare = nullptr;
  for (;;) {
    size_t got = 0;
    if (i2s_channel_read(rx, in, sizeof in, &got, 1000) != ESP_OK) continue;
    for (size_t i = 0; i + 1 < got / 4; i += 2) {
      int32_t diff = (in[i] >> 1) - (in[i + 1] >> 1);  // mic signal minus mic ground
      if (!spare) xQueueReceive(freeQ, &spare, 0);
      bool took, missed;
      Capture *done = det.feed(diff, spare, took, missed);
      if (took) spare = nullptr;
      if (missed) missedCount = missedCount + 1;
      if (done) xQueueSend(readyQ, &done, 0);
    }
  }
}

static void startI2S() {
  i2s_chan_config_t cc = I2S_CHANNEL_DEFAULT_CONFIG(I2S_NUM_0, I2S_ROLE_MASTER);
  cc.dma_desc_num = 10; cc.dma_frame_num = 480;
  ESP_ERROR_CHECK(i2s_new_channel(&cc, nullptr, &rx));
  i2s_std_config_t sc = {};
  sc.clk_cfg = I2S_STD_CLK_DEFAULT_CONFIG(FS);         // MCLK = 256 x FS
  sc.slot_cfg = I2S_STD_PHILIPS_SLOT_DEFAULT_CONFIG(I2S_DATA_BIT_WIDTH_32BIT, I2S_SLOT_MODE_STEREO);
  sc.gpio_cfg.mclk = PIN_MCLK; sc.gpio_cfg.bclk = PIN_BCLK; sc.gpio_cfg.ws = PIN_WS;
  sc.gpio_cfg.dout = I2S_GPIO_UNUSED; sc.gpio_cfg.din = PIN_DIN;
  ESP_ERROR_CHECK(i2s_channel_init_std_mode(rx, &sc));
  i2s_event_callbacks_t cb = {}; cb.on_recv_q_ovf = onOverflow;
  ESP_ERROR_CHECK(i2s_channel_register_event_callback(rx, &cb, nullptr));
  ESP_ERROR_CHECK(i2s_channel_enable(rx));
}

static int wavSlot(uint32_t id) {
  for (int i = 0; i < nWav; i++) if (wavId[i] == id) return i;
  return -1;
}
static void applyThreshold() { det.threshold = fromDb(thDb - offDb); }

static void sendData() {
  String j = "{\"set\":\"" + String(setName) + "\",\"th\":" + String(thDb, 0) + ",\"of\":" + String(offDb, 1) +
             ",\"missed\":" + String(missedCount) + ",\"gaps\":" + String(gapCount) + ",\"shots\":[";
  for (size_t i = 0; i < shots.size(); i++) {
    const Shot &s = shots[i];
    if (i) j += ',';
    j += "{\"id\":" + String(s.id) + ",\"db\":" + String(s.db + offDb, 2) + ",\"hot\":" + (s.hot ? "true" : "false") +
         ",\"wav\":" + (wavSlot(s.id) >= 0 ? "true" : "false") + ",\"set\":\"" + String(s.set) + "\"}";
  }
  web.sendHeader("Cache-Control", "no-store");
  web.send(200, "application/json", j + "]}");
}
static void sendCsv() {
  String c = "shot,setup,peak_db_nominal,too_loud\n";
  for (const Shot &s : shots) c += String(s.id) + "," + s.set + "," + String(s.db + offDb, 2) + "," + (s.hot ? "1" : "0") + "\n";
  web.sendHeader("Content-Disposition", "attachment; filename=shots.csv");
  web.send(200, "text/csv", c);
}
static void put(uint8_t *p, uint32_t v, int n) { while (n--) { *p++ = v; v >>= 8; } }
static void sendWav() {
  int k = wavSlot(web.arg("id").toInt());
  if (k < 0) { web.send(404, "text/plain", "Recording no longer stored"); return; }
  uint32_t bytes = CAP * 3;
  uint8_t h[44];
  memcpy(h, "RIFF", 4); put(h + 4, 36 + bytes, 4); memcpy(h + 8, "WAVEfmt ", 8); put(h + 16, 16, 4);
  put(h + 20, 1, 2); put(h + 22, 1, 2); put(h + 24, FS, 4); put(h + 28, FS * 3, 4); put(h + 32, 3, 2); put(h + 34, 24, 2);
  memcpy(h + 36, "data", 4); put(h + 40, bytes, 4);
  web.sendHeader("Content-Disposition", "attachment; filename=shot" + web.arg("id") + ".wav");
  web.setContentLength(44 + bytes);
  web.send(200, "audio/wav", "");
  web.sendContent((const char *)h, 44);
  static uint8_t out[3 * 480];
  for (int i = 0; i < CAP; i += 480) {
    for (int m = 0; m < 480; m++) put(out + 3 * m, ((uint32_t)wavMem[k][i + m]) >> 8, 3);
    web.sendContent((const char *)out, sizeof out);
  }
}

static void ok() { web.send(200, "text/plain", "ok"); }

void setup() {
  Serial.begin(115200);
  prefs.begin("shot", false);
  thDb = prefs.getFloat("th", thDb); offDb = prefs.getFloat("of", offDb);
  freeQ = xQueueCreate(NBUF, sizeof(Capture *)); readyQ = xQueueCreate(NBUF, sizeof(Capture *));
  while (nWav < 20 && (wavMem[nWav] = (int32_t *)ps_malloc(CAP * 4))) { wavId[nWav] = 0; nWav++; }
  for (int i = 0; i < NBUF; i++) {
    bufs[i].pcm = (int32_t *)ps_malloc(CAP * 4);
    if (!bufs[i].pcm) { while (true) { Serial.println("No PSRAM: enable it in Tools > PSRAM"); delay(2000); } }
    Capture *c = &bufs[i]; xQueueSend(freeQ, &c, 0);
  }
  det.begin(); applyThreshold();

  WiFi.softAP("ShotMeter-" UNIT, AP_PASS);
  web.on("/", [] { web.send_P(200, "text/html", PAGE); });
  web.on("/data", sendData); web.on("/csv", sendCsv); web.on("/wav", sendWav);
  web.on("/set", HTTP_POST, [] {
    String in = web.arg("name"), out;
    for (char c : in) if (isalnum((unsigned char)c) || c == ' ' || c == '-' || c == '_' || c == '.') out += c;
    out.trim(); if (!out.length()) out = "Unnamed";
    strlcpy(setName, out.c_str(), sizeof setName); ok();
  });
  web.on("/cfg", HTTP_POST, [] {
    thDb = constrain(web.arg("th").toFloat(), 80.0f, 125.0f);
    offDb = constrain(web.arg("of").toFloat(), -20.0f, 20.0f);
    prefs.putFloat("th", thDb); prefs.putFloat("of", offDb); applyThreshold(); ok();
  });
  web.on("/del", HTTP_POST, [] {
    uint32_t id = web.arg("id").toInt();
    for (size_t i = 0; i < shots.size(); i++) if (shots[i].id == id) { shots.erase(shots.begin() + i); break; }
    ok();
  });
  web.on("/clear", HTTP_POST, [] { shots.clear(); ok(); });
  web.begin();
  startI2S();
  delay(500);                        // let the ADC settle
  xTaskCreatePinnedToCore(sampler, "sampler", 6144, nullptr, 10, nullptr, 1);
}

void loop() {
  web.handleClient();
  Capture *c;
  if (xQueueReceive(readyQ, &c, 0)) {
    Shot s; s.id = nextId++; s.db = toDb(c->peak); s.hot = toDb(c->rawPeak) > HOT_DB;
    strlcpy(s.set, setName, sizeof s.set);
    if (shots.size() >= MAX_SHOTS) shots.erase(shots.begin());
    shots.push_back(s);
    if (nWav) { int k = s.id % nWav; memcpy(wavMem[k], c->pcm, CAP * 4); wavId[k] = s.id; }
    xQueueSend(freeQ, &c, 0);
    Serial.printf("Shot %u  %s  %.1f dB%s\n", (unsigned)s.id, s.set, s.db + offDb, s.hot ? "  TOO LOUD" : "");
  }
  delay(1);
}
