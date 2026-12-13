use crate::device::Console;
use anyhow::{Context, Result, ensure};
use chrono::{Datelike, Local, NaiveDateTime, Timelike};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Hw31,
    ReadOnly,
    Writable,
    Unknown,
}
impl Platform {
    pub fn identify(info: &str) -> Self {
        // Only the explicit firmware target line is authoritative. In particular,
        // both HW3.2 variants use the same version string and LCD profile.
        let mut targets = info.lines().filter(|line| line.starts_with("target="));
        let target = targets.next();
        if targets.next().is_some() {
            return Self::Unknown;
        }
        match target {
            Some("target=HW3.2 rtc=write") => Self::Writable,
            Some("target=HW3.2 rtc=read") => Self::ReadOnly,
            Some("target=HW3.1 rtc=none") => Self::Hw31,
            _ => Self::Unknown,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Hw31 => "HW3.1",
            Self::ReadOnly | Self::Writable => "HW3.2",
            Self::Unknown => "Unreported",
        }
    }
    pub fn readable(self) -> bool {
        matches!(self, Self::ReadOnly | Self::Writable)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clock {
    Unavailable,
    Unset,
    Set(NaiveDateTime),
}
impl Clock {
    fn parse(reply: &str) -> Self {
        if reply == "UNSET" {
            return Self::Unset;
        }
        if reply.len() != 15
            || reply.as_bytes()[8] != b' '
            || !reply
                .bytes()
                .enumerate()
                .all(|(i, b)| i == 8 || b.is_ascii_digit())
        {
            return Self::Unavailable;
        }
        match NaiveDateTime::parse_from_str(reply, "%Y%m%d %H%M%S") {
            Ok(dt) if (2000..=2099).contains(&dt.year()) && dt.nanosecond() == 0 => Self::Set(dt),
            _ => Self::Unavailable,
        }
    }
    pub fn read(dev: &mut impl Console, platform: Platform) -> Self {
        if !platform.readable() {
            return Self::Unavailable;
        }
        Self::parse(&dev.command("time").unwrap_or_default())
    }
    pub fn label(self) -> String {
        match self {
            Self::Unavailable => "Unavailable".into(),
            Self::Unset => "Unset".into(),
            Self::Set(dt) => dt.format("%Y-%m-%d %H:%M:%S").to_string(),
        }
    }
    fn close(self, now: NaiveDateTime) -> bool {
        matches!(self,Self::Set(dt) if (dt-now).num_seconds().abs()<=2)
    }
}

pub fn local() -> NaiveDateTime {
    Local::now().naive_local().with_nanosecond(0).unwrap()
}

/// Re-identify the device on the same open port used for the write.
pub fn sync(dev: &mut impl Console, now: impl Fn() -> NaiveDateTime) -> Result<(Clock, String)> {
    let info = dev.command("info")?;
    let platform = Platform::identify(&info);
    ensure!(
        platform == Platform::Writable,
        "Writable HW3.2 clock not confirmed"
    );
    let before = Clock::read(dev, platform);
    ensure!(before != Clock::Unavailable, "No valid RTC response");
    let pc = now();
    ensure!(
        (2000..=2099).contains(&pc.year()),
        "PC year outside 2000-2099"
    );
    let reply = dev
        .command(&format!("time {}", pc.format("%Y%m%d %H%M%S")))
        .context("Clock write failed")?;
    ensure!(reply != "ERR time", "Instrument rejected the clock update");
    ensure!(
        matches!(Clock::parse(&reply), Clock::Set(_)),
        "Clock update was not acknowledged"
    );
    let after = Clock::read(dev, platform);
    ensure!(after.close(now()), "Clock readback did not match Studio");
    Ok((after, format!("Verified at {}", pc.format("%H:%M:%S"))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    struct Script(VecDeque<(&'static str, &'static str)>);
    impl Console for Script {
        fn command(&mut self, cmd: &str) -> Result<String> {
            let (request, reply) = self.0.pop_front().expect("unexpected command");
            assert_eq!(cmd, request);
            Ok(reply.into())
        }
    }
    const INFO: (&str, &str) = (
        "info",
        "DeepVNA 101 HW3.2 experimental\ntarget=HW3.2 rtc=write\nLCD profile: HW3.1 stock",
    );
    fn now() -> NaiveDateTime {
        NaiveDateTime::parse_from_str("20280229 000102", "%Y%m%d %H%M%S").unwrap()
    }
    #[test]
    fn targets_and_dates() {
        assert_eq!(Platform::identify(INFO.1), Platform::Writable);
        assert_eq!(Platform::identify("target=HW3.1 rtc=none"), Platform::Hw31);
        assert_eq!(
            Platform::identify("LCD profile: HW3.1 stock"),
            Platform::Unknown
        );
        for bad in [
            "",
            "ERR time",
            "20270229 000102",
            "20280229 240000",
            "20280229 000160",
            "20280229 000102 OK",
            "21000101 000000",
        ] {
            assert_eq!(Clock::parse(bad), Clock::Unavailable);
        }
        assert_eq!(Clock::parse("20280229 000102"), Clock::Set(now()));
    }
    #[test]
    fn no_writes_to_legacy_unknown_or_invalid_rtc() {
        for info in [
            "target=HW3.1 rtc=none",
            "unknown",
            "target=HW3.2 rtc=read",
            "target=HW3.2 rtc=write extra",
            "target=HW3.2 rtc=write\ntarget=HW3.2 rtc=read",
        ] {
            let mut dev = Script(VecDeque::from([("info", info)]));
            assert!(sync(&mut dev, now).is_err());
        }
        let mut dev = Script(VecDeque::from([INFO, ("time", "ERR time")]));
        assert!(sync(&mut dev, now).is_err());
        let mut dev = Script(VecDeque::from([("time", "20280229 000100")]));
        assert!(matches!(
            Clock::read(&mut dev, Platform::ReadOnly),
            Clock::Set(_)
        ));
        let mut dev = Script(VecDeque::from([
            INFO,
            ("time", "UNSET"),
            ("time 20280229 000102", "ERR time"),
        ]));
        assert!(sync(&mut dev, now).is_err());
    }
    #[test]
    fn sync_unset_and_verify() {
        for (readback, expected) in [
            ("20280229 000103", true),
            ("UNSET", false),
            ("20280228 235959", false),
        ] {
            let mut dev = Script(VecDeque::from([
                INFO,
                ("time", "UNSET"),
                ("time 20280229 000102", "20280229 000102"),
                ("time", readback),
            ]));
            assert_eq!(sync(&mut dev, now).is_ok(), expected);
            assert!(dev.0.is_empty());
        }
    }
}
