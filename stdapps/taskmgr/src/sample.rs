//! Numbers about programs and the machine, and how they went over the last minute.

use abi::{CpuStat, ProcInfo};

/// Values that a chart holds: one for each second.
pub const HISTORY: usize = 60;
const ZOMBIE: u32 = 3;

/// A program that runs.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub pid: u32,
    pub name: String,
    /// Of all cores together, in percent.
    pub cpu: f32,
    pub memory: u64,
    pub threads: u32,
    pub windows: u32,
    pub core: u32,
    pub works: bool,
}

/// What the machine tells about one moment.
struct Moment {
    at: u64,
    programs: Vec<ProcInfo>,
    cores: Vec<CpuStat>,
    screen: abi::WmStats,
    net: abi::NetInfo,
}

impl Moment {
    fn now() -> Self {
        Self { at: rt::time::uptime_ms(), programs: rt::proc::ps(), cores: rt::cpu_stats(), screen: rt::win::wm_stats(), net: rt::net::info() }
    }
}

pub struct Stats {
    before: Moment,
    pub rows: Vec<Row>,
    /// In percent, one line for each core.
    pub cores: Vec<Vec<f32>>,
    /// Programs that wait for each core.
    pub waiting: Vec<u32>,
    pub cpu: Vec<f32>,
    pub memory: Vec<f32>,
    /// Packets in a second.
    pub sent: Vec<f32>,
    pub received: Vec<f32>,
    pub frames: Vec<f32>,
    /// To put a frame of the screen together, in milliseconds.
    pub frame_ms: f32,
}

impl Stats {
    pub fn new() -> Self {
        // What is not known yet leaves a gap.
        let empty = || vec![f32::NAN; HISTORY];
        let before = Moment::now();
        let rows = rows(&before.programs, &before.programs, 1, 1);
        Self {
            before,
            rows,
            cores: Vec::new(),
            waiting: Vec::new(),
            cpu: empty(),
            memory: empty(),
            sent: empty(),
            received: empty(),
            frames: empty(),
            frame_ms: 0.0,
        }
    }

    pub fn update(&mut self) {
        let (now, before) = (Moment::now(), &self.before);
        let ms = now.at.saturating_sub(before.at).max(1);
        let rate = |new: u64, old: u64| new.saturating_sub(old) as f32 * 1000.0 / ms as f32;
        self.rows = rows(&before.programs, &now.programs, ms, now.cores.len());

        let busy: Vec<f32> = now.cores.iter().enumerate().map(|(i, c)| busy(before.cores.get(i).unwrap_or(c), c)).collect();
        self.cores.resize(busy.len(), vec![f32::NAN; HISTORY]);
        self.cores.iter_mut().zip(&busy).for_each(|(h, v)| push(h, *v));
        self.waiting = now.cores.iter().map(|c| c.runnable).collect();
        push(&mut self.cpu, busy.iter().sum::<f32>() / busy.len().max(1) as f32);

        let m = rt::sysinfo();
        push(&mut self.memory, m.total_mem.saturating_sub(m.free_mem) as f32 * 100.0 / m.total_mem.max(1) as f32);
        push(&mut self.sent, rate(now.net.tx_packets, before.net.tx_packets));
        push(&mut self.received, rate(now.net.rx_packets, before.net.rx_packets));

        let frames = now.screen.frames.saturating_sub(before.screen.frames);
        push(&mut self.frames, rate(now.screen.frames, before.screen.frames));
        let spent = now.screen.compose_ns_total.saturating_sub(before.screen.compose_ns_total);
        self.frame_ms = spent as f32 / frames.max(1) as f32 / 1e6;
        self.before = now;
    }
}

/// The last value of a history.
pub fn last(h: &[f32]) -> f32 {
    h.last().copied().filter(|v| v.is_finite()).unwrap_or(0.0)
}

fn push(h: &mut Vec<f32>, v: f32) {
    if h.len() >= HISTORY {
        h.remove(0);
    }
    h.push(v);
}

/// How busy a core was between two moments, in percent.
fn busy(a: &CpuStat, b: &CpuStat) -> f32 {
    let (busy, idle) = (b.busy_ms.saturating_sub(a.busy_ms), b.idle_ms.saturating_sub(a.idle_ms));
    busy as f32 * 100.0 / (busy + idle).max(1) as f32
}

fn rows(before: &[ProcInfo], now: &[ProcInfo], ms: u64, cores: usize) -> Vec<Row> {
    let one = |p: &ProcInfo| {
        // A number can go to another program after the first one has ended.
        let old = before.iter().find(|q| q.pid == p.pid && q.name == p.name).map_or(p.cpu_ms, |q| q.cpu_ms);
        let cpu = p.cpu_ms.saturating_sub(old) as f32 * 100.0 / ms.max(1) as f32 / cores.max(1) as f32;
        Row {
            pid: p.pid,
            name: p.name().into(),
            cpu: cpu.min(100.0),
            memory: p.mem_kb * 1024,
            threads: p.threads,
            windows: p.windows,
            core: p.cpu,
            works: p.state < 2,
        }
    };
    now.iter().filter(|p| p.state != ZOMBIE).map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program(pid: u32, name: &str, cpu_ms: u64, state: u32) -> ProcInfo {
        let mut p = ProcInfo { pid, cpu_ms, state, mem_kb: 2, ..Default::default() };
        p.name[..name.len()].copy_from_slice(name.as_bytes());
        p
    }

    #[test]
    fn time_of_the_processor_is_shared_by_all_cores() {
        let before = [program(1, "init", 100, 2), program(2, "files", 0, 2), program(3, "old", 900, 2)];
        let now = [program(1, "init", 300, 0), program(2, "files", 9000, 2), program(3, "new", 950, 1), program(4, "gone", 5, 3)];
        let r = rows(&before, &now, 1000, 2);
        assert_eq!(r.iter().map(|r| r.cpu).collect::<Vec<_>>(), [10.0, 100.0, 0.0]);
        assert_eq!((r[0].memory, r[0].works, r[1].works), (2048, true, false));
    }

    #[test]
    fn a_core_that_did_nothing_is_not_busy() {
        let c = |busy_ms, idle_ms| CpuStat { busy_ms, idle_ms, ..Default::default() };
        assert_eq!([busy(&c(5, 5), &c(5, 5)), busy(&c(0, 0), &c(25, 75)), busy(&c(9, 9), &c(1, 1))], [0.0, 25.0, 0.0]);
    }

    #[test]
    fn a_history_keeps_its_length() {
        let mut h = vec![f32::NAN; HISTORY];
        assert_eq!(last(&h), 0.0);
        push(&mut h, 3.0);
        assert_eq!((h.len(), last(&h)), (HISTORY, 3.0));
    }
}
