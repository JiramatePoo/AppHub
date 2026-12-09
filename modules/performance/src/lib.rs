//! Performance page (owner 2026-12-09, ADR 0013): usage and temperature of the CPU, each GPU, memory and each disk,
//! sampled once a second on a worker thread while the page is shown, the same sources Task Manager reads (PDH
//! counters, D3DKMT, storage IOCTLs). CPU temperature on AMD Ryzen comes from the elevated sensors helper
//! (`sensors.rs`, PawnIO driver); other processors use an ACPI thermal zone when the firmware has a real one.

#![forbid(unsafe_code)]

pub mod sample;
pub mod sensors;

use apphub_core::action::Action;
use apphub_core::admin::{OpenError, request_background};
use apphub_core::{layout, log};
use apphub_ui::{BannerKind, Node, Waker};
use apphub_win::{cpu, gpu, pdh, storage, system, token};
use sample::Sensors;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

/// Button: queue PawnIO in Apps (handled by the main window, which owns the Apps queue).
pub const ACT_INSTALL_PAWNIO: u32 = 9100;
/// winget id of the PawnIO driver.
pub const PAWNIO_ID: &str = "namazso.PawnIO";

/// How often the page renews the sensors helper's 45 s lease.
const RENEW: Duration = Duration::from_secs(20);
/// A reading older than this is stale (the helper stopped). Longer than a few skipped samples while another hardware
/// tool holds the PCI lock (the helper gives up after 5), so those don't flash "didn't answer".
const FRESH_MS: i64 = 15_000;
/// How long a state answer (missing, blocked) stays valid: the helper writes it once and exits; the next request
/// writes it again.
const STATE_FRESH: Duration = Duration::from_secs(45);
/// Without any answer this long after the last one (or the first request), the helper isn't running.
const NO_ANSWER: Duration = Duration::from_secs(15);

/// CPU temperature as the page shows it.
#[derive(Debug, Clone, PartialEq)]
enum CpuTemp {
    /// Still starting (first seconds).
    Waiting,
    Value {
        tctl: f32,
        ccds: Vec<f32>,
    },
    /// PawnIO not installed: the page offers to install it.
    NeedsDriver,
    /// Shown as "Temperature: not available (<reason>)".
    Unavailable(String),
}

#[derive(Debug, Clone)]
struct GpuRow {
    name: String,
    usage: Option<f64>,
    used: Option<u64>,
    total: u64,
    temp: Option<f32>,
}

#[derive(Debug, Clone)]
struct DiskRow {
    number: u32,
    letters: String,
    model: String,
    active: Option<f64>,
    read: Option<f64>,
    write: Option<f64>,
    temp: Option<f32>,
}

#[derive(Debug, Clone)]
struct Snapshot {
    cpu_name: String,
    cpu: Option<f64>,
    cpu_temp: CpuTemp,
    gpus: Vec<GpuRow>,
    memory: Option<(u64, u64)>,
    /// Memory row title and module detail from SMBIOS ("G.Skill F5-…", "6000 MT/s").
    modules: (String, String),
    disks: Vec<DiskRow>,
    /// Performance counters unavailable (turned off or damaged): the reason.
    counters: Option<String>,
}

pub struct PerformancePage {
    alive: Option<Arc<AtomicBool>>,
    rx: Option<Receiver<Snapshot>>,
    snap: Option<Snapshot>,
}

impl Default for PerformancePage {
    fn default() -> Self {
        Self::new()
    }
}

impl PerformancePage {
    pub fn new() -> Self {
        Self {
            alive: None,
            rx: None,
            snap: None,
        }
    }

    /// Starts sampling (page shown). Idempotent.
    pub fn start(&mut self, waker: Waker) {
        if self.alive.is_some() {
            return;
        }
        let alive = Arc::new(AtomicBool::new(true));
        let (tx, rx) = channel();
        let a = alive.clone();
        std::thread::spawn(move || worker(a, tx, waker));
        self.alive = Some(alive);
        self.rx = Some(rx);
    }

    /// Stops sampling (page left). The last values stay for the next visit's first frame.
    pub fn stop(&mut self) {
        if let Some(a) = self.alive.take() {
            a.store(false, Ordering::Relaxed);
        }
        self.rx = None;
    }

    pub fn wake(&mut self) {
        if let Some(rx) = &self.rx
            && let Some(s) = rx.try_iter().last()
        {
            self.snap = Some(s);
        }
    }

    pub fn nodes(&self) -> Vec<Node> {
        let mut v = Vec::new();
        let Some(s) = &self.snap else {
            v.push(Node::Muted("Loading…".into()));
            return v;
        };
        if let Some(e) = &s.counters {
            v.push(Node::Banner(
                BannerKind::Warn,
                format!("Usage isn't available: Windows performance counters are turned off or damaged ({e})."),
            ));
        }
        header(&mut v, "CPU");
        // The temperature sits next to the usage (owner 2026-12-09); the detail line only says why it's missing.
        let (temp, detail) = match &s.cpu_temp {
            CpuTemp::Waiting => (None, "Temperature: reading…".to_string()),
            // Per-CCD values stay in `run\sensors` but aren't shown (owner 2026-12-09: one line is enough).
            CpuTemp::Value { tctl, .. } => (Some(*tctl), String::new()),
            CpuTemp::NeedsDriver => (None, "Temperature: needs the PawnIO driver".to_string()),
            CpuTemp::Unavailable(why) => (None, format!("Temperature: not available ({why})")),
        };
        v.push(meter(&s.cpu_name, s.cpu, temp, detail));
        if s.cpu_temp == CpuTemp::NeedsDriver {
            v.push(Node::Item {
                text: "CPU temperature needs PawnIO, a free hardware access driver.".into(),
                muted: true,
                buttons: vec![(ACT_INSTALL_PAWNIO, "Install PawnIO".into(), true)],
            });
        }
        if !s.gpus.is_empty() {
            header(&mut v, "GPU");
            for g in &s.gpus {
                let mut d = Vec::new();
                if g.total > 0
                    && let Some(u) = g.used
                {
                    d.push(format!(
                        "Memory {} / {}",
                        sample::gb(u).trim_end_matches(" GB"),
                        sample::gb(g.total)
                    ));
                }
                v.push(meter(&g.name, g.usage, g.temp, d.join(" · ")));
            }
        }
        header(&mut v, "Memory");
        let (mem_title, mem_detail) = &s.modules;
        let with_modules = |t: String| {
            if mem_detail.is_empty() {
                t
            } else {
                format!("{t} · {mem_detail}")
            }
        };
        match s.memory {
            Some((total, avail)) => {
                let used = total - avail;
                let p = used as f64 * 100.0 / total as f64;
                let in_use = format!(
                    "In use {} / {}",
                    sample::gb(used).trim_end_matches(" GB"),
                    sample::gb(total)
                );
                v.push(meter(mem_title, Some(p), None, with_modules(in_use)));
            }
            None => v.push(meter(mem_title, None, None, with_modules("Not available".into()))),
        }
        if !s.disks.is_empty() {
            header(&mut v, "Disk");
            for d in &s.disks {
                let title = match (d.letters.is_empty(), d.model.is_empty()) {
                    (true, true) => format!("Disk {}", d.number),
                    (true, false) => format!("Disk {} · {}", d.number, d.model),
                    (false, true) => format!("Disk {} ({})", d.number, d.letters),
                    (false, false) => format!("Disk {} ({}) · {}", d.number, d.letters, d.model),
                };
                let speeds = match (d.read, d.write) {
                    (Some(r), Some(w)) => format!("Read {} · Write {}", sample::speed(r), sample::speed(w)),
                    _ => String::new(),
                };
                v.push(meter(&title, d.active, d.temp, speeds));
            }
        }
        v
    }

    /// True when `id` belongs to this page and needs the main window (install PawnIO through Apps).
    pub fn wants_pawnio(&self, id: u32) -> bool {
        id == ACT_INSTALL_PAWNIO
    }
}

impl Drop for PerformancePage {
    fn drop(&mut self) {
        self.stop();
    }
}

fn header(v: &mut Vec<Node>, text: &str) {
    v.push(Node::Header {
        text: text.into(),
        dim: false,
    });
}

/// Value text: the temperature when known, then usage ("52 °C · 23%", "23%", "52 °C · —"; owner 2026-12-09).
fn meter(title: &str, value: Option<f64>, temp: Option<f32>, detail: String) -> Node {
    let usage = value
        .map(|p| format!("{}%", sample::pct(p)))
        .unwrap_or_else(|| "—".into());
    Node::Meter {
        title: title.into(),
        value: match temp {
            Some(t) => format!("{} · {usage}", sample::celsius(t)),
            None => usage,
        },
        detail,
        pct: value.map(sample::pct),
    }
}

/// Counters of one page visit. Each `add` may fail on its own (a PC without WDDM 2 GPUs has no GPU Engine set).
struct Counters {
    q: pdh::Query,
    cpu: pdh::Counter,
    gpu_engine: Option<pdh::Counter>,
    gpu_memory: Option<pdh::Counter>,
    disk_idle: Option<pdh::Counter>,
    disk_read: Option<pdh::Counter>,
    disk_write: Option<pdh::Counter>,
    zones: Option<pdh::Counter>,
}

fn open_counters(want_zones: bool) -> Result<Counters, String> {
    let mut q = pdh::Query::open().map_err(|e| e.to_string())?;
    let cpu = q
        .add(r"\Processor Information(_Total)\% Processor Utility")
        .map_err(|e| e.to_string())?;
    let gpu_engine = q.add(r"\GPU Engine(*)\Utilization Percentage").ok();
    let gpu_memory = q.add(r"\GPU Adapter Memory(*)\Dedicated Usage").ok();
    let disk_idle = q.add(r"\PhysicalDisk(*)\% Idle Time").ok();
    let disk_read = q.add(r"\PhysicalDisk(*)\Disk Read Bytes/sec").ok();
    let disk_write = q.add(r"\PhysicalDisk(*)\Disk Write Bytes/sec").ok();
    let zones = if want_zones {
        q.add(r"\Thermal Zone Information(*)\High Precision Temperature").ok()
    } else {
        None
    };
    Ok(Counters {
        q,
        cpu,
        gpu_engine,
        gpu_memory,
        disk_idle,
        disk_read,
        disk_write,
        zones,
    })
}

/// Where the CPU temperature comes from on this PC.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TempSource {
    /// Elevated helper + PawnIO (AMD Zen).
    Helper,
    /// ACPI thermal zone (laptops and some desktops).
    Zone,
}

/// The CPU temperature from the helper's file, and whether the helper answered (a fresh reading or state). `since`:
/// the last answer seen this visit, else the first request.
fn helper_temp(since: Option<Instant>) -> (CpuTemp, bool) {
    let path = layout::sensors_file();
    // A modification time in the future (the clock was set back) counts as fresh.
    let fresh_state = std::fs::metadata(&path)
        .and_then(|m| m.modified())
        .ok()
        .map(|t| std::time::SystemTime::now().duration_since(t).unwrap_or_default())
        .is_some_and(|age| age <= STATE_FRESH);
    let parsed = std::fs::read(&path)
        .ok()
        .and_then(|b| Sensors::parse(&String::from_utf8_lossy(&b)));
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let late = since.is_some_and(|t| t.elapsed() > NO_ANSWER);
    let answer = match parsed {
        Some(Sensors::Reading { time, tctl, ccds }) if (now_ms - time).abs() <= FRESH_MS => {
            Some(CpuTemp::Value { tctl, ccds })
        }
        Some(Sensors::Missing) if fresh_state => Some(CpuTemp::NeedsDriver),
        Some(Sensors::Blocked) if fresh_state => Some(CpuTemp::Unavailable("the PawnIO driver is blocked".into())),
        Some(Sensors::Unsupported) if fresh_state => Some(CpuTemp::Unavailable("unsupported processor".into())),
        Some(Sensors::Failed(why)) if fresh_state => Some(CpuTemp::Unavailable(why)),
        _ => None,
    };
    match answer {
        Some(t) => (t, true),
        None if late => (CpuTemp::Unavailable("the admin task didn't answer".into()), false),
        None => (CpuTemp::Waiting, false),
    }
}

fn worker(alive: Arc<AtomicBool>, tx: Sender<Snapshot>, waker: Waker) {
    let id = cpu::id();
    let source = if sensors::supported(&id) {
        TempSource::Helper
    } else {
        TempSource::Zone
    };
    // Installed modules don't change while the page is open: read the firmware table once per visit.
    let modules = sample::memory_summary(&system::smbios().map(|t| sample::memory_slots(&t)).unwrap_or_default());
    let cpu_name = apphub_win::reg::get_string(
        apphub_win::reg::Root::LocalMachine,
        r"HARDWARE\DESCRIPTION\System\CentralProcessor\0",
        "ProcessorNameString",
    )
    .map(|s| s.trim().to_string())
    .filter(|s| !s.is_empty())
    .unwrap_or_else(|| "CPU".into());
    // Why the helper can't run here, if it can't.
    let blocked: Option<&str> = if source != TempSource::Helper {
        None
    } else if token::admin_protection_on() {
        Some("Administrator Protection is on")
    } else if !layout::installed_exe().exists() {
        Some("App Hub isn't installed")
    } else {
        None
    };
    let mut counters = open_counters(source == TempSource::Zone);
    if let Err(e) = &counters {
        log::warn(&format!("performance: counters unavailable ({e})"));
    }
    // Rate counters (CPU %, GPU %, disk activity) need two collections. Prime them 250 ms before the first snapshot so
    // the page opens with values, not "—" and missing disk rows that fill in a second later (owner 2026-12-09).
    if let Ok(c) = &mut counters {
        let _ = c.q.collect();
        std::thread::sleep(Duration::from_millis(250));
        if !alive.load(Ordering::Relaxed) {
            return;
        }
    }
    let mut drives: Vec<storage::Drive> = Vec::new();
    // Drive numbers of the last refresh, including those whose details couldn't be read (not retried every second).
    let mut drive_numbers: Vec<u32> = Vec::new();
    let mut disk_temps: Vec<(u32, Option<f32>)> = Vec::new();
    let mut last_request: Option<Instant> = None;
    let mut first_request: Option<Instant> = None;
    let mut answered_at: Option<Instant> = None;
    // A failed request (task missing or disabled, other user) ends the renewals for this visit.
    let mut request_error: Option<String> = None;
    let mut tick: u64 = 0;
    while alive.load(Ordering::Relaxed) {
        // CPU temperature: keep the helper's lease alive.
        if source == TempSource::Helper
            && blocked.is_none()
            && request_error.is_none()
            && last_request.is_none_or(|t| t.elapsed() >= RENEW)
        {
            last_request = Some(Instant::now());
            first_request.get_or_insert_with(Instant::now);
            // Task only: never a UAC prompt from a page that is merely open (review 2026-12-09).
            request_error = match request_background(Action::Sensors) {
                Ok(_) => None,
                Err(OpenError::NotInstalled) => Some("App Hub isn't installed".into()),
                Err(OpenError::Cancelled) => Some("cancelled at the Windows prompt".into()),
                Err(OpenError::Failed(e)) => Some(e),
            };
        }
        let mut snap = Snapshot {
            cpu_name: cpu_name.clone(),
            modules: modules.clone(),
            cpu: None,
            cpu_temp: CpuTemp::Waiting,
            gpus: Vec::new(),
            memory: system::memory(),
            disks: Vec::new(),
            counters: counters.as_ref().err().cloned(),
        };
        let (mut engines, mut vram, mut idle, mut read, mut write, mut zones) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
        // GPU usage is known only when the GPU Engine set exists and this tick's sample worked.
        let mut engines_known = false;
        if let Ok(c) = &mut counters
            && c.q.collect().is_ok()
        {
            engines_known = c.gpu_engine.is_some();
            snap.cpu = c.q.value(c.cpu);
            let arr = |x: Option<pdh::Counter>| x.map(|k| c.q.array(k)).unwrap_or_default();
            engines = sample::gpu_utilization(&arr(c.gpu_engine));
            vram = sample::gpu_memory(&arr(c.gpu_memory));
            idle = sample::disk_instances(&arr(c.disk_idle));
            read = sample::disk_instances(&arr(c.disk_read));
            write = sample::disk_instances(&arr(c.disk_write));
            zones = arr(c.zones);
        }
        snap.cpu_temp = match (source, blocked, &request_error) {
            (TempSource::Helper, Some(why), _) => CpuTemp::Unavailable(why.into()),
            (TempSource::Helper, None, Some(e)) => CpuTemp::Unavailable(e.clone()),
            (TempSource::Helper, None, None) => {
                let (t, answered) = helper_temp(answered_at.or(first_request));
                if answered {
                    answered_at = Some(Instant::now());
                }
                t
            }
            (TempSource::Zone, _, _) => match sample::zone_temperature(&zones) {
                Some(t) => CpuTemp::Value {
                    tctl: t,
                    ccds: Vec::new(),
                },
                None if tick < 2 => CpuTemp::Waiting,
                None => CpuTemp::Unavailable("this PC doesn't report it".into()),
            },
        };
        for a in gpu::adapters() {
            snap.gpus.push(GpuRow {
                usage: engines.iter().find(|(l, _)| *l == a.luid).map(|x| x.1).or(
                    // An adapter with no engine instances is idle (no process uses it).
                    engines_known.then_some(0.0),
                ),
                used: vram.iter().find(|(l, _)| *l == a.luid).map(|x| x.1),
                total: a.dedicated,
                temp: a.temp_c,
                name: a.name,
            });
        }
        // Drives: the PDH instance list says which exist. Details are read again when that set changes (a drive
        // removed and another plugged in can reuse a number, so also every 30 s), temperatures every 5 s and right
        // after a refresh.
        let mut numbers: Vec<u32> = idle.iter().map(|x| x.0).collect();
        numbers.sort_unstable();
        let refreshed = numbers != drive_numbers || tick.is_multiple_of(30);
        if refreshed {
            drives = numbers.iter().filter_map(|n| storage::drive(*n)).collect();
            drive_numbers = numbers;
        }
        if refreshed || tick.is_multiple_of(5) {
            disk_temps = drives.iter().map(|d| (d.number, storage::temperature(d))).collect();
        }
        for (n, letters, idle_pct) in &idle {
            let model = drives
                .iter()
                .find(|d| d.number == *n)
                .map(|d| d.model.clone())
                .unwrap_or_default();
            snap.disks.push(DiskRow {
                number: *n,
                letters: letters.clone(),
                model,
                active: idle_pct.is_finite().then(|| (100.0 - idle_pct).clamp(0.0, 100.0)),
                read: sample::disk_value(&read, *n),
                write: sample::disk_value(&write, *n),
                temp: disk_temps.iter().find(|x| x.0 == *n).and_then(|x| x.1),
            });
        }
        if tx.send(snap).is_err() {
            return;
        }
        waker.wake();
        tick += 1;
        // 1 s pace, checking for the page being left every 100 ms.
        for _ in 0..10 {
            if !alive.load(Ordering::Relaxed) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meter_text() {
        let value = |n: Node| match n {
            Node::Meter { value, pct, .. } => (value, pct),
            n => panic!("{n:?}"),
        };
        assert_eq!(
            value(meter("CPU", Some(23.4), None, "x".into())),
            ("23%".into(), Some(23))
        );
        assert_eq!(
            value(meter("CPU", Some(23.4), Some(51.6), String::new())),
            ("52 °C · 23%".into(), Some(23))
        );
        assert_eq!(
            value(meter("CPU", None, Some(40.0), String::new())),
            ("40 °C · —".into(), None)
        );
        assert_eq!(value(meter("CPU", None, None, String::new())), ("—".into(), None));
    }

    #[test]
    fn page_without_a_sample_says_loading() {
        let p = PerformancePage::new();
        assert_eq!(p.nodes(), vec![Node::Muted("Loading…".into())]);
    }
}
