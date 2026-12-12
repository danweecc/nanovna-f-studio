use crate::{
    chart::GREEN,
    comparison::AMBER,
    device::{Console, Link, Usb},
};
use anyhow::{Result, ensure};
use eframe::egui::*;
use serialport::{SerialPortInfo, SerialPortType};
use std::{
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

struct Report {
    version: String,
    link: Option<Link>,
    features: Vec<(&'static str, bool)>,
}

impl Report {
    fn read(dev: &mut impl Console) -> Result<Self> {
        let host = Link::hostscan(dev)?;
        let help = match dev.command("help") {
            Ok(help) => help,
            Err(_) if host.is_some() => String::new(),
            Err(err) => return Err(err),
        };
        let has = |key: &str| {
            help.lines()
                .filter_map(|line| line.split_once(':'))
                .any(|(cmd, _)| cmd.trim() == key)
        };
        let segmented = Link::segmented(&help).ok();
        let link = host.or(segmented);
        ensure!(
            link.is_some() || (has("frequencies") && has("data")),
            "Unrecognized USB console"
        );
        let version = dev.command("version").unwrap_or_default();
        let version = if version.is_empty() || version.contains("not recognised") {
            "Unknown".into()
        } else {
            version
        };
        let features = vec![
            ("Full-resolution S11 / S21", host.is_some()),
            (
                "PC-controlled point reads",
                host.is_some_and(Link::point_reads),
            ),
            ("S11-only hostscan", host == Some(Link::PointReadS11)),
            (
                "Pause and resume",
                has("rfdiag") && has("pause") && has("resume"),
            ),
            ("Segmented acquisition", segmented.is_some()),
            (
                "Paused segmented reads",
                segmented == Some(Link::PausableDecimal),
            ),
            ("Sweep grid import", has("frequencies")),
            ("Trace and SWR settings", has("trace") && has("rfdiag")),
            ("Marker import", has("marker")),
            ("USB screen capture", has("capture")),
            ("Front-panel overlay", has("frequencies") && has("data")),
            (
                "S11 calibration import",
                has("cal") && has("data") && has("frequencies"),
            ),
        ];
        Ok(Self {
            version,
            link,
            features,
        })
    }
    fn mode(&self) -> &'static str {
        match self.link {
            Some(Link::PointReadS11) => "PC sweep · fast S11",
            Some(Link::PointRead) => "PC sweep · float32",
            Some(Link::Exact) => "Segmented · float32",
            Some(Link::PausableDecimal) => "Segmented · paused",
            Some(Link::Decimal) => "Segmented · running",
            None => "Acquisition unavailable",
        }
    }
}

fn named_instrument(port: &SerialPortInfo) -> bool {
    let SerialPortType::UsbPort(info) = &port.port_type else {
        return false;
    };
    info.product
        .as_ref()
        .is_some_and(|name| name.to_lowercase().contains("nanovna"))
}

fn probe_candidate(port: &SerialPortInfo) -> bool {
    named_instrument(port)
        || matches!(&port.port_type, SerialPortType::UsbPort(info)
        if info.vid==0x0483 && info.pid==0x5740)
}

enum Status {
    Idle,
    Missing,
    Detected,
    Online(Report),
    Failed(String),
}
struct Check {
    port: String,
    ports: Vec<String>,
    result: Option<Status>,
}
#[derive(Default)]
pub struct Monitor {
    pub access: Arc<Mutex<()>>,
    selected: String,
    status: Option<Status>,
    worker: Option<thread::JoinHandle<Result<Check>>>,
    next: Option<Instant>,
    verified: Option<Instant>,
    manual: bool,
    busy: bool,
    demo: bool,
    generation: u64,
    worker_generation: u64,
}

impl Monitor {
    pub fn disconnected(&self) -> bool {
        matches!(self.status, Some(Status::Missing | Status::Failed(_)))
    }
    pub fn check(&mut self) {
        self.manual = true;
        self.refresh();
    }
    pub fn refresh(&mut self) {
        self.next = None;
        self.status = None;
        self.generation += 1;
    }
    pub fn tick(
        &mut self,
        ctx: &Context,
        port: &mut String,
        ports: &mut Vec<String>,
        demo: bool,
        busy: bool,
    ) {
        let selected = port.trim();
        if self.selected != selected || self.demo != demo {
            self.demo = demo;
            self.selected = selected.to_owned();
            self.status = None;
            self.manual = false;
            self.next = None;
            self.verified = None;
            self.generation += 1;
        }
        if self.busy != busy {
            self.busy = busy;
            self.next = None;
            self.generation += 1;
            if !busy {
                if !demo && !self.selected.is_empty() {
                    self.manual = true;
                }
                self.status = None;
            }
        }
        if self
            .worker
            .as_ref()
            .is_some_and(|worker| worker.is_finished())
        {
            let result = self.worker.take().unwrap().join();
            if self.generation == self.worker_generation {
                match result {
                    Ok(Ok(check)) => {
                        *ports = check.ports;
                        if self.selected.is_empty() && !check.port.is_empty() {
                            *port = check.port.clone();
                            self.selected = check.port;
                        }
                        if let Some(status) = check.result {
                            if matches!(status, Status::Online(_)) {
                                self.verified = Some(Instant::now());
                            }
                            self.status = Some(status);
                        }
                    }
                    Ok(Err(err)) => self.status = Some(Status::Failed(format!("{err:#}"))),
                    Err(_) => self.status = Some(Status::Failed("USB check interrupted".into())),
                }
                self.next = Some(
                    Instant::now()
                        + Duration::from_secs(
                            if matches!(self.status, Some(Status::Online(_))) && !busy {
                                5
                            } else {
                                2
                            },
                        ),
                );
            }
        }
        if demo {
            return;
        }
        if self.worker.is_some() {
            ctx.request_repaint_after(Duration::from_millis(150));
            return;
        }
        if let Some(next) = self.next
            && next > Instant::now()
        {
            ctx.request_repaint_after(next.saturating_duration_since(Instant::now()));
            return;
        }
        let mut port = self.selected.clone();
        let access = self.access.clone();
        let manual = self.manual;
        self.worker_generation = self.generation;
        self.worker = Some(thread::spawn(move || {
            let list = serialport::available_ports()?;
            if port.is_empty()
                && let Some(found) = list.iter().find(|p| named_instrument(p))
            {
                port = found.port_name.clone();
            }
            let found = list.iter().find(|p| p.port_name == port);
            let result = if port.is_empty() {
                Some(Status::Idle)
            } else if found.is_none() && (!manual || cfg!(windows)) {
                Some(Status::Missing)
            } else if busy {
                None
            } else if manual || found.is_some_and(probe_candidate) {
                let _guard = match access.try_lock() {
                    Ok(guard) => guard,
                    Err(std::sync::TryLockError::WouldBlock) => {
                        return Ok(Check {
                            port,
                            ports: list.into_iter().map(|p| p.port_name).collect(),
                            result: None,
                        });
                    }
                    Err(err) => anyhow::bail!("USB access interrupted: {err}"),
                };
                Some(
                    match (|| {
                        if let Some(mut usb) = Usb::resume_panel(&port) {
                            let report = Report::read(&mut usb)?;
                            usb.park_panel(port.clone());
                            Ok(report)
                        } else {
                            Usb::probe(&port).and_then(|mut usb| Report::read(&mut usb))
                        }
                    })() {
                        Ok(report) => Status::Online(report),
                        Err(err) => Status::Failed(format!("{err:#}")),
                    },
                )
            } else {
                Some(Status::Detected)
            };
            Ok(Check {
                port,
                ports: list.into_iter().map(|p| p.port_name).collect(),
                result,
            })
        }));
        ctx.request_repaint_after(Duration::from_millis(150));
    }

    pub fn header(&mut self, ui: &mut Ui, demo: bool, activity: Option<&str>) {
        if demo {
            ui.colored_label(AMBER, "Demo · USB idle");
            return;
        }
        let port = if self.selected.is_empty() || self.selected.len() > 16 {
            "USB".to_owned()
        } else {
            self.selected.clone()
        };
        let (color, label) = self.indicator(activity);
        let title = RichText::new(format!("     {port} · {label}")).color(color);
        let button = ui.menu_button(title, |ui| self.details(ui, label)).response;
        ui.painter()
            .circle_filled(button.rect.left_center() + vec2(12., 0.), 4., color);
        button.on_hover_text("USB status and firmware capabilities");
        if let Some(Status::Online(report)) = &self.status
            && ui.available_width() > 650.
        {
            ui.weak(report.mode());
        }
    }

    fn indicator<'a>(&self, activity: Option<&'a str>) -> (Color32, &'a str) {
        match &self.status {
            Some(Status::Missing) => (Color32::LIGHT_RED, "Disconnected"),
            _ if activity.is_some() => (AMBER, activity.unwrap_or_default()),
            Some(Status::Online(report)) if report.link.is_none() => (AMBER, "Limited"),
            Some(Status::Online(_)) => (GREEN, "Connected"),
            Some(Status::Detected) => (AMBER, "Check USB"),
            Some(Status::Idle) => (Color32::GRAY, "Select port"),
            Some(Status::Failed(_)) => (Color32::LIGHT_RED, "Unavailable"),
            None => (AMBER, "Checking…"),
        }
    }

    pub fn status_label<'a>(&self, activity: Option<&'a str>) -> &'a str {
        self.indicator(activity).1
    }

    fn details(&mut self, ui: &mut Ui, label: &str) {
        ui.set_width(320.);
        ui.strong("USB connection");
        if !self.selected.is_empty() {
            ui.label(format!("{} · {label}", self.selected));
        }
        match &self.status {
            Some(Status::Online(report)) => {
                ui.label(format!("Firmware  {}", report.version));
                ui.strong(report.mode());
                if let Some(when) = self.verified {
                    ui.small(format!(
                        "Capabilities checked {} s ago",
                        when.elapsed().as_secs()
                    ));
                    ui.ctx().request_repaint_after(Duration::from_secs(1));
                }
                ui.separator();
                ui.strong("Firmware capabilities");
                Grid::new("usb_features")
                    .num_columns(2)
                    .spacing([12., 5.])
                    .show(ui, |ui| {
                        for &(name, available) in &report.features {
                            ui.label(name);
                            if available {
                                ui.colored_label(GREEN, "Supported");
                            } else {
                                ui.weak("Unreported");
                            }
                            ui.end_row();
                        }
                    });
                if report.link.is_some_and(Link::is_decimal) {
                    ui.colored_label(AMBER,"Enable Segmented USB compatibility to scan. Grid changes can clear active calibration.");
                }
            }
            Some(Status::Failed(message)) => {
                ui.colored_label(Color32::LIGHT_RED, message);
                ui.small("Check the cable and close other programs using this port.");
            }
            Some(Status::Missing) => {
                ui.label("The selected port is absent. Waiting for reconnection.");
            }
            Some(Status::Detected) => {
                ui.label("Port detected. Check this port to verify the instrument and enable monitoring.");
            }
            Some(Status::Idle) => {
                ui.label("Choose the NanoVNA-F serial port under Acquisition.");
            }
            None => {
                ui.label("Waiting for instrument information…");
            }
        }
        ui.separator();
        ui.small("Checks run every 5 seconds while connected and idle. Studio releases the port between checks.");
        if ui
            .add_enabled(
                !self.busy && !self.selected.is_empty(),
                Button::new("Check connection"),
            )
            .clicked()
        {
            self.check();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake {
        host: bool,
        help: &'static str,
    }
    impl Console for Fake {
        fn command(&mut self, command: &str) -> Result<String> {
            Ok(match command {
                "hostscan" if self.host => "hostscan 1",
                "hostscan" => "Command not recognised.",
                "hostscan point" if self.host => "point 1",
                "hostscan s11" if self.host => "s11 1",
                "help" => self.help,
                "version" => "future-release",
                _ => panic!("Unexpected USB command {command}"),
            }
            .into())
        }
    }
    #[test]
    fn checks_capabilities_independently_of_version() -> Result<()> {
        let mut dev = Fake {
            host: true,
            help: "rfdiag: status\nsweep: usage\nsettletest: timing [paused-ok]\npause: pause\nresume: resume\ncal: status\ndata: values\nfrequencies: grid\ntrace: views\nmarker: list\ncapture: LCD",
        };
        let report = Report::read(&mut dev)?;
        assert!(report.link == Some(Link::PointReadS11));
        assert!(report.features.iter().all(|(_, supported)| *supported));
        dev.host = false;
        let legacy = Report::read(&mut dev)?;
        assert!(legacy.link == Some(Link::PausableDecimal));
        assert_eq!(report.version, legacy.version);
        assert!(!legacy.features[0].1);
        dev.help = "data: samples\nfrequencies: grid";
        assert!(Report::read(&mut dev)?.link.is_none());
        dev.help = "echo: rfdiag sweep settletest";
        assert!(Report::read(&mut dev).is_err());
        Ok(())
    }

    #[test]
    fn disconnect_overrides_activity_and_old_responses_are_discarded() {
        let report = Report::read(&mut Fake {
            host: true,
            help: "",
        })
        .unwrap();
        let mut monitor = Monitor {
            selected: "A".into(),
            status: Some(Status::Online(report)),
            ..Default::default()
        };
        assert_eq!(monitor.indicator(None).1, "Connected");
        assert_eq!(monitor.indicator(Some("Sweeping")).1, "Sweeping");
        monitor.status = Some(Status::Missing);
        assert_eq!(monitor.indicator(Some("Sweeping")).1, "Disconnected");
        monitor.worker = Some(thread::spawn(|| {
            Ok(Check {
                port: "A".into(),
                ports: vec![],
                result: Some(Status::Detected),
            })
        }));
        while !monitor.worker.as_ref().unwrap().is_finished() {
            thread::yield_now();
        }
        monitor.tick(
            &Context::default(),
            &mut "B".to_string(),
            &mut Vec::new(),
            true,
            false,
        );
        assert_eq!(monitor.selected, "B");
        assert!(monitor.status.is_none());
    }

    #[test]
    fn missing_port_is_detected_without_opening_a_device() {
        let mut monitor = Monitor::default();
        let mut port = "absent-nanovna-test-port".to_string();
        let mut ports = Vec::new();
        let ctx = Context::default();
        monitor.tick(&ctx, &mut port, &mut ports, false, false);
        let deadline = Instant::now() + Duration::from_secs(5);
        while monitor.status.is_none() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
            monitor.tick(&ctx, &mut port, &mut ports, false, false);
        }
        assert_eq!(monitor.indicator(None).1, "Disconnected");
    }
}
