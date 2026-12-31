//! What this computer is doing: the ports programs have open, and what's being used.

#[cfg(not(windows))]
use std::collections::HashMap;
use std::process::{Command, Stdio};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rune::Waker;
use sysinfo::{Disks, Gpus, Networks, System};

/// A port a program is waiting on.
#[derive(Clone, Debug, PartialEq)]
pub struct Port {
    pub tcp: bool,
    pub port: u16,
    pub pid: u32,
    pub name: String,
    /// What it was started as, where that can be read.
    pub command: String,
    pub user: String,
    /// It runs as this user, so it can be ended from here.
    pub ours: bool,
    /// Something besides this computer can reach it.
    pub open: bool,
}

impl Port {
    pub fn is(&self, other: &Port) -> bool {
        (self.tcp, self.port, self.pid) == (other.tcp, other.port, other.pid)
    }
    pub fn matches(&self, query: &str) -> bool {
        let q = query.trim().trim_start_matches(':').to_lowercase();
        self.port.to_string().starts_with(&q) || self.pid.to_string() == q || self.name.to_lowercase().contains(&q) || self.command.to_lowercase().contains(&q)
    }
}

fn run(exe: &str, args: &[&str]) -> Result<String, String> {
    let mut c = Command::new(exe);
    c.args(args).stdin(Stdio::null()).stderr(Stdio::null()).env("LC_ALL", "C");
    // Without this, a console window flashes up.
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000);
    let out = c.output().map_err(|e| format!("Couldn't run {exe}: {e}"))?;
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// One found: whether it's TCP, the address, the port, the process, and its name if given.
type Entry = (bool, String, u16, u32, String);

fn address(s: &str, between: char) -> Option<(String, u16)> {
    let (host, port) = s.rsplit_once(between)?;
    Some((host.trim_matches(['[', ']']).to_owned(), port.parse().ok()?))
}

/// What `lsof -F` tells: a line for each fact, its first letter saying which, under each process.
///
/// Not `netstat`, though that knows other users' ports too: macOS 27 gives it nothing when an app
/// that isn't signed by a known developer runs it.
#[cfg_attr(windows, allow(dead_code))]
fn lsof_entries(told: &str) -> Vec<Entry> {
    let (mut pid, mut name, mut tcp) = (0, "", true);
    let mut out = Vec::new();
    for l in told.lines() {
        let Some((what, v)) = l.split_at_checked(1) else { continue };
        match what {
            "p" => pid = v.parse().unwrap_or(0),
            "c" => name = v,
            "P" => tcp = v == "TCP",
            // One with a far end is a connection, not a port being waited on.
            "n" if !v.contains("->") => {
                if let Some((host, port)) = address(v, ':') {
                    out.push((tcp, host, port, pid, name.to_owned()));
                }
            }
            _ => {}
        }
    }
    out
}

/// A line of `netstat -ano` on Windows. States are in the system's language, so go by the far end.
#[cfg_attr(not(windows), allow(dead_code))]
fn windows_entry(line: &str) -> Option<Entry> {
    let w: Vec<&str> = line.split_whitespace().collect();
    let tcp = *w.first()? == "TCP";
    if !(tcp && w.len() == 5 && w[2].ends_with(":0") || w[0] == "UDP" && w.len() == 4) {
        return None;
    }
    let (host, port) = address(w[1], ':')?;
    Some((tcp, host, port, w.last()?.parse().ok()?, String::new()))
}

fn is_loopback(host: &str) -> bool {
    host.starts_with("127.") || host.starts_with("::1") || host.starts_with("fe80::1%lo")
}

/// A program listens on a port once for each address and for IPv4 and 6. That's one port to people.
fn merge(entries: impl Iterator<Item = Entry>) -> Vec<Port> {
    let mut out: Vec<Port> = Vec::new();
    // Port 0 isn't one yet, and nothing can be done with the system's own idle process.
    for (tcp, host, port, pid, name) in entries.filter(|e| e.2 != 0 && e.3 != 0) {
        let open = !is_loopback(&host);
        match out.iter_mut().find(|p| (p.tcp, p.port, p.pid) == (tcp, port, pid)) {
            Some(p) => p.open |= open,
            None => out.push(Port { tcp, port, pid, name, command: String::new(), user: String::new(), ours: false, open }),
        }
    }
    out.sort_by_key(|p| (!p.tcp, p.port, p.pid));
    out
}

#[cfg(not(windows))]
fn base(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// The ports programs are waiting on: TCP, then UDP. On a Mac, only this user's programs.
#[cfg(not(windows))]
pub fn ports() -> Result<Vec<Port>, String> {
    let told = run("/usr/sbin/lsof", &["+c", "0", "-nP", "-iTCP", "-sTCP:LISTEN", "-iUDP", "-FpcPn"])?;
    let mut out = merge(lsof_entries(&told).into_iter());
    if out.is_empty() {
        return Ok(out);
    }
    let mut pids: Vec<String> = out.iter().map(|p| p.pid.to_string()).collect();
    pids.sort();
    pids.dedup();
    let me = unsafe { libc::geteuid() };
    let told = run("/bin/ps", &["-ww", "-o", "pid=,uid=,user=,command=", "-p", &pids.join(",")])?;
    let mut about = HashMap::new();
    for l in told.lines() {
        let mut rest = l;
        let mut word = || {
            let (w, after) = rest.trim_start().split_once(' ')?;
            rest = after;
            Some(w)
        };
        if let (Some(pid), Some(uid), Some(user)) = (word(), word(), word()) {
            about.insert(pid.parse().unwrap_or(0), (uid.parse() == Ok(me) || me == 0, user, rest.trim()));
        }
    }
    for p in &mut out {
        // Long names can come cut short.
        let path = crate::session::program(p.pid as i32);
        if !path.is_empty() && base(&path).starts_with(&p.name) {
            p.name = base(&path).to_owned();
        }
        if let Some((ours, user, command)) = about.get(&p.pid) {
            (p.ours, p.user, p.command) = (*ours, (*user).to_owned(), (*command).to_owned());
        }
        if p.name.is_empty() {
            p.name = format!("Process {}", p.pid);
        }
    }
    Ok(out)
}

#[cfg(windows)]
pub fn ports() -> Result<Vec<Port>, String> {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, UpdateKind};
    let mut out = merge(run("netstat.exe", &["-ano"])?.lines().filter_map(windows_entry));
    let pids: Vec<Pid> = out.iter().map(|p| Pid::from_u32(p.pid)).collect();
    let mut sys = System::new().map_err(|e| format!("Couldn't read the processes: {e:?}"))?;
    sys.refresh_processes_specifics(ProcessesToUpdate::Some(&pids), true, ProcessRefreshKind::nothing().with_cmd(UpdateKind::Always));
    for p in &mut out {
        // Whether it may be ended is only known by trying.
        p.ours = p.pid != 4;
        p.name = format!("Process {}", p.pid);
        if let Some(x) = sys.process(Pid::from_u32(p.pid)) {
            p.name = x.name().to_string_lossy().trim_end_matches(".exe").to_owned();
            p.command = x.cmd().iter().map(|a| a.to_string_lossy()).collect::<Vec<_>>().join(" ");
        }
    }
    Ok(out)
}

/// Ends the program on a port. Unless forced, it's asked to, and may take a moment or refuse.
pub fn end(port: &Port, force: bool) -> Result<(), String> {
    // The list is a moment old, and a number that's been let go can belong to another program.
    if !ports()?.iter().any(|p| p.is(port) && p.name == port.name) {
        return Ok(());
    }
    #[cfg(not(windows))]
    {
        let sent = unsafe { libc::kill(port.pid as i32, if force { libc::SIGKILL } else { libc::SIGTERM }) };
        let e = std::io::Error::last_os_error();
        if sent != 0 && e.raw_os_error() != Some(libc::ESRCH) {
            return Err(format!("{} couldn't be ended: {e}", port.name));
        }
        Ok(())
    }
    // Windows has no way to ask a program with no window.
    #[cfg(windows)]
    {
        let _ = force;
        run("taskkill.exe", &["/F", "/PID", &port.pid.to_string()])?;
        std::thread::sleep(Duration::from_millis(100));
        if ports()?.iter().any(|p| p.is(port)) {
            return Err(format!("{} couldn't be ended. It may belong to Windows or to another user.", port.name));
        }
        Ok(())
    }
}

// ── What's being used ───────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq)]
pub struct Process {
    pub pid: u32,
    pub name: String,
    /// Percent of the whole computer, so they add up to what the CPU shows.
    pub cpu: f32,
    pub memory: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Disk {
    pub name: String,
    pub used: u64,
    pub total: u64,
}

/// What was in use over about the second before. Percents are 0 to 100, rates bytes a second.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Usage {
    pub cpu: f32,
    pub cores: Vec<f32>,
    pub gpu: Option<f32>,
    pub memory: u64,
    pub memory_total: u64,
    pub swap: u64,
    pub swap_total: u64,
    pub down: f64,
    pub up: f64,
    pub read: f64,
    pub written: f64,
    pub disks: Vec<Disk>,
    pub processes: Vec<Process>,
}

/// Keeps the counters that rates are worked out from.
struct Meter {
    sys: System,
    gpus: Option<Gpus>,
    networks: Networks,
    disks: Disks,
    at: Instant,
    /// Seconds of CPU each process had used.
    #[cfg(not(windows))]
    spent: HashMap<u32, f64>,
}

impl Meter {
    fn new() -> Result<Meter, String> {
        let no = |e| format!("Couldn't read what's in use: {e:?}");
        let mut m = Meter {
            sys: System::new().map_err(no)?,
            gpus: Gpus::new_with_refreshed_list().ok(),
            networks: Networks::new_with_refreshed_list().map_err(no)?,
            disks: Disks::new_with_refreshed_list().map_err(no)?,
            at: Instant::now(),
            #[cfg(not(windows))]
            spent: HashMap::new(),
        };
        m.sys.refresh_cpu_usage();
        m.processes(1.0);
        Ok(m)
    }

    fn read(&mut self) -> Usage {
        let secs = self.at.elapsed().as_secs_f64().max(0.001);
        self.at = Instant::now();
        self.sys.refresh_cpu_usage();
        self.sys.refresh_memory();
        self.networks.refresh(true);
        self.disks.refresh(true);
        if let Some(g) = &mut self.gpus {
            g.refresh(true);
        }
        // Loopback isn't the network, and a VPN's traffic passes through a real interface too.
        let real = |name: &str| if cfg!(target_os = "macos") { name.starts_with("en") } else { !name.to_lowercase().contains("loopback") };
        let (down, up) = self.networks.iter().filter(|(n, _)| real(&n.to_string_lossy())).fold((0, 0), |a, (_, d)| (a.0 + d.received(), a.1 + d.transmitted()));
        let (mut disks, mut read, mut written) = (Vec::new(), 0, 0);
        for d in self.disks.iter().filter(|d| d.total_space() > 0) {
            // A Mac's volumes share one space, and each reports the traffic of the whole disk.
            if !cfg!(target_os = "macos") || disks.iter().all(|x: &Disk| x.total != d.total_space()) {
                read += d.usage().read_bytes;
                written += d.usage().written_bytes;
            }
            let name = d.name().to_string_lossy();
            let name = if name.is_empty() { d.mount_point().to_string_lossy() } else { name }.into_owned();
            let new = Disk { name, used: d.total_space().saturating_sub(d.available_space()), total: d.total_space() };
            // The system and what's yours are two volumes by one name.
            if disks.iter().all(|x| (&x.name, x.total) != (&new.name, new.total)) {
                disks.push(new);
            }
        }
        Usage {
            cpu: self.sys.global_cpu_usage().clamp(0.0, 100.0),
            cores: self.sys.cpus().iter().map(|c| c.usage().clamp(0.0, 100.0)).collect(),
            gpu: self.gpus.as_ref().and_then(|g| g.iter().filter_map(|g| g.usage()).reduce(f32::max)).map(|p| p.clamp(0.0, 100.0)),
            memory: self.sys.used_memory(),
            memory_total: self.sys.total_memory(),
            swap: self.sys.used_swap(),
            swap_total: self.sys.total_swap(),
            down: down as f64 / secs,
            up: up as f64 / secs,
            read: read as f64 / secs,
            written: written as f64 / secs,
            disks,
            processes: self.processes(secs),
        }
    }

    /// From `ps`, which can see other users' processes: the window server is often the busiest.
    #[cfg(not(windows))]
    fn processes(&mut self, secs: f64) -> Vec<Process> {
        let told = run("/bin/ps", &["-axo", "pid=,rss=,time=,comm="]).unwrap_or_default();
        let whole = secs * self.sys.cpus().len().max(1) as f64;
        let mut spent = HashMap::new();
        let mut out = Vec::new();
        for (pid, kb, time, path) in told.lines().filter_map(ps_line) {
            // One that wasn't there before did all its work since.
            let since = time - self.spent.get(&pid).copied().unwrap_or(0.0);
            spent.insert(pid, time);
            out.push(Process { pid, name: base(path).to_owned(), cpu: (since / whole * 100.0).clamp(0.0, 100.0) as f32, memory: kb * 1024 });
        }
        self.spent = spent;
        out
    }

    #[cfg(windows)]
    fn processes(&mut self, _: f64) -> Vec<Process> {
        use sysinfo::{ProcessRefreshKind, ProcessesToUpdate};
        self.sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing().with_cpu().with_memory());
        let cores = self.sys.cpus().len().max(1) as f32;
        // Process 0 is the time nothing was running.
        let real = self.sys.processes().values().filter(|p| p.pid().as_u32() != 0);
        real.map(|p| Process { pid: p.pid().as_u32(), name: p.name().to_string_lossy().trim_end_matches(".exe").to_owned(), cpu: (p.cpu_usage() / cores).clamp(0.0, 100.0), memory: p.memory() }).collect()
    }
}

/// `pid rss m:ss.cc path`, the path perhaps with spaces.
#[cfg_attr(windows, allow(dead_code))]
fn ps_line(line: &str) -> Option<(u32, u64, f64, &str)> {
    let (pid, rest) = line.trim_start().split_once(' ')?;
    let (kb, rest) = rest.trim_start().split_once(' ')?;
    let (time, path) = rest.trim_start().split_once(' ')?;
    // Hours and days, where there are any, come before.
    let (days, time) = time.split_once('-').map_or((0.0, time), |(d, t)| (d.parse().unwrap_or(0.0), t));
    let secs = time.split(':').try_fold(0.0, |a, n| n.parse::<f64>().ok().map(|n| a * 60.0 + n))?;
    Some((pid.parse().ok()?, kb.parse().ok()?, days * 86400.0 + secs, path.trim()))
}

// ── Watching ────────────────────────────────────────────────────────────────────────────────

pub enum Sample {
    Ports(Result<Vec<Port>, String>),
    Usage(Result<Box<Usage>, String>),
}

/// Reads again and again on its own thread, until dropped.
pub struct Watch {
    latest: Arc<Mutex<Option<Sample>>>,
    /// The thread ends when this goes.
    _stop: Sender<()>,
}

const EVERY: Duration = Duration::from_secs(1);

impl Watch {
    /// `ready` runs on the thread, and gives what does the reading.
    fn start<R: FnMut() -> Sample>(wake: Waker, ready: impl FnOnce() -> R + Send + 'static) -> Watch {
        let latest = Arc::new(Mutex::new(None));
        let (stop, stopped) = channel::<()>();
        let slot = latest.clone();
        std::thread::spawn(move || {
            let mut read = ready();
            let mut wait = Duration::ZERO;
            while stopped.recv_timeout(wait) == Err(RecvTimeoutError::Timeout) {
                wait = EVERY;
                // Not taken yet: the window is closed or busy, so there's no use in another.
                if slot.lock().is_ok_and(|s| s.is_none()) {
                    let new = read();
                    if let Ok(mut s) = slot.lock() {
                        *s = Some(new);
                    }
                    wake();
                }
            }
        });
        Watch { latest, _stop: stop }
    }

    pub fn ports(wake: Waker) -> Watch {
        Watch::start(wake, || || Sample::Ports(ports()))
    }

    pub fn usage(wake: Waker) -> Watch {
        Watch::start(wake, || {
            let mut meter = Meter::new();
            // How busy it is takes two readings.
            std::thread::sleep(Duration::from_millis(300));
            move || Sample::Usage(meter.as_mut().map(|m| Box::new(m.read())).map_err(|e| e.clone()))
        })
    }

    pub fn take(&self) -> Option<Sample> {
        self.latest.lock().ok()?.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_lsof() {
        let told = "p1449\ncAirPlay Receiver\nf6\nPTCP\nn*:7000\nf7\nPTCP\nn[::1]:7000\np1393\ncGoogle Chrome Helper\nf20\nPUDP\nn*:5353\nf21\nPUDP\nn192.168.1.6:50735->142.250.146.94:443\nf22\nPUDP\nn*:*\n";
        let (air, chrome) = ("AirPlay Receiver".to_owned(), "Google Chrome Helper".to_owned());
        assert_eq!(lsof_entries(told), [(true, "*".into(), 7000, 1449, air.clone()), (true, "::1".into(), 7000, 1449, air), (false, "*".into(), 5353, 1393, chrome)]);
    }

    #[test]
    fn reads_netstat_on_windows() {
        assert_eq!(windows_entry("  TCP    0.0.0.0:135            0.0.0.0:0              ABHÖREN         1234"), Some((true, "0.0.0.0".into(), 135, 1234, String::new())));
        assert_eq!(windows_entry("  TCP    [::1]:5432             [::]:0                 LISTENING       77"), Some((true, "::1".into(), 5432, 77, String::new())));
        assert_eq!(windows_entry("  UDP    0.0.0.0:500            *:*                                    900"), Some((false, "0.0.0.0".into(), 500, 900, String::new())));
        assert_eq!(windows_entry("  TCP    10.0.0.2:50000         10.0.0.9:443           ESTABLISHED     77"), None);
    }

    #[test]
    fn a_port_on_many_addresses_is_one() {
        let e = |host: &str, port| (true, host.to_owned(), port, 7, "x".to_owned());
        let got = merge([e("127.0.0.1", 80), e("*", 80), e("::1", 22), e("127.0.0.1", 22)].into_iter());
        assert_eq!(got.iter().map(|p| (p.port, p.open)).collect::<Vec<_>>(), [(22, false), (80, true)]);
    }

    #[test]
    fn lists_a_port_opened_here() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let all = ports().unwrap();
        let p = all.iter().find(|p| p.port == port).unwrap_or_else(|| panic!("no {port} in {all:?}"));
        assert_eq!((p.pid, p.tcp, p.open, p.ours), (std::process::id(), true, false, true));
        assert!(p.name.starts_with("sheldock"), "{}", p.name);
    }

    #[test]
    fn reads_ps() {
        assert_eq!(ps_line("  582  4624   1:52.60 /a b/F S"), Some((582, 4624, 112.6, "/a b/F S")));
        assert_eq!(ps_line("1 2 1-02:00:01 x").map(|p| p.2), Some(93601.0));
    }

    #[test]
    fn what_is_in_use_makes_sense() {
        let mut m = Meter::new().unwrap();
        std::thread::sleep(Duration::from_millis(400));
        let u = m.read();
        assert!(!u.cores.is_empty() && (0.0..=100.0).contains(&u.cpu));
        assert!(u.memory > 0 && u.memory <= u.memory_total, "{} of {}", u.memory, u.memory_total);
        assert!(u.disks.iter().all(|d| d.used <= d.total));
        assert!(u.disks.iter().enumerate().all(|(i, d)| u.disks[..i].iter().all(|x| (&x.name, x.total) != (&d.name, d.total))), "{:?}", u.disks);
        let me = u.processes.iter().find(|p| p.pid == std::process::id()).expect("this one is running");
        assert!(me.memory > 0);
    }
}
