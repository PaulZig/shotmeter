//! ShotMeter firmware: ESP32-S3 + PCM1808 I2S ADC + PUI AOM-5035L-HD3-LW100-R microphone.
//! Join Wi-Fi "ShotMeter-<UNIT>", then open http://192.168.4.1
//!
//! Tasks: the sampler thread (core 1, high priority) reads I2S and runs the detector; the
//! main thread stores finished shots; the HTTP server serves the page and data. Capture
//! buffers move between the sampler and main thread over two channels, so the sampler
//! never allocates or waits on a lock.

mod i2s;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{anyhow, Result};
use esp_idf_svc::eventloop::EspSystemEventLoop;
use esp_idf_svc::hal::cpu::Core;
use esp_idf_svc::hal::peripherals::Peripherals;
use esp_idf_svc::hal::task::thread::ThreadSpawnConfiguration;
use esp_idf_svc::http::server::{Configuration as HttpConfig, EspHttpConnection, EspHttpServer, Request};
use esp_idf_svc::http::Method;
use esp_idf_svc::io::Write;
use esp_idf_svc::nvs::{EspDefaultNvsPartition, EspNvs, NvsDefault};
use esp_idf_svc::ipv4::{self, Ipv4Addr};
use esp_idf_svc::netif::{EspNetif, NetifConfiguration, NetifStack};
use esp_idf_svc::wifi::{AccessPointConfiguration, AuthMethod, BlockingWifi, Configuration, EspWifi, WifiDriver};
use serde_json::json;
use shotmeter::dsp::{self, Capture, Detector, CAP, FS, HOT_DB};
use shotmeter::{form, wav};

// Change UNIT for each meter you build. Change the password too (8+ characters).
const UNIT: &str = "1";
const AP_PASS: &str = "changeme123";

// PCM1808 pins. Any free GPIOs work; avoid 26-37 on boards with octal PSRAM.
const PINS: i2s::Pins = i2s::Pins {
    mclk: 4, // SCKI
    bclk: 5, // BCK
    ws: 6,   // LRCK
    din: 7,  // DOUT
};

const MAX_SHOTS: usize = 200;
const NBUF: usize = 3; // capture buffers shared by sampler and main thread
const NWAV: usize = 20; // recordings kept for download, newest overwrite oldest
const NAME_MAX: usize = 24;

static PAGE: &str = include_str!("page.html");

struct Shot {
    id: u32,
    db: f32,
    hot: bool,
    set: String,
}

struct WavSlot {
    id: u32, // 0 = empty
    pcm: Arc<Vec<i32>>,
}

struct State {
    shots: VecDeque<Shot>,
    set_name: String,
    th_db: f32,
    off_db: f32,
    wav: Vec<WavSlot>,
    next_id: u32,
}

impl State {
    fn wav_for(&self, id: u32) -> Option<Arc<Vec<i32>>> {
        self.wav.iter().find(|w| w.id == id && id != 0).map(|w| w.pcm.clone())
    }
}

struct Shared {
    state: Mutex<State>,
    nvs: Mutex<EspNvs<NvsDefault>>,
    threshold: AtomicU32, // f32 bits, fraction of full scale, read by the sampler
    missed: AtomicU32,
}

impl Shared {
    fn apply_threshold(&self, st: &State) {
        self.threshold.store(dsp::from_db(st.th_db - st.off_db).to_bits(), Relaxed);
    }
}

fn main() -> Result<()> {
    esp_idf_svc::sys::link_patches();
    esp_idf_svc::log::EspLogger::initialize_default();

    let p = Peripherals::take()?;
    let sysloop = EspSystemEventLoop::take()?;
    let part = EspDefaultNvsPartition::take()?;
    let nvs = EspNvs::new(part.clone(), "shot", true)?;
    let load = |key: &str, default: f32| nvs.get_u32(key).ok().flatten().map(f32::from_bits).unwrap_or(default);
    let (th_db, off_db) = (load("th", 110.0), load("of", 0.0));

    // Capture and WAV buffers are ~77 KB each and land in PSRAM (CONFIG_SPIRAM_USE_MALLOC).
    if unsafe { esp_idf_svc::sys::heap_caps_get_total_size(esp_idf_svc::sys::MALLOC_CAP_SPIRAM) } == 0 {
        loop {
            log::error!("No PSRAM: this needs an ESP32-S3 board with PSRAM (e.g. N16R8)");
            std::thread::sleep(Duration::from_secs(2));
        }
    }
    let (free_tx, free_rx) = sync_channel::<Capture>(NBUF);
    let (ready_tx, ready_rx) = sync_channel::<Capture>(NBUF);
    for _ in 0..NBUF {
        free_tx.send(Capture::try_new().ok_or(anyhow!("out of memory for capture buffers"))?)?;
    }
    let mut wav = Vec::new();
    while wav.len() < NWAV {
        let mut v = Vec::new();
        if v.try_reserve_exact(CAP).is_err() {
            break;
        }
        v.resize(CAP, 0);
        wav.push(WavSlot { id: 0, pcm: Arc::new(v) });
    }
    log::info!("{} WAV slots", wav.len());

    let state = State { shots: VecDeque::new(), set_name: "Setup 1".into(), th_db, off_db, wav, next_id: 1 };
    let shared = Arc::new(Shared {
        state: Mutex::new(state),
        nvs: Mutex::new(nvs),
        threshold: AtomicU32::new(0),
        missed: AtomicU32::new(0),
    });
    shared.apply_threshold(&shared.state.lock().unwrap());

    // esp-idf-svc's default access point address is 192.168.71.1; keep the C++ version's.
    let ap_netif = EspNetif::new_with_conf(&NetifConfiguration {
        ip_configuration: Some(ipv4::Configuration::Router(ipv4::RouterConfiguration {
            subnet: ipv4::Subnet { gateway: Ipv4Addr::new(192, 168, 4, 1), mask: ipv4::Mask(24) },
            dhcp_enabled: true,
            dns: None,
            secondary_dns: None,
        })),
        ..NetifConfiguration::wifi_default_router()
    })?;
    let driver = WifiDriver::new(p.modem, sysloop.clone(), Some(part))?;
    let esp_wifi = EspWifi::wrap_all(driver, EspNetif::new(NetifStack::Sta)?, ap_netif)?;
    let mut wifi = BlockingWifi::wrap(esp_wifi, sysloop)?;
    let ssid = format!("ShotMeter-{UNIT}");
    wifi.set_configuration(&Configuration::AccessPoint(AccessPointConfiguration {
        ssid: ssid.as_str().try_into().map_err(|_| anyhow!("SSID too long"))?,
        password: AP_PASS.try_into().map_err(|_| anyhow!("password too long"))?,
        auth_method: AuthMethod::WPA2Personal,
        channel: 6,
        max_connections: 4,
        ..Default::default()
    }))?;
    wifi.start()?;
    log::info!("Wi-Fi {ssid} up, http://192.168.4.1");

    let _server = web(&shared)?;

    let rx = i2s::Rx::start(FS, PINS)?;
    std::thread::sleep(Duration::from_millis(500)); // let the ADC settle
    ThreadSpawnConfiguration { name: Some(c"sampler"), priority: 10, pin_to_core: Some(Core::Core1), ..Default::default() }
        .set()?;
    let sh = shared.clone();
    std::thread::Builder::new().stack_size(8192).spawn(move || sampler(rx, free_rx, ready_tx, sh))?;
    ThreadSpawnConfiguration::default().set()?;

    loop {
        let c = ready_rx.recv()?;
        store(&shared, &c);
        free_tx.send(c)?;
    }
}

fn sampler(mut rx: i2s::Rx, free: Receiver<Capture>, ready: SyncSender<Capture>, sh: Arc<Shared>) {
    let mut buf = vec![0i32; 480 * 2];
    let mut det = Detector::new();
    let mut spare: Option<Capture> = None;
    loop {
        det.threshold = f32::from_bits(sh.threshold.load(Relaxed));
        let Ok(n) = rx.read(&mut buf, 1000) else { continue };
        for lr in buf[..n].chunks_exact(2) {
            let diff = (lr[0] >> 1) - (lr[1] >> 1); // mic signal minus mic ground
            if spare.is_none() {
                spare = free.try_recv().ok();
            }
            let fed = det.feed(diff, &mut spare);
            if fed.missed {
                sh.missed.fetch_add(1, Relaxed);
            }
            if let Some(c) = fed.done {
                let _ = ready.try_send(c); // cannot fail: only NBUF buffers exist
            }
        }
    }
}

fn store(sh: &Shared, c: &Capture) {
    let mut st = sh.state.lock().unwrap();
    let id = st.next_id;
    st.next_id += 1;
    let shot = Shot { id, db: dsp::to_db(c.peak), hot: dsp::to_db(c.raw_peak) > HOT_DB, set: st.set_name.clone() };
    log::info!("Shot {id}  {}  {:.1} dB{}", shot.set, shot.db + st.off_db, if shot.hot { "  TOO LOUD" } else { "" });
    if st.shots.len() >= MAX_SHOTS {
        st.shots.pop_front();
    }
    st.shots.push_back(shot);
    if !st.wav.is_empty() {
        let k = id as usize % st.wav.len();
        let slot = &mut st.wav[k];
        // If that slot is being downloaded right now, keep it and skip this recording.
        if let Some(v) = Arc::get_mut(&mut slot.pcm) {
            v.copy_from_slice(&c.pcm);
            slot.id = id;
        }
    }
}

type Req<'a, 'r> = Request<&'a mut EspHttpConnection<'r>>;

fn send(req: Req, ctype: &str, body: &[u8]) -> Result<()> {
    req.into_response(200, None, &[("Content-Type", ctype), ("Cache-Control", "no-store")])?.write_all(body)?;
    Ok(())
}

fn ok(req: Req) -> Result<()> {
    send(req, "text/plain", b"ok")
}

fn body(req: &mut Req) -> Result<String> {
    let mut buf = [0u8; 256];
    let mut n = 0;
    while n < buf.len() {
        let k = req.read(&mut buf[n..])?;
        if k == 0 {
            break;
        }
        n += k;
    }
    Ok(String::from_utf8_lossy(&buf[..n]).into_owned())
}

fn r2(x: f32) -> f64 {
    (x as f64 * 100.0).round() / 100.0
}

fn web(shared: &Arc<Shared>) -> Result<EspHttpServer<'static>> {
    let mut server = EspHttpServer::new(&HttpConfig { stack_size: 10240, ..Default::default() })?;

    server.fn_handler("/", Method::Get, |req| send(req, "text/html", PAGE.as_bytes()))?;

    let sh = shared.clone();
    server.fn_handler("/data", Method::Get, move |req| {
        let j = {
            let st = sh.state.lock().unwrap();
            let shots: Vec<_> = st
                .shots
                .iter()
                .map(|s| {
                    json!({"id": s.id, "db": r2(s.db + st.off_db), "hot": s.hot,
                           "wav": st.wav_for(s.id).is_some(), "set": s.set})
                })
                .collect();
            json!({"set": st.set_name, "th": st.th_db.round(), "of": (st.off_db as f64 * 10.0).round() / 10.0,
                   "missed": sh.missed.load(Relaxed), "gaps": i2s::GAPS.load(Relaxed), "shots": shots})
            .to_string()
        };
        send(req, "application/json", j.as_bytes())
    })?;

    let sh = shared.clone();
    server.fn_handler("/csv", Method::Get, move |req| {
        let mut c = String::from("shot,setup,peak_db_nominal,too_loud\n");
        {
            let st = sh.state.lock().unwrap();
            for s in &st.shots {
                c += &format!("{},{},{:.2},{}\n", s.id, s.set, s.db + st.off_db, s.hot as u8);
            }
        }
        req.into_response(200, None, &[("Content-Type", "text/csv"), ("Content-Disposition", "attachment; filename=shots.csv")])?
            .write_all(c.as_bytes())?;
        Ok::<_, anyhow::Error>(())
    })?;

    let sh = shared.clone();
    server.fn_handler("/wav", Method::Get, move |req| {
        let id: u32 = form::get(form::query(req.uri()), "id").and_then(|v| v.parse().ok()).unwrap_or(0);
        let Some(pcm) = sh.state.lock().unwrap().wav_for(id) else {
            req.into_response(404, None, &[("Content-Type", "text/plain")])?.write_all(b"Recording no longer stored")?;
            return Ok(());
        };
        let disp = format!("attachment; filename=shot{id}.wav");
        let mut resp = req.into_response(200, None, &[("Content-Type", "audio/wav"), ("Content-Disposition", &disp)])?;
        resp.write_all(&wav::header(FS, CAP as u32))?;
        let mut out = [0u8; 3 * 480];
        for chunk in pcm.chunks(480) {
            let n = wav::pack24(chunk, &mut out);
            resp.write_all(&out[..n])?;
        }
        Ok::<_, anyhow::Error>(())
    })?;

    let sh = shared.clone();
    server.fn_handler("/set", Method::Post, move |mut req| {
        let b = body(&mut req)?;
        sh.state.lock().unwrap().set_name = form::clean_name(&form::get(&b, "name").unwrap_or_default(), NAME_MAX);
        ok(req)
    })?;

    let sh = shared.clone();
    server.fn_handler("/cfg", Method::Post, move |mut req| {
        let b = body(&mut req)?;
        let num = |k| form::get(&b, k).and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| v.is_finite());
        let mut st = sh.state.lock().unwrap();
        // A missing or unreadable field keeps its current value.
        st.th_db = num("th").map_or(st.th_db, |v| v.clamp(80.0, 125.0));
        st.off_db = num("of").map_or(st.off_db, |v| v.clamp(-20.0, 20.0));
        sh.apply_threshold(&st);
        let nvs = sh.nvs.lock().unwrap();
        nvs.set_u32("th", st.th_db.to_bits())?;
        nvs.set_u32("of", st.off_db.to_bits())?;
        drop((st, nvs));
        ok(req)
    })?;

    let sh = shared.clone();
    server.fn_handler("/del", Method::Post, move |mut req| {
        let b = body(&mut req)?;
        if let Some(id) = form::get(&b, "id").and_then(|v| v.parse::<u32>().ok()) {
            sh.state.lock().unwrap().shots.retain(|s| s.id != id);
        }
        ok(req)
    })?;

    let sh = shared.clone();
    server.fn_handler("/clear", Method::Post, move |req| {
        sh.state.lock().unwrap().shots.clear();
        ok(req)
    })?;

    Ok(server)
}
