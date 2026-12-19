//! What the right side of the top bar shows, gathered on a background thread
//! so that a slow disk or a hung audio daemon can never stall the window manager.

use std::ffi::CString;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::config;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub date: String,
    pub time: String,
    /// None on machines without a battery.
    pub battery: Option<Battery>,
    pub net: Net,
    /// (used, total) bytes.
    pub disk: Option<(u64, u64)>,
    /// (used, total) bytes.
    pub mem: Option<(u64, u64)>,
    /// Percent busy since the previous sample.
    pub cpu: Option<u8>,
    /// None when no supported mixer tool answers.
    pub volume: Option<Volume>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Battery {
    pub percent: u8,
    /// On external power.
    pub plugged: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Net {
    /// Connected over Wi-Fi, with signal quality 0..=1.
    Wifi(f32),
    Wired,
    #[default]
    Offline,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Volume {
    pub percent: u8,
    pub muted: bool,
}

/// `/proc` and `/sys` paths, optionally under `$VWM_SYSROOT` so the readers can
/// be pointed at a fake tree when testing.
#[cfg_attr(target_os = "freebsd", allow(dead_code))]
fn sys(path: &str) -> PathBuf {
    PathBuf::from(format!("{}{path}", std::env::var("VWM_SYSROOT").unwrap_or_default()))
}

#[cfg_attr(target_os = "freebsd", allow(dead_code))]
fn read(path: PathBuf) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

/// (used, total) bytes from /proc/meminfo. "Used" is what `free` calls used
/// plus buffers that cannot be reclaimed: total minus available.
#[cfg_attr(target_os = "freebsd", allow(dead_code))]
pub fn parse_meminfo(s: &str) -> Option<(u64, u64)> {
    let kb = |name: &str| -> Option<u64> {
        s.lines().find_map(|l| l.strip_prefix(name))?.split_whitespace().next()?.parse().ok()
    };
    let (total, available) = (kb("MemTotal:")?, kb("MemAvailable:")?);
    Some((total.saturating_sub(available) * 1024, total * 1024))
}

/// (busy, total) jiffies from the aggregate line of /proc/stat.
#[cfg_attr(target_os = "freebsd", allow(dead_code))]
pub fn parse_cpu(s: &str) -> Option<(u64, u64)> {
    let fields: Vec<u64> = s
        .lines()
        .next()?
        .strip_prefix("cpu ")?
        .split_whitespace()
        .take(8) // user nice system idle iowait irq softirq steal
        .filter_map(|v| v.parse().ok())
        .collect();
    if fields.len() < 4 {
        return None;
    }
    let idle = fields[3] + fields.get(4).copied().unwrap_or(0);
    let total: u64 = fields.iter().sum();
    Some((total - idle, total))
}

/// Signal quality 0..=1 of `iface` from /proc/net/wireless.
#[cfg_attr(target_os = "freebsd", allow(dead_code))]
pub fn parse_wireless(s: &str, iface: &str) -> Option<f32> {
    let line = s.lines().find_map(|l| l.trim_start().strip_prefix(iface)?.strip_prefix(':'))?;
    let mut fields = line.split_whitespace().skip(1).map(|f| f.trim_end_matches('.').parse::<f32>());
    let link = fields.next()?.ok()?;
    let level = fields.next()?.ok()?;
    Some(if level < 0.0 {
        // dBm: -50 or better is full strength, -100 is unusable.
        ((level + 100.0) / 50.0).clamp(0.0, 1.0)
    } else {
        (link / 70.0).clamp(0.0, 1.0)
    })
}

/// Volume from the output of `wpctl get-volume`, `pactl get-sink-volume` +
/// `get-sink-mute`, or `amixer get Master`.
pub fn parse_volume(out: &str) -> Option<Volume> {
    let muted = ["[MUTED]", "Mute: yes", "[off]", "vol.mute=on", "vol.mute=1"].iter().any(|m| out.contains(m));
    // FreeBSD mixer: "vol.volume=0.45:0.45", or the older "... set to 45:45".
    if let Some(rest) = out.split("vol.volume=").nth(1) {
        let v: f32 = rest.split(|c: char| c == ':' || c.is_whitespace()).next()?.parse().ok()?;
        return Some(Volume { percent: (v * 100.0).round().clamp(0.0, 255.0) as u8, muted });
    }
    if let Some(rest) = out.split("set to ").nth(1) {
        let digits: String = rest.trim_start().chars().take_while(char::is_ascii_digit).collect();
        return Some(Volume { percent: digits.parse::<u32>().ok()?.min(255) as u8, muted });
    }
    // wpctl: "Volume: 0.45 [MUTED]"
    let wpctl = out
        .trim()
        .strip_prefix("Volume:")
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|v| v.parse::<f32>().ok());
    if let Some(v) = wpctl {
        return Some(Volume { percent: (v * 100.0).round().clamp(0.0, 255.0) as u8, muted });
    }
    // pactl / amixer: the first "NN%".
    let end = out.find('%')?;
    let digits = out[..end].bytes().rev().take_while(u8::is_ascii_digit).count();
    let percent: u32 = out[end - digits..end].parse().ok()?;
    Some(Volume { percent: percent.min(255) as u8, muted })
}

/// "10.2 GB": a size written out, with its unit.
pub fn human(bytes: u64) -> String {
    let mut v = bytes as f64;
    for unit in ["B", "KB", "MB", "GB"] {
        if v < 1024.0 {
            return format!("{v:.1} {unit}");
        }
        v /= 1024.0;
    }
    format!("{v:.1} TB")
}

/// "3.1/16G": used/total in the unit that suits the total.
pub fn pair(used: u64, total: u64) -> String {
    const G: f64 = (1u64 << 30) as f64;
    let (div, unit) = match total as f64 {
        t if t >= 1024.0 * G => (1024.0 * G, 'T'),
        t if t >= G => (G, 'G'),
        _ => (G / 1024.0, 'M'),
    };
    let num = |bytes: u64| {
        let v = bytes as f64 / div;
        if v < 9.95 {
            format!("{v:.1}")
        } else {
            format!("{v:.0}")
        }
    };
    format!("{}/{}{unit}", num(used), num(total))
}

#[cfg(not(target_os = "freebsd"))]
fn mem() -> Option<(u64, u64)> {
    read(sys("/proc/meminfo")).and_then(|s| parse_meminfo(&s))
}

#[cfg(not(target_os = "freebsd"))]
fn cpu_sample() -> Option<(u64, u64)> {
    read(sys("/proc/stat")).and_then(|s| parse_cpu(&s))
}

/// FreeBSD keeps these figures in sysctl instead of /proc and /sys.
#[cfg(target_os = "freebsd")]
mod bsd {
    use std::ffi::CString;

    /// Read a fixed-size sysctl value. None if it is missing or of another size.
    pub fn sysctl<T: Copy>(name: &str) -> Option<T> {
        let name = CString::new(name).ok()?;
        let mut value = std::mem::MaybeUninit::<T>::zeroed();
        let mut len = std::mem::size_of::<T>();
        // SAFETY: `value` is a writable buffer of `len` bytes; the kernel writes at
        // most `len` bytes and reports how many. It is only read when filled entirely.
        unsafe {
            let rc = libc::sysctlbyname(name.as_ptr(), value.as_mut_ptr().cast(), &mut len, std::ptr::null(), 0);
            (rc == 0 && len == std::mem::size_of::<T>()).then(|| value.assume_init())
        }
    }
}

#[cfg(target_os = "freebsd")]
fn mem() -> Option<(u64, u64)> {
    let total = bsd::sysctl::<libc::c_ulong>("hw.physmem")? as u64;
    let page = bsd::sysctl::<libc::c_int>("hw.pagesize")? as u64;
    let pages = |name: &str| bsd::sysctl::<libc::c_uint>(name).unwrap_or(0) as u64;
    // Free, inactive and cached pages can all be handed out again.
    let available = (pages("vm.stats.vm.v_free_count")
        + pages("vm.stats.vm.v_inactive_count")
        + pages("vm.stats.vm.v_cache_count"))
        * page;
    Some((total.saturating_sub(available), total))
}

#[cfg(target_os = "freebsd")]
fn cpu_sample() -> Option<(u64, u64)> {
    // user, nice, system, interrupt, idle
    let t = bsd::sysctl::<[libc::c_long; 5]>("kern.cp_time")?;
    let total: u64 = t.iter().map(|v| *v as u64).sum();
    Some((total - t[4] as u64, total))
}

#[cfg(target_os = "freebsd")]
fn battery() -> Option<Battery> {
    let life = bsd::sysctl::<libc::c_int>("hw.acpi.battery.life")?;
    // -1 means there is no battery.
    (0..=100).contains(&life).then(|| Battery {
        percent: life as u8,
        plugged: bsd::sysctl::<libc::c_int>("hw.acpi.acline") == Some(1),
    })
}

/// From `ifconfig` output: the associated Wi-Fi interface, if any, and whether
/// a wired interface has a link.
#[cfg_attr(not(target_os = "freebsd"), allow(dead_code))]
pub fn parse_ifconfig(out: &str) -> (Option<String>, bool) {
    let (mut wifi, mut wired) = (None, false);
    let mut name = "";
    for line in out.lines() {
        if !line.starts_with(char::is_whitespace) {
            name = line.split(':').next().unwrap_or_default();
            continue;
        }
        match line.trim() {
            "status: associated" => wifi = Some(name.to_owned()),
            "status: active" if !name.starts_with("lo") && !name.starts_with("wlan") => wired = true,
            _ => {}
        }
    }
    (wifi, wired)
}

/// Signal quality 0..=1 from `ifconfig wlanN list sta`: the RSSI column is dB
/// above the noise floor, and 40 dB is as good as it gets.
#[cfg_attr(not(target_os = "freebsd"), allow(dead_code))]
pub fn parse_sta_rssi(out: &str) -> Option<f32> {
    let mut lines = out.lines();
    let column = lines.next()?.split_whitespace().position(|h| h == "RSSI")?;
    let rssi: f32 = lines.next()?.split_whitespace().nth(column)?.parse().ok()?;
    Some((rssi / 40.0).clamp(0.0, 1.0))
}

#[cfg(target_os = "freebsd")]
fn net() -> Net {
    let run = |args: &[&str]| {
        let out = Command::new("ifconfig").args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
        Some(String::from_utf8_lossy(&out.stdout).into_owned())
    };
    match run(&[]).map(|out| parse_ifconfig(&out)) {
        Some((Some(wlan), _)) => Net::Wifi(run(&[&wlan, "list", "sta"]).and_then(|o| parse_sta_rssi(&o)).unwrap_or(1.0)),
        Some((None, true)) => Net::Wired,
        _ => Net::Offline,
    }
}

#[cfg(not(target_os = "freebsd"))]
fn battery() -> Option<Battery> {
    let (mut weighted, mut weight, mut plugged) = (0.0f64, 0.0f64, false);
    for entry in std::fs::read_dir(sys("/sys/class/power_supply")).ok()?.flatten() {
        let dir = entry.path();
        let field = |name: &str| read(dir.join(name)).map(|s| s.trim().to_owned());
        if field("type").as_deref() != Some("Battery") {
            plugged |= field("online").as_deref() == Some("1");
            continue;
        }
        // Mice, keyboards and headsets report batteries too.
        if field("scope").as_deref() == Some("Device") {
            continue;
        }
        let Some(capacity) = field("capacity").and_then(|c| c.parse::<f64>().ok()) else { continue };
        // Weigh several batteries by their size when the kernel tells us.
        let size = field("energy_full")
            .or_else(|| field("charge_full"))
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|v| *v > 0.0)
            .unwrap_or(1.0);
        weighted += capacity * size;
        weight += size;
        plugged |= field("status").as_deref() == Some("Charging");
    }
    (weight > 0.0).then(|| Battery { percent: (weighted / weight).round().clamp(0.0, 100.0) as u8, plugged })
}

#[cfg(not(target_os = "freebsd"))]
fn net() -> Net {
    let Ok(entries) = std::fs::read_dir(sys("/sys/class/net")) else { return Net::Offline };
    let (mut wifi, mut wired) = (None, false);
    for entry in entries.flatten() {
        let dir = entry.path();
        if read(dir.join("operstate")).map(|s| s.trim() == "up") != Some(true) {
            continue;
        }
        if dir.join("wireless").exists() || dir.join("phy80211").exists() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let quality = read(sys("/proc/net/wireless")).and_then(|s| parse_wireless(&s, &name));
            // Kernels without wireless extensions cannot tell the strength: assume good.
            wifi = Some(quality.unwrap_or(1.0));
        } else if dir.join("device").exists() {
            // Real hardware only: bridges, tunnels and veth pairs have no device link.
            wired = true;
        }
    }
    match wifi {
        Some(q) => Net::Wifi(q),
        None if wired => Net::Wired,
        None => Net::Offline,
    }
}

fn disk(path: &str) -> Option<(u64, u64)> {
    let path = CString::new(path).ok()?;
    // SAFETY: `path` is a valid NUL-terminated string and `stat` is a properly
    // sized, writable statvfs that the call fills in before we read it.
    let stat = unsafe {
        let mut stat: libc::statvfs = std::mem::zeroed();
        if libc::statvfs(path.as_ptr(), &mut stat) != 0 {
            return None;
        }
        stat
    };
    let block = stat.f_frsize as u64;
    let total = stat.f_blocks as u64 * block;
    let free = stat.f_bfree as u64 * block;
    (total > 0).then(|| (total.saturating_sub(free), total))
}

/// Local time formatted with strftime(3).
pub fn strftime(format: &str, unix_secs: i64) -> String {
    let Ok(format) = CString::new(format) else { return String::new() };
    let mut buf = [0u8; 128];
    // SAFETY: `tm` is written by localtime_r before strftime reads it; strftime
    // writes at most `buf.len()` bytes into `buf` and returns how many.
    let len = unsafe {
        let t = unix_secs as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return String::new();
        }
        libc::strftime(buf.as_mut_ptr().cast(), buf.len(), format.as_ptr(), &tm)
    };
    String::from_utf8_lossy(&buf[..len]).into_owned()
}

const VOLUME_PROBES: [&str; 4] = [
    "wpctl get-volume @DEFAULT_AUDIO_SINK@",
    "pactl get-sink-volume @DEFAULT_SINK@ && pactl get-sink-mute @DEFAULT_SINK@",
    "amixer get Master",
    "mixer vol",
];

fn probe_volume(probe: &str) -> Option<Volume> {
    let out = Command::new("/bin/sh").args(["-c", probe]).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    out.status.success().then(|| parse_volume(&String::from_utf8_lossy(&out.stdout))).flatten()
}

/// Runs until `refresh` is dropped. Publishes a fresh `Status` into `shared`
/// about once a second and calls `wake` each time; a message on `refresh`
/// (sent after a volume key) brings the next update forward.
pub fn run(shared: Arc<Mutex<Status>>, refresh: Receiver<()>, wake: impl Fn()) {
    let mut status = Status::default();
    let mut cpu_last: Option<(Instant, (u64, u64))> = None;
    // Index into VOLUME_PROBES of the tool that works, and when to look again if none does.
    let mut mixer: Option<usize> = None;
    let mut mixer_retry = 0u64;
    let mut volume_now = true;
    let mut tick = 0u64;

    loop {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        status.time = strftime(config::CLOCK_FORMAT, now);
        status.date = strftime(config::DATE_FORMAT, now);
        status.mem = mem();

        // Sample CPU over at least most of a second, or the figure is noise.
        if cpu_last.map_or(true, |(at, _)| at.elapsed() >= Duration::from_millis(900)) {
            if let Some(sample) = cpu_sample() {
                if let Some((_, prev)) = cpu_last {
                    let total = sample.1.saturating_sub(prev.1);
                    if total > 0 {
                        status.cpu = Some((sample.0.saturating_sub(prev.0) * 100 / total).min(100) as u8);
                    }
                }
                cpu_last = Some((Instant::now(), sample));
            }
        }
        if tick % 5 == 0 {
            status.battery = battery();
            status.net = net();
        }
        if tick % 30 == 0 {
            status.disk = disk(config::DISK_PATH);
        }
        if volume_now || tick % 5 == 0 {
            volume_now = false;
            status.volume = match mixer {
                Some(i) => probe_volume(VOLUME_PROBES[i]),
                None if tick >= mixer_retry => {
                    mixer = VOLUME_PROBES.iter().position(|p| probe_volume(p).is_some());
                    mixer_retry = tick + 60;
                    mixer.and_then(|i| probe_volume(VOLUME_PROBES[i]))
                }
                None => None,
            };
            if status.volume.is_none() {
                mixer = None;
            }
        }

        *shared.lock().unwrap_or_else(|e| e.into_inner()) = status.clone();
        wake();

        match refresh.recv_timeout(Duration::from_secs(1)) {
            Ok(()) => {
                // Give the volume command that was just spawned time to finish.
                std::thread::sleep(Duration::from_millis(150));
                while refresh.try_recv().is_ok() {}
                volume_now = true;
            }
            Err(RecvTimeoutError::Timeout) => tick += 1,
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meminfo() {
        let s = "MemTotal:       16260108 kB\nMemFree:         1500000 kB\nMemAvailable:   12960108 kB\n";
        assert_eq!(parse_meminfo(s), Some((3_300_000 * 1024, 16_260_108 * 1024)));
        assert_eq!(parse_meminfo("MemTotal: 5 kB\n"), None);
    }

    #[test]
    fn cpu() {
        let a = parse_cpu("cpu  100 0 100 700 100 0 0 0 0 0\ncpu0 1 2 3 4\n").unwrap();
        assert_eq!(a, (200, 1000));
        let b = parse_cpu("cpu  150 0 150 750 150 0 0 0 0 0\n").unwrap();
        assert_eq!((b.0 - a.0) * 100 / (b.1 - a.1), 50);
        assert_eq!(parse_cpu("intr 1 2 3"), None);
    }

    #[test]
    fn wireless() {
        let s = "Inter-| sta-|   Quality        |   Discarded packets\n \
                 face | tus | link level noise |  nwid  crypt   frag\n\
                 wlp3s0: 0000   54.  -56.  -256        0      0      0\n";
        assert!((parse_wireless(s, "wlp3s0").unwrap() - 0.88).abs() < 0.001);
        assert_eq!(parse_wireless(s, "wlan0"), None);
        // Drivers that report no dBm level: fall back to link quality out of 70.
        assert_eq!(parse_wireless("wlan0: 0000 35 0 0\n", "wlan0"), Some(0.5));
    }

    #[test]
    fn volume() {
        assert_eq!(parse_volume("Volume: 0.45\n"), Some(Volume { percent: 45, muted: false }));
        assert_eq!(parse_volume("Volume: 1.20 [MUTED]\n"), Some(Volume { percent: 120, muted: true }));
        let pactl = "Volume: front-left: 29491 /  45% / -20.81 dB,   front-right: 29491 /  45%\nMute: yes\n";
        assert_eq!(parse_volume(pactl), Some(Volume { percent: 45, muted: true }));
        let amixer = "Simple mixer control 'Master',0\n  Mono: Playback 64 [73%] [-23.00dB] [on]\n";
        assert_eq!(parse_volume(amixer), Some(Volume { percent: 73, muted: false }));
        assert_eq!(parse_volume("  Mono: Playback 0 [0%] [off]\n"), Some(Volume { percent: 0, muted: true }));
        assert_eq!(parse_volume("nothing here"), None);
        assert_eq!(parse_volume("%"), None);
    }

    #[test]
    fn pairs() {
        const G: u64 = 1 << 30;
        assert_eq!(pair(G * 31 / 10, G * 155 / 10), "3.1/16G");
        assert_eq!(pair(120 * G, 512 * G), "120/512G");
        assert_eq!(pair(1229 * G, 2048 * G), "1.2/2.0T");
        assert_eq!(pair(300 << 20, 900 << 20), "300/900M");
    }

    #[test]
    fn local_time_formats() {
        // Whatever the zone, 2001-09-09T01:46:40Z is in September 2001.
        assert_eq!(strftime("%Y-%m", 1_000_000_000), "2001-09");
        assert_eq!(strftime("", 0), "");
    }

    #[test]
    fn disk_of_root() {
        let (used, total) = disk("/").expect("statvfs on / works");
        assert!(used <= total && total > 0);
        assert_eq!(disk("/definitely/not/here"), None);
    }
}
