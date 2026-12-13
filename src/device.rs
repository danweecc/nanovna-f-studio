use anyhow::{Context, Result, bail, ensure};
use num_complex::Complex64 as C;
use std::{
    io::{Read, Write},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug)]
pub struct Point {
    pub hz: u32,
    pub s11: C,
    pub s21: C,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    pub start: u32,
    pub stop: u32,
    pub count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub min: u32,
    pub max: u32,
}
impl Limits {
    pub const LEGACY: Self = Self {
        min: 50_000,
        max: 1_000_000_000,
    };
    pub fn query(c: &mut dyn Console) -> Option<Self> {
        let reply = c.command("hostscan limits").ok()?;
        let mut words = reply.split_ascii_whitespace();
        if words.next() != Some("limits") || words.next() != Some("1") {
            return None;
        }
        let min = words.next()?.parse::<u32>().ok()?;
        let max = words.next()?.parse::<u32>().ok()?;
        (words.next().is_none() && min > 0 && min < max).then_some(Self { min, max })
    }
    pub fn contains(self, hz: u32) -> bool {
        (self.min..=self.max).contains(&hz)
    }
    pub fn mhz(self) -> std::ops::RangeInclusive<f64> {
        self.min as f64 / 1e6..=self.max as f64 / 1e6
    }
}
impl std::fmt::Display for Limits {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}\u{2013}{} MHz", self.mhz().start(), self.mhz().end())
    }
}

impl Grid {
    pub fn validate(self) -> Result<Self> {
        ensure!(
            self.start > 0 && self.start < self.stop,
            "Choose a positive increasing frequency range"
        );
        ensure!(
            (2..=(self.stop - self.start) as usize + 1).contains(&self.count),
            "Choose at least two points, spaced at least 1 Hz apart"
        );
        Ok(self)
    }
    pub fn hz(self, i: usize) -> u32 {
        self.start + ((self.stop - self.start) as u64 * i as u64 / (self.count - 1) as u64) as u32
    }
    // Each instrument segment generates its own integer-Hz grid. Shorten it
    // until every frequency exactly matches the corresponding host index.
    fn chunk(self, next: usize, limit: usize) -> (usize, Grid) {
        let first = next.min(self.count - 2);
        for count in (2..=limit.min(self.count - first)).rev() {
            let segment = Grid {
                start: self.hz(first),
                stop: self.hz(first + count - 1),
                count,
            };
            if (1..count - 1).all(|i| segment.hz(i) == self.hz(first + i)) {
                return (first, segment);
            }
        }
        unreachable!()
    }
}

pub trait Console {
    fn command(&mut self, command: &str) -> Result<String>;
}
pub(crate) fn fnv1a(data: &[u8]) -> u32 {
    data.iter().fold(2166136261u32, |h, b| {
        (h ^ u32::from(*b)).wrapping_mul(16777619)
    })
}

// Other instrument operations can claim the port between panel refreshes.
static PANEL_PORT: std::sync::Mutex<Option<(String, Usb, Instant)>> = std::sync::Mutex::new(None);
pub struct Usb(Box<dyn serialport::SerialPort>, Duration);
impl Usb {
    pub fn capture(&mut self) -> Result<image::RgbImage> {
        match self.capture_codecs()? {
            crate::screen_tiles::Codecs::Tiles => {
                Ok(self.tile_capture(Default::default())?.0.image)
            }
            crate::screen_tiles::Codecs::LegacyFrame(image) => Ok(image),
            crate::screen_tiles::Codecs::Legacy => {
                self.lcd_request("capture", |r| crate::screenshot::read_frame(r))
            }
        }
    }
    pub fn capture_codecs(&mut self) -> Result<crate::screen_tiles::Codecs> {
        self.lcd_request("capture codecs", crate::screen_tiles::codecs)
    }
    pub fn tile_capture(
        &mut self,
        base: crate::screen_tiles::Tiles,
    ) -> Result<(crate::screen_tiles::Tiles, bool)> {
        self.lcd_request(&format!("capture tiles {}", base.seq), |r| base.read(r))
    }
    pub fn panel_capture(&mut self) -> Result<image::RgbImage> {
        self.lcd_request("capture frame", |r| crate::screenshot::read_frame(r))
    }
    fn lcd_request<T>(
        &mut self,
        command: &str,
        decode: impl FnOnce(&mut dyn Read) -> Result<T>,
    ) -> Result<T> {
        // A frame is binary and much larger than the text console response limit.
        struct Stream<'a>(&'a mut dyn serialport::SerialPort, Instant);
        impl Read for Stream<'_> {
            fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
                if out.is_empty() {
                    return Ok(0);
                }
                while Instant::now() < self.1 {
                    let n = (self.0.bytes_to_read()? as usize).clamp(1, out.len());
                    match self.0.read(&mut out[..n]) {
                        Ok(0) => continue,
                        Err(e) if e.kind() == std::io::ErrorKind::TimedOut => continue,
                        result => return result,
                    }
                }
                Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "USB screen capture timed out",
                ))
            }
        }
        self.0.write_all(format!("{command}\r").as_bytes())?;
        decode(&mut Stream(&mut *self.0, Instant::now() + self.1))
    }

    pub fn probe(port: &str) -> Result<Self> {
        let mut usb = Self::open(port)?;
        usb.1 = Duration::from_secs(2);
        Ok(usb)
    }
    pub fn park_panel(self, port: String) {
        *PANEL_PORT.lock().unwrap() = Some((port, self, Instant::now()));
    }
    pub fn expire_panel(port: &str, disconnected: bool) {
        PANEL_PORT.lock().unwrap().take_if(|(name, _, since)| {
            disconnected || name != port || since.elapsed() >= Duration::from_secs(5)
        });
    }
    pub fn resume_panel(port: &str) -> Option<Self> {
        let (name, usb, since) = PANEL_PORT.lock().unwrap().take()?;
        (name == port && since.elapsed() < Duration::from_secs(5)).then_some(usb)
    }
    pub fn open(port: &str) -> Result<Self> {
        PANEL_PORT.lock().unwrap().take();
        let mut device = serialport::new(port, 115200)
            .timeout(Duration::from_millis(250))
            .open()
            .context("Opening serial port")?;
        device.write_data_terminal_ready(true)?;
        std::thread::sleep(Duration::from_millis(300));
        device.clear(serialport::ClearBuffer::Input)?;
        Ok(Self(device, Duration::from_secs(30)))
    }
}
impl Console for Usb {
    fn command(&mut self, command: &str) -> Result<String> {
        self.0.write_all(format!("{command}\r").as_bytes())?;
        let deadline = Instant::now() + self.1;
        // fs get hex-encodes the file, with CRLF after each block of 48 bytes.
        let limit = if command.starts_with("fs get ") {
            4 * 1024 * 1024
        } else {
            64 * 1024
        };
        let mut bytes = Vec::new();
        let mut buf = [0; 512];
        while Instant::now() < deadline {
            // On Windows, a short reply can otherwise wait for the full read timeout.
            let available = (self.0.bytes_to_read()? as usize).clamp(1, buf.len());
            let previous = bytes.len();
            match self.0.read(&mut buf[..available]) {
                Ok(n) => bytes.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::TimedOut => continue,
                Err(e) => return Err(e.into()),
            }
            ensure!(bytes.len() < limit, "Oversized device reply");
            if let Some(end) = bytes[previous.saturating_sub(2)..]
                .windows(3)
                .position(|s| s == b"ch>")
                .map(|i| i + previous.saturating_sub(2))
            {
                let reply = std::str::from_utf8(&bytes[..end])?;
                return Ok(reply
                    .lines()
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && *s != command)
                    .collect::<Vec<_>>()
                    .join("\n"));
            }
        }
        bail!("Timed out waiting for the device after {command}")
    }
}

fn decode(reply: &str, g: Grid, exact: bool, reflection: bool) -> Result<Vec<Point>> {
    let mut lines = reply.lines();
    if !exact {
        let header = lines.next().unwrap_or_default();
        ensure!(
            header.split_whitespace().next() == Some(format!("points={}", g.count).as_str()),
            "Acquisition failed: {header}"
        );
    }
    let mut rows = Vec::with_capacity(g.count);
    for (i, line) in lines.enumerate() {
        ensure!(i < g.count, "Extra measurement row");
        rows.push(decode_channels(line, g.hz(i), exact, reflection)?);
    }
    ensure!(rows.len() == g.count, "Incomplete sweep");
    Ok(rows)
}

fn decode_point(line: &str, expected: u32, exact: bool) -> Result<Point> {
    decode_channels(line, expected, exact, false)
}

fn decode_channels(line: &str, expected: u32, exact: bool, reflection: bool) -> Result<Point> {
    let mut fields = line.split_whitespace();
    let hz = fields.next().context("Missing frequency")?.parse::<u32>()?;
    ensure!(hz == expected, "Expected {expected} Hz, received {hz} Hz");
    let mut value = || -> Result<f64> {
        let s = fields.next().context("Missing complex component")?;
        if exact {
            ensure!(s.len() == 8, "Invalid float word");
            Ok(f32::from_bits(u32::from_str_radix(s, 16)?) as f64)
        } else {
            Ok(s.parse()?)
        }
    };
    let s11 = C::new(value()?, value()?);
    let s21 = if reflection {
        C::new(f64::NAN, f64::NAN)
    } else {
        C::new(value()?, value()?)
    };
    ensure!(
        fields.next().is_none(),
        "Extra data after measurement at {hz} Hz"
    );
    Ok(Point { hz, s11, s21 })
}

#[derive(Clone, Copy, PartialEq)]
pub enum Link {
    PointReadS11,
    PointRead,
    Exact,
    Decimal,
    PausableDecimal,
}
impl Link {
    // Some point-read firmware also advertises the original 64-point protocol.
    // Use it for antenna sweeps until S11-only batches become available.
    pub fn for_sweep(self, c: &mut impl Console, reflection: bool) -> Result<Self> {
        if reflection
            && self == Self::PointRead
            && c.command("help")?.lines().any(|line| {
                line.split_once(':').is_some_and(|(name, usage)| {
                    name.trim() == "hostscan" && usage.contains("start stop count")
                })
            })
        {
            return Ok(Self::Exact);
        }
        Ok(self)
    }
    pub fn point_reads(self) -> bool {
        matches!(self, Self::PointRead | Self::PointReadS11)
    }
    pub fn supports_reflection(self) -> bool {
        self.is_decimal() || self == Self::PointReadS11
    }
    pub fn is_decimal(self) -> bool {
        matches!(self, Self::Decimal | Self::PausableDecimal)
    }

    pub fn hostscan(c: &mut impl Console) -> Result<Option<Self>> {
        if c.command("hostscan")? == "hostscan 1" {
            return Ok(Some(if c.command("hostscan point")? == "point 1" {
                if c.command("hostscan s11")? == "s11 1" {
                    Self::PointReadS11
                } else {
                    Self::PointRead
                }
            } else {
                Self::Exact
            }));
        }
        Ok(None)
    }
    pub fn detect(c: &mut impl Console) -> Result<Self> {
        if let Some(link) = Self::hostscan(c)? {
            return Ok(link);
        }
        Self::segmented(&c.command("help")?)
    }
    pub fn segmented(help: &str) -> Result<Self> {
        for required in ["rfdiag", "sweep", "settletest"] {
            ensure!(
                help.lines()
                    .filter_map(|line| line.split_once(':'))
                    .any(|(name, _)| name.trim() == required),
                "Firmware does not advertise the required {required} command"
            );
        }
        Ok(
            if help.lines().any(|line| {
                line.trim_start().starts_with("settletest:") && line.contains("[paused-ok]")
            }) {
                Self::PausableDecimal
            } else {
                Self::Decimal
            },
        )
    }
}

pub fn front_panel_trace(c: &mut dyn Console) -> Result<Vec<Point>> {
    let grid = c.command("frequencies")?;
    let values = c.command("data 0")?;
    let hz = grid
        .lines()
        .map(str::parse::<u32>)
        .collect::<Result<Vec<_>, _>>()?;
    ensure!(
        hz.len() >= 2 && hz.windows(2).all(|p| p[0] < p[1]),
        "Invalid front-panel grid"
    );
    ensure!(
        values.lines().count() == hz.len() && c.command("frequencies")? == grid,
        "Front-panel grid changed during capture"
    );
    hz.into_iter()
        .zip(values.lines())
        .map(|(hz, row)| {
            let mut parts = row.split_whitespace();
            let re = parts.next().context("Missing panel real value")?.parse()?;
            let im = parts
                .next()
                .context("Missing panel imaginary value")?
                .parse()?;
            ensure!(parts.next().is_none(), "Invalid front-panel sample");
            Ok(Point {
                hz,
                s11: C::new(re, im),
                s21: C::new(f64::NAN, f64::NAN),
            })
        })
        .collect()
}

pub fn with_panel_paused<T>(
    c: &mut impl Console,
    f: impl FnOnce(&mut dyn Console) -> Result<T>,
) -> Result<T> {
    let state = c.command("rfdiag")?;
    let enabled = state
        .split_whitespace()
        .find_map(|s| s.strip_prefix("enabled="));
    match enabled {
        Some("0") => return f(c),
        Some("1") => (),
        _ => bail!("Cannot determine the instrument sweep state"),
    }
    let run = (|| {
        ensure!(c.command("pause")?.is_empty(), "Instrument rejected pause");
        f(c)
    })();
    let resume = c.command("resume").and_then(|s| {
        ensure!(s.is_empty(), "Instrument rejected resume: {s}");
        Ok(())
    });
    if let Err(e) = resume {
        bail!(
            "{}Could not resume the front panel: {e}",
            run.err().map(|x| format!("{x}. ")).unwrap_or_default()
        )
    }
    run
}

pub fn acquire(
    c: &mut dyn Console,
    g: Grid,
    link: Link,
    reflection: bool,
    mut progress: impl FnMut(usize) -> bool,
) -> Result<Vec<Point>> {
    g.validate()?;
    // Recheck extended requests on the actual handle, even if the port was reused.
    if !Limits::LEGACY.contains(g.start) || !Limits::LEGACY.contains(g.stop) {
        let limits = if link.is_decimal() {
            Limits::LEGACY
        } else {
            Limits::query(c).unwrap_or(Limits::LEGACY)
        };
        ensure!(
            limits.contains(g.start) && limits.contains(g.stop),
            "USB sweep range is {limits}"
        );
    }
    let mut points = Vec::new();
    let reflection = reflection && link.supports_reflection();
    if link.point_reads() && !reflection {
        for i in 0..g.count {
            ensure!(progress(i), "Cancelled");
            let hz = g.hz(i);
            let reply = c
                .command(&format!("hostscan {hz}"))
                .with_context(|| format!("Reading {hz} Hz"))?;
            let point = decode_point(&reply, hz, true)?;
            points
                .try_reserve(1)
                .context("Insufficient desktop memory")?;
            points.push(point);
        }
        ensure!(progress(points.len()), "Cancelled");
        return Ok(points);
    }
    let original = if link.is_decimal() {
        if link == Link::Decimal {
            let state = c.command("rfdiag")?;
            ensure!(
                state.split_whitespace().any(|s| s == "enabled=1"),
                "Resume sweeps on the instrument first"
            );
        }
        let saved = c.command("sweep")?;
        ensure!(
            saved.split_whitespace().count() == 3
                && saved.split_whitespace().all(|s| s.parse::<u32>().is_ok()),
            "Set the instrument to start/stop range first"
        );
        Some(saved)
    } else {
        None
    };
    let mut limit = if !link.is_decimal() {
        64
    } else if reflection {
        501
    } else {
        17
    };
    let mut current = original.clone();
    let mut changed = false;
    let result = (|| -> Result<()> {
        while points.len() < g.count {
            let next = points.len();
            ensure!(progress(next), "Cancelled");
            let (first, chunk) = g.chunk(next, limit);
            let args = format!("{} {} {}", chunk.start, chunk.stop, chunk.count);
            let reply = if link == Link::PointReadS11 {
                c.command(&format!("hostscan s11 {args}"))?
            } else if link == Link::Exact {
                c.command(&format!("hostscan {args}"))?
            } else {
                if current.as_deref() != Some(&args) {
                    changed = true;
                    let ack = c.command(&format!("sweep {args}"))?;
                    if ack == "Outside mode limits" && reflection && limit > 101 {
                        limit = 101;
                        continue;
                    }
                    ensure!(ack.is_empty(), "Device rejected the sweep: {ack}");
                    current = Some(args);
                }
                c.command(if reflection {
                    "settletest 4 0"
                } else {
                    "settletest 4 5"
                })?
            };
            let rows = decode(&reply, chunk, !link.is_decimal(), reflection)?;
            points
                .try_reserve(rows.len())
                .context("Insufficient desktop memory")?;
            points.extend(rows.into_iter().skip(next - first));
        }
        ensure!(progress(points.len()), "Cancelled");
        Ok(())
    })();
    if let Some(saved) = original.filter(|_| changed) {
        let restore = c.command(&format!("sweep {saved}")).and_then(|ack| {
            ensure!(ack.is_empty(), "{ack}");
            Ok(())
        });
        if let Err(e) = restore {
            bail!(
                "{}Original grid could not be restored: {e}",
                result.err().map(|e| format!("{e}. ")).unwrap_or_default()
            )
        }
    }
    result?;
    Ok(points)
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Device {
        grid: Grid,
        decimal: bool,
        fail: bool,
    }
    impl Console for Device {
        fn command(&mut self, s: &str) -> Result<String> {
            let w: Vec<_> = s.split_whitespace().collect();
            match w[0] {
                "rfdiag" => return Ok("enabled=1".into()),
                "sweep" if w.len() == 1 => {
                    return Ok(format!(
                        "{} {} {}",
                        self.grid.start, self.grid.stop, self.grid.count
                    ));
                }
                "sweep" | "hostscan" => {
                    self.grid = Grid {
                        start: w[1].parse()?,
                        stop: w[2].parse()?,
                        count: w[3].parse()?,
                    };
                    if w[0] == "sweep" {
                        return Ok(String::new());
                    }
                }
                "settletest" => (),
                _ => bail!("Unexpected command"),
            }
            let mut out = String::new();
            if self.decimal {
                out = format!("points={} ms=100\n", self.grid.count)
            }
            for i in 0..self.grid.count - usize::from(self.fail) {
                let values = if self.decimal {
                    "0.123456 0 1 0"
                } else {
                    "3f800001 00000000 3f800000 80000000"
                };
                out.push_str(&format!("{} {values}\n", self.grid.hz(i)));
            }
            Ok(out)
        }
    }
    #[test]
    fn restores_panel_state_on_success_and_failure() {
        struct Panel(bool, Vec<String>);
        impl Console for Panel {
            fn command(&mut self, s: &str) -> Result<String> {
                self.1.push(s.into());
                match s {
                    "rfdiag" => Ok(format!("enabled={}", u8::from(self.0))),
                    "pause" => {
                        self.0 = false;
                        Ok(String::new())
                    }
                    "resume" => {
                        self.0 = true;
                        Ok(String::new())
                    }
                    "measure" => {
                        ensure!(!self.0, "Panel still running");
                        Ok(String::new())
                    }
                    _ => bail!("Unexpected command"),
                }
            }
        }
        for enabled in [false, true] {
            for fail in [false, true] {
                let mut p = Panel(enabled, vec![]);
                let r = with_panel_paused(&mut p, |c| {
                    c.command("measure")?;
                    ensure!(!fail, "Cancelled");
                    Ok(())
                });
                assert_eq!(r.is_err(), fail);
                assert_eq!(p.0, enabled);
                assert_eq!(
                    p.1,
                    if enabled {
                        vec!["rfdiag", "pause", "measure", "resume"]
                    } else {
                        vec!["rfdiag", "measure"]
                    }
                );
            }
        }
    }

    #[test]
    fn antenna_scan_uses_two_reflection_only_batches() {
        struct Antenna {
            grid: Grid,
            reads: Vec<Grid>,
        }
        impl Console for Antenna {
            fn command(&mut self, cmd: &str) -> Result<String> {
                if cmd == "rfdiag" {
                    return Ok("enabled=1".into());
                }
                if cmd == "sweep" {
                    return Ok(format!(
                        "{} {} {}",
                        self.grid.start, self.grid.stop, self.grid.count
                    ));
                }
                if let Some(args) = cmd.strip_prefix("sweep ") {
                    let n = args
                        .split_whitespace()
                        .map(str::parse::<u32>)
                        .collect::<Result<Vec<_>, _>>()?;
                    self.grid = Grid {
                        start: n[0],
                        stop: n[1],
                        count: n[2] as usize,
                    };
                    return Ok(String::new());
                }
                ensure!(cmd == "settletest 4 0", "Unexpected {cmd}");
                self.reads.push(self.grid);
                let mut reply = format!("points={} ms=500", self.grid.count);
                for i in 0..self.grid.count {
                    reply.push_str(&format!("\n{} 0.3 0.1", self.grid.hz(i)))
                }
                Ok(reply)
            }
        }
        let g = Grid {
            start: 1_000_000,
            stop: 30_000_000,
            count: 1001,
        };
        let saved = Grid { count: 101, ..g };
        let mut dev = Antenna {
            grid: saved,
            reads: vec![],
        };
        let p = acquire(&mut dev, g, Link::PausableDecimal, true, |_| true).unwrap();
        assert_eq!(dev.grid, saved);
        assert_eq!(
            dev.reads.iter().map(|g| g.count).collect::<Vec<_>>(),
            [501, 500]
        );
        assert!(
            p.iter()
                .enumerate()
                .all(|(i, p)| p.hz == g.hz(i) && p.s21.re.is_nan())
        );
    }

    #[test]
    #[ignore = "requires hardware already set to 50 kHz–1 GHz, 501 points"]
    fn bench_usb_501() -> Result<()> {
        let port = std::env::var("NANOVNA_TEST_PORT")?;
        let grid = Grid {
            start: 50_000,
            stop: 1_000_000_000,
            count: 501,
        };
        let start = Instant::now();
        let mut usb = Usb::open(&port)?;
        let link = Link::detect(&mut usb)?;
        let antenna = link.for_sweep(&mut usb, true)?;
        let setup = start.elapsed();
        ensure!(link.point_reads(), "Hostscan point support required");
        let saved = usb.command("sweep")?;
        ensure!(saved == "50000 1000000000 501", "Unexpected grid: {saved}");
        let cal = usb.command("cal")?;
        println!(
            "{} setup={setup:?} fast={}",
            usb.command("version")?,
            link.supports_reflection()
        );
        let state = |c: &mut dyn Console| -> Result<bool> {
            let s = c.command("rfdiag")?;
            ensure!(s.contains("enabled="), "Missing sweep state");
            Ok(s.contains("enabled=1"))
        };
        let running = state(&mut usb)?;
        let started = Instant::now();
        with_panel_paused(&mut usb, |dev| {
            ensure!(!state(dev)?, "Not paused");
            let t = Instant::now();
            let reply = dev.command("settletest 4 0")?;
            let rows = decode(&reply, grid, false, true)?;
            println!(
                "settletest USB {:?} {}",
                t.elapsed(),
                reply.lines().next().unwrap()
            );
            ensure!(
                rows.iter().all(|p| p.s11.is_finite()),
                "Invalid diagnostic readings"
            );
            for (name, mode, reflection) in [
                ("antenna", antenna, antenna.supports_reflection()),
                ("point reads", link, false),
            ] {
                if name == "point reads" && std::env::var_os("NANOVNA_ANTENNA_ONLY").is_some() {
                    continue;
                }
                let t = Instant::now();
                let data = acquire(dev, grid, mode, reflection, |_| true)?;
                println!("hostscan {name} USB {:?}", t.elapsed());
                ensure!(
                    data.len() == 501
                        && data
                            .iter()
                            .all(|p| p.s11.is_finite() && p.s21.is_finite() != reflection),
                    "Invalid hostscan readings"
                );
                ensure!(!state(dev)?, "Unexpected resume");
            }
            Ok(())
        })?;
        ensure!(
            state(&mut usb)? == running
                && saved == usb.command("sweep")?
                && cal == usb.command("cal")?,
            "Panel changed"
        );
        println!(
            "State, grid and calibration status restored. Combined time {:?}",
            started.elapsed()
        );
        Ok(())
    }

    #[test]
    #[ignore = "requires hostscan hardware with a running front-panel sweep"]
    fn bench_hostscan_1001_pause_resume() -> Result<()> {
        struct Audit<'a> {
            dev: &'a mut dyn Console,
            completed: u32,
            reads: usize,
        }
        impl Audit<'_> {
            fn verify(&mut self) -> Result<()> {
                let (enabled, completed) = state(self.dev)?;
                ensure!(
                    enabled == 0 && completed == self.completed,
                    "Panel moved at point {}: enabled={enabled} sweeps={completed}",
                    self.reads
                );
                println!("points={} enabled={enabled} sweeps={completed}", self.reads);
                Ok(())
            }
        }
        impl Console for Audit<'_> {
            fn command(&mut self, s: &str) -> Result<String> {
                let row = self.dev.command(s)?;
                self.reads += 1;
                if self.reads.is_multiple_of(100) {
                    self.verify()?
                }
                Ok(row)
            }
        }
        fn state(c: &mut dyn Console) -> Result<(u32, u32)> {
            let reply = c.command("rfdiag")?;
            let field = |key: &str| -> Result<u32> {
                Ok(reply
                    .split_whitespace()
                    .find_map(|s| s.strip_prefix(key))
                    .context("Missing diagnostic field")?
                    .parse()?)
            };
            Ok((field("enabled=")?, field("sweeps=")?))
        }
        let port = std::env::var("NANOVNA_TEST_PORT")?;
        let mut usb = Usb::open(&port)?;
        println!("firmware={} port={port}", usb.command("version")?);
        ensure!(
            Link::detect(&mut usb)?.point_reads(),
            "Point-read firmware required"
        );
        let before = state(&mut usb)?;
        ensure!(before.0 == 1, "Start the front-panel sweep before testing");
        let saved = usb.command("sweep")?;
        let grid = Grid {
            start: 1_000_000,
            stop: 30_000_000,
            count: 1001,
        };
        let cal = crate::instrument_cal::InstrumentCal::read(&mut usb, &port)?
            .filter(|cal| cal.covers(grid));
        let start = Instant::now();
        let (samples, held) = with_panel_paused(&mut usb, |dev| {
            let (enabled, completed) = state(dev)?;
            ensure!(enabled == 0, "Front panel did not pause");
            let mut audit = Audit {
                dev,
                completed,
                reads: 0,
            };
            audit.verify()?;
            let rows = acquire(&mut audit, grid, Link::PointRead, false, |_| true)?;
            audit.verify()?;
            ensure!(
                audit.reads == 1001 && rows.iter().all(|p| p.s11.is_finite() && p.s21.is_finite()),
                "Incomplete host acquisition"
            );
            Ok((rows, completed))
        })?;
        let elapsed = start.elapsed();
        let limit = Instant::now() + Duration::from_secs(20);
        loop {
            let (enabled, completed) = state(&mut usb)?;
            ensure!(enabled == 1, "Front panel failed to resume");
            if completed > held {
                println!("resumed enabled={enabled} sweeps={completed}, held={held}");
                break;
            }
            ensure!(Instant::now() < limit, "No new completed front-panel sweep");
            std::thread::sleep(Duration::from_millis(250));
        }
        ensure!(
            usb.command("sweep")? == saved,
            "Front panel frequency grid changed"
        );
        if let Ok(path) = std::env::var("NANOVNA_BENCH_CSV") {
            let mut out = std::io::BufWriter::new(std::fs::File::create_new(path)?);
            writeln!(
                out,
                "frequency_hz,s11_real,s11_imag,s21_real,s21_imag,corrected_s11_real,corrected_s11_imag"
            )?;
            for p in samples {
                write!(
                    out,
                    "{},{},{},{},{},",
                    p.hz, p.s11.re, p.s11.im, p.s21.re, p.s21.im
                )?;
                if let Some(cal) = &cal {
                    let z = cal.correct(p).s11;
                    writeln!(out, "{},{}", z.re, z.im)?
                } else {
                    writeln!(out, ",")?
                }
            }
            out.flush()?;
        }
        println!(
            "1001-point audited USB sweep {:.2}s including diagnostics; panel grid {saved}",
            elapsed.as_secs_f64()
        );
        Ok(())
    }

    #[test]
    #[ignore = "requires the connected base14 instrument in antenna mode"]
    fn bench_antenna_and_hold() -> Result<()> {
        let port = std::env::var("NANOVNA_TEST_PORT")?;
        let mut usb = Usb::open(&port)?;
        let saved = usb.command("sweep")?;
        let n = saved
            .split_whitespace()
            .map(str::parse::<u32>)
            .collect::<Result<Vec<_>, _>>()?;
        ensure!(n.len() == 3, "Invalid bench grid");
        let g = Grid {
            start: n[0],
            stop: n[1],
            count: n[2] as usize,
        }
        .validate()?;
        ensure!(g.count <= 501, "Bench grid too large");
        let cal = crate::instrument_cal::InstrumentCal::read(&mut usb, &port)?
            .context("Bench needs active S11 calibration")?;
        ensure!(cal.covers(g), "Calibration span mismatch");
        with_panel_paused(&mut usb, |c| {
            let state = c.command("rfdiag")?;
            ensure!(
                state.split_whitespace().any(|s| s == "enabled=0"),
                "Pause did not take effect"
            );
            Ok(())
        })?;
        let t = Instant::now();
        let p = acquire(&mut usb, g, Link::Decimal, true, |_| true)?;
        ensure!(
            usb.command("sweep")? == saved && usb.command("cal")?.contains("cal'ed"),
            "Bench setup changed"
        );
        let dp = cal.correct(p[0]);
        let display = usb.command("data 0")?;
        let pair = display
            .lines()
            .next()
            .context("Missing display sample")?
            .split_whitespace()
            .map(str::parse::<f64>)
            .collect::<Result<Vec<_>, _>>()?;
        ensure!(pair.len() == 2, "Invalid display data");
        println!(
            "{} points in {:.2}s including diagnostics and display readback; first |S11| raw {:.5}, corrected {:.5}, panel {:.5}",
            p.len(),
            t.elapsed().as_secs_f64(),
            p[0].s11.norm(),
            dp.s11.norm(),
            pair[0].hypot(pair[1])
        );
        Ok(())
    }

    #[test]
    fn unmodified_base14_releases_use_decimal_protocol() {
        struct Original(&'static str, &'static str);
        impl Console for Original {
            fn command(&mut self, s: &str) -> Result<String> {
                match s {
                    "hostscan" => Ok("Command not recognised.".into()),
                    "version" => Ok(self.0.into()),
                    "help" => Ok(self.1.into()),
                    _ => bail!("Unexpected probe {s}"),
                }
            }
        }
        let help = "rfdiag: receiver status\nsweep: usage\nsettletest: acquisition";
        for v in [
            "0.2.0-base14.7",
            "0.2.0-base14.8",
            "0.2.0-base14.9",
            "0.2.0-base14.10",
            "0.2.0-base14.11",
            "0.2.0-base14.99",
        ] {
            assert!(matches!(
                Link::detect(&mut Original(v, help)),
                Ok(Link::Decimal)
            ));
        }
        assert!(matches!(
            Link::detect(&mut Original(
                "0.2.0-base14.13",
                "rfdiag: status\nsweep: grid\nsettletest: RF timing [paused-ok]"
            )),
            Ok(Link::PausableDecimal)
        ));
        assert!(matches!(
            Link::detect(&mut Original("3.0-next", help)),
            Ok(Link::Decimal)
        ));
        assert!(Link::detect(&mut Original("1.0.5", "sweep: set grid")).is_err());
        assert!(
            Link::detect(&mut Original(
                "0.2.0-base14.11",
                "rfdiag: sweep and settletest"
            ))
            .is_err()
        );
    }

    #[test]
    #[ignore = "requires a running base14 instrument on NANOVNA_TEST_PORT"]
    fn bench_read_existing_grid() -> Result<()> {
        let mut usb = Usb::open(&std::env::var("NANOVNA_TEST_PORT")?)?;
        ensure!(
            Link::detect(&mut usb)? == Link::Decimal,
            "Expected original firmware"
        );
        let grid = usb.command("sweep")?;
        let fields = grid
            .split_whitespace()
            .map(str::parse::<u32>)
            .collect::<std::result::Result<Vec<_>, _>>()?;
        ensure!(
            fields.len() == 3 && fields[2] >= 2,
            "Invalid instrument grid"
        );
        let g = Grid {
            start: fields[0],
            stop: fields[1],
            count: fields[2] as usize,
        }
        .validate()?;
        let reply = usb.command("settletest 4 5")?;
        let mut lines = reply.lines();
        ensure!(
            lines
                .next()
                .unwrap_or_default()
                .starts_with(&format!("points={} ", g.count)),
            "Unexpected acquisition header"
        );
        let count = g.count.min(17);
        for i in 0..count {
            let p = decode_point(
                lines.next().context("Missing sample")?,
                g.hz(i * (g.count - 1) / (count - 1)),
                false,
            )?;
            ensure!(
                p.s11.is_finite() && p.s21.is_finite(),
                "Invalid receiver sample"
            );
        }
        ensure!(
            lines.next().is_none() && usb.command("sweep")? == grid,
            "Grid or response changed"
        );
        println!("Validated {count} live S11/S21 samples on grid {grid}");
        Ok(())
    }

    #[test]
    fn legacy_batches_require_advertised_support() -> Result<()> {
        struct Help(&'static str);
        impl Console for Help {
            fn command(&mut self, cmd: &str) -> Result<String> {
                assert_eq!(cmd, "help");
                Ok(self.0.into())
            }
        }
        let mut dev = Help("hostscan:    hostscan [Hz | start stop count]");
        assert!(Link::PointRead.for_sweep(&mut dev, true)? == Link::Exact);
        assert!(Link::PointRead.for_sweep(&mut dev, false)? == Link::PointRead);
        dev.0 = "scan: scan start stop count\nhostscan: hostscan Hz";
        assert!(Link::PointRead.for_sweep(&mut dev, true)? == Link::PointRead);
        Ok(())
    }

    #[test]
    fn limits_require_complete_supported_reply() {
        struct Reply(&'static str);
        impl Console for Reply {
            fn command(&mut self, cmd: &str) -> Result<String> {
                assert_eq!(cmd, "hostscan limits");
                if self.0.is_empty() {
                    bail!("timeout")
                }
                Ok(self.0.into())
            }
        }
        for reply in [
            "",
            "Invalid grid or mode",
            "limits 2 10000 2700000000",
            "limits 1 0 1",
            "limits 1 10000",
            "limits 1 2 2",
            "limits 1 10 1",
            "limits 1 10 4294967296",
            "limits 1 1 2 extra",
        ] {
            let mut dev = Reply(reply);
            assert_eq!(Limits::query(&mut dev), None);
            let g = Grid {
                start: 50000,
                stop: 2_700_000_000,
                count: 2,
            };
            assert!(acquire(&mut dev, g, Link::PointReadS11, true, |_| true).is_err());
        }
        let future = Limits::query(&mut Reply("limits 1 15000 3100000000")).unwrap();
        assert_eq!(future.max, 3_100_000_000);
        assert_eq!(future.min, 15000);
    }

    #[test]
    fn fast_reflection_preserves_host_grid_and_channel_selection() -> Result<()> {
        #[derive(Default)]
        struct Radio(usize);
        impl Console for Radio {
            fn command(&mut self, cmd: &str) -> Result<String> {
                let words: Vec<_> = cmd.split_ascii_whitespace().collect();
                Ok(match words.as_slice() {
                    ["hostscan"] => "hostscan 1".into(),
                    ["hostscan", "point"] => "point 1".into(),
                    ["hostscan", "s11"] => "s11 1".into(),
                    ["hostscan", "limits"] => "limits 1 10000 2700000000".into(),
                    ["hostscan", "s11", lo, hi, n] => {
                        let g = Grid {
                            start: lo.parse()?,
                            stop: hi.parse()?,
                            count: n.parse()?,
                        }
                        .validate()?;
                        assert!(g.count <= 64);
                        self.0 += 1;
                        (0..g.count)
                            .map(|i| format!("{} 3f800001 80000000\n", g.hz(i)))
                            .collect()
                    }
                    ["hostscan", hz] => format!("{hz} 3f800001 80000000 3f800000 00000000"),
                    _ => panic!("Unexpected command: {cmd}"),
                })
            }
        }
        for (stop, count) in [
            (2_700_000_000, 501),
            (1_000_000_000, 501),
            (999_999_991, 1001),
            (50064, 65),
        ] {
            let mut dev = Radio::default();
            let link = Link::detect(&mut dev)?;
            let grid = Grid {
                start: 50_000,
                stop,
                count,
            };
            let rows = acquire(&mut dev, grid, link, true, |_| true)?;
            assert_eq!(rows.len(), count);
            assert!(rows.iter().enumerate().all(|(i, p)| p.hz == grid.hz(i)
                && p.s11.re == f32::from_bits(0x3f800001) as f64
                && p.s11.im.is_sign_negative()
                && p.s21.is_nan()));
            if count == 501 {
                assert_eq!(dev.0, 8);
            }
            let batches = dev.0;
            assert!(
                acquire(&mut dev, grid, link, false, |_| true)?
                    .iter()
                    .all(|p| p.s21.re == 1.)
            );
            assert_eq!(dev.0, batches);
            assert!(acquire(&mut dev, grid, link, true, |i| i == 0).is_err());
            assert_eq!(dev.0, batches + 1);
        }
        Ok(())
    }

    #[test]
    fn host_controls_each_point() {
        #[derive(Default)]
        struct Receiver(Vec<u32>);
        impl Console for Receiver {
            fn command(&mut self, s: &str) -> Result<String> {
                match s {
                    "hostscan" => Ok("hostscan 1".into()),
                    "hostscan point" => Ok("point 1".into()),
                    "hostscan s11" => Ok("Invalid grid or mode".into()),
                    _ => {
                        let hz = s
                            .strip_prefix("hostscan ")
                            .context("Unexpected command")?
                            .parse::<u32>()?;
                        self.0.push(hz);
                        Ok(format!("{hz} 3f800001 00000000 bf800001 80000000"))
                    }
                }
            }
        }
        let g = Grid {
            start: 50000,
            stop: 999999991,
            count: 5003,
        };
        let mut r = Receiver::default();
        let link = Link::detect(&mut r).unwrap();
        let samples = acquire(&mut r, g, link, true, |_| true).unwrap();
        assert_eq!(r.0, (0..g.count).map(|i| g.hz(i)).collect::<Vec<_>>());
        assert!(samples.iter().zip(r.0).all(|(p, hz)| p.hz == hz
            && p.s11.re == f32::from_bits(0x3f800001) as f64
            && p.s21.im.is_sign_negative()));
        let mut r = Receiver::default();
        assert!(acquire(&mut r, g, link, false, |i| i < 2).is_err());
        assert_eq!(r.0.len(), 2);
        for reply in [
            "50001 00000000 00000000 00000000 00000000",
            "50000 00000000",
            "50000 00000000 00000000 00000000 00000000 extra",
        ] {
            assert!(decode_point(reply, 50000, true).is_err());
        }
    }

    #[test]
    fn stitched_grids_and_precision() {
        for n in [2, 17, 18, 64, 65, 501, 5003] {
            let g = Grid {
                start: 50_000,
                stop: 999_999_991,
                count: n,
            };
            for decimal in [true, false] {
                let mut d = Device {
                    grid: g,
                    decimal,
                    fail: false,
                };
                let p = acquire(
                    &mut d,
                    g,
                    if decimal { Link::Decimal } else { Link::Exact },
                    false,
                    |_| true,
                )
                .unwrap();
                assert_eq!(p.len(), n);
                assert!(p.iter().enumerate().all(|(i, p)| p.hz == g.hz(i)));
                if decimal {
                    assert_eq!(d.grid, g)
                } else {
                    assert_eq!(p[0].s11.re, f32::from_bits(0x3f800001) as f64)
                }
            }
        }
    }
    #[test]
    fn failed_or_cancelled_legacy_scan_restores_grid() {
        let saved = Grid {
            start: 50000,
            stop: 70000,
            count: 101,
        };
        for fail in [true, false] {
            let mut d = Device {
                grid: saved,
                decimal: true,
                fail,
            };
            assert!(
                acquire(
                    &mut d,
                    Grid {
                        count: 197,
                        ..saved
                    },
                    Link::Decimal,
                    false,
                    |i| i == 0
                )
                .is_err()
            );
            assert_eq!(d.grid, saved);
        }
    }
}
