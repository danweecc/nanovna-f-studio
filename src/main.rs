#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
mod antenna;
mod bands;
mod calibration;
mod chart;
mod comparison;
mod connection;
mod device;
mod efhw;
mod front_panel;
mod instrument_cal;
mod instrument_files;
mod markers;
mod remote;
mod rtc;
mod screen_tiles;
mod screenshot;
mod settings;
mod spacing;
mod trace_file;
mod vna;
#[cfg(windows)]
mod windows_startup;
use anyhow::{Result, bail, ensure};
use chart::{Chart, GREEN, TRACE_YELLOW, View};
use device::{Link, Point, Usb};
use eframe::egui::{self, *};
use instrument_cal::InstrumentCal;
use num_complex::Complex64 as C;
use settings::{DisplaySettings, PanelSettings, ScaleMode};
use std::{
    io::{BufWriter, Write},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
};

const STUDIO_TITLE: &str = concat!("NanoVNA-F Studio ", env!("CARGO_PKG_VERSION"));

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_title(STUDIO_TITLE)
            .with_icon(
                eframe::icon_data::from_png_bytes(include_bytes!("../assets/studio-256.png"))
                    .expect("valid Studio icon"),
            )
            .with_inner_size([1160., 740.])
            .with_min_inner_size([820., 550.]),
        ..Default::default()
    };
    #[cfg(windows)]
    let options = windows_startup::configure(options);
    let result = eframe::run_native(
        "NanoVNA-F Studio",
        options,
        Box::new(|cc| {
            #[cfg(windows)]
            windows_startup::initialized(cc);
            cc.egui_ctx.set_theme(Theme::Dark);
            cc.egui_ctx.global_style_mut(|style| {
                style.visuals.panel_fill = Color32::from_rgb(24, 31, 38);
                style.visuals.window_fill = Color32::from_rgb(30, 39, 47);
                style.visuals.selection.bg_fill = Color32::from_rgb(28, 100, 84);
                style.visuals.hyperlink_color = GREEN;
                style.spacing.button_padding = vec2(9., 4.);
            });
            let mut app = Studio::new();
            if let Some(saved) = cc
                .storage
                .and_then(|storage| eframe::get_value::<Preferences>(storage, "studio-settings-v1"))
            {
                app.start = saved.start;
                app.stop = saved.stop;
                if !saved.count.trim().is_empty() {
                    app.count = saved.count;
                }
                app.spacing = saved.spacing;
                app.efhw.targets = saved.targets;
                app.wire_length = saved.wire_length;
                app.display = saved.display;
                app.view = saved.view;
                app.vna.options = saved.vna;
                app.both_channels = saved.both_channels;
                app.use_instrument_cal = saved.use_instrument_cal;
                if !saved.port.is_empty() {
                    app.port = saved.port
                }
            }
            if std::env::args().any(|arg| arg == "--demo") {
                app.demo = true;
                app.launch(cc.egui_ctx.clone())?;
            }
            Ok(Box::new(app))
        }),
    );
    #[cfg(windows)]
    if let Err(err) = &result {
        windows_startup::failed(err);
    }
    result
}

struct SweepResult {
    panel: Vec<Point>,
    data: Vec<Point>,
    source: String,
    correction: Option<Arc<InstrumentCal>>,
}
struct Job {
    started: std::time::Instant,
    demo_length: Option<f64>,
    cancel: Arc<AtomicBool>,
    done: Arc<AtomicUsize>,
    total: usize,
    handle: thread::JoinHandle<Result<SweepResult>>,
}
#[derive(serde::Serialize, serde::Deserialize)]
struct Preferences {
    #[serde(default)]
    spacing: spacing::Spacing,
    #[serde(default)]
    targets: efhw::Targets,
    #[serde(default)]
    wire_length: String,
    #[serde(default)]
    vna: vna::Options,
    start: String,
    stop: String,
    count: String,
    port: String,
    view: View,
    display: DisplaySettings,
    both_channels: bool,
    use_instrument_cal: bool,
}
struct Studio {
    marker_manager: markers::Manager,
    front: front_panel::Panel,
    remote: remote::Remote,
    spacing: spacing::Spacing,
    efhw: efhw::Analyzer,
    usb: connection::Monitor,
    files: instrument_files::Browser,
    screens: screenshot::Screens,
    vna: vna::Workspace,
    antenna: antenna::Summary,
    display: DisplaySettings,
    import_job: Option<thread::JoinHandle<Result<PanelSettings>>>,
    instrument_info: String,
    import_grid: bool,
    import_chart: bool,
    import_pins: bool,
    compare_panel: bool,
    panel: Vec<Point>,
    panel_chart: Option<Chart>,
    acquired_demo_length: Option<f64>,
    comparison: comparison::Comparison,
    comparing: bool,
    wire_length: String,
    sequence: u64,
    file_epoch: u64,
    calibration_revision: u64,
    ports: Vec<String>,
    port: String,
    demo: bool,
    allow_decimal: bool,
    both_channels: bool,
    use_instrument_cal: bool,
    correction: Option<Arc<InstrumentCal>>,
    cached_cal: Arc<std::sync::Mutex<Option<Arc<InstrumentCal>>>>,
    start: String,
    stop: String,
    count: String,
    png_result: Option<std::sync::mpsc::Receiver<String>>,
    repeat: bool,
    closing: bool,
    raw: Arc<Vec<Point>>,
    cal: calibration::Calibration,
    job: Option<Job>,
    status: String,
    data: Arc<Vec<Point>>,
    source: String,
    view: View,
    chart: Chart,
    marker: usize,
}
impl Studio {
    fn new() -> Self {
        Self {
            marker_manager: Default::default(),
            front: Default::default(),
            remote: Default::default(),
            spacing: Default::default(),
            efhw: Default::default(),
            usb: Default::default(),
            files: Default::default(),
            screens: Default::default(),
            vna: Default::default(),
            antenna: Default::default(),
            display: Default::default(),
            import_job: None,
            instrument_info: String::new(),
            import_grid: true,
            import_chart: true,
            import_pins: true,
            compare_panel: false,
            panel: vec![],
            panel_chart: None,
            acquired_demo_length: None,
            comparison: Default::default(),
            comparing: false,
            wire_length: String::new(),
            sequence: 0,
            file_epoch: 0,
            calibration_revision: 0,
            ports: vec![],
            port: String::new(),
            demo: false,
            allow_decimal: false,
            both_channels: false,
            use_instrument_cal: true,
            correction: None,
            cached_cal: Default::default(),
            start: "1".into(),
            stop: "30".into(),
            count: "1001".into(),
            raw: Arc::default(),
            png_result: None,
            repeat: false,
            closing: false,
            cal: Default::default(),
            job: None,
            status: "Ready".into(),
            data: Arc::default(),
            source: String::new(),
            view: View::Swr,
            chart: Chart::default(),
            marker: 0,
        }
    }
    fn usb_activity(&self) -> Option<&'static str> {
        if self.usb.syncing() {
            Some("Syncing clock")
        } else if self.marker_manager.transfer.is_some() {
            Some("Marker set transfer")
        } else if self.screens.busy() {
            Some("Capturing LCD")
        } else if self.files.busy() {
            Some("Instrument files")
        } else if self.job.is_some() {
            Some(
                if self
                    .job
                    .as_ref()
                    .is_some_and(|job| job.cancel.load(Ordering::Relaxed))
                {
                    "Stopping…"
                } else {
                    "Sweeping"
                },
            )
        } else if self.import_job.is_some() {
            Some("Reading settings")
        } else {
            None
        }
    }
    fn limits(&self) -> device::Limits {
        if self.demo {
            device::Limits::LEGACY
        } else {
            self.usb.limits(&self.port)
        }
    }
    fn hf_sweep(&mut self) {
        self.start = "1".into();
        self.stop = "30".into();
        self.spacing = spacing::Spacing::ten_khz();
    }
    fn launch(&mut self, ctx: Context) -> Result<()> {
        let g = self
            .spacing
            .grid(&self.start, &self.stop, &self.count, self.limits())?;
        let demo = self.demo;
        let vna_demo = self.vna.options.active;
        let demo_length = if demo && (self.comparing || self.efhw.active) {
            let length: f64 = self
                .wire_length
                .trim()
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter the demo wire length in metres"))?;
            ensure!(
                length.is_finite() && length > 0.,
                "Enter a positive demo wire length"
            );
            Some(length)
        } else {
            None
        };
        let repeat = self.repeat;
        let port = self.port.trim().to_owned();
        let legacy = self.allow_decimal;
        let compare_panel = self.compare_panel;
        let reflection = !self.both_channels && !self.vna.options.active;
        let use_cal = self.use_instrument_cal;
        let cache = self.cached_cal.clone();
        ensure!(demo || !port.is_empty(), "Select a USB serial port");
        let done = Arc::new(AtomicUsize::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let count = done.clone();
        let flag = cancel.clone();
        let access = self.usb.access.clone();
        let handle = thread::spawn(move || {
            let progress = |n| {
                count.store(n, Ordering::Relaxed);
                !flag.load(Ordering::Relaxed)
            };
            let result = (|| {
                if demo {
                    if repeat {
                        std::thread::sleep(std::time::Duration::from_millis(150));
                    }
                    let mut data = Vec::new();
                    data.try_reserve_exact(g.count)?;
                    for i in 0..g.count {
                        if i % 512 == 0 && !progress(i) {
                            bail!("Cancelled")
                        }
                        let hz = g.hz(i);
                        let t = (hz - g.start) as f64 / (g.stop - g.start) as f64;
                        let z = if let Some(length) = demo_length {
                            // Idealized harmonic dips for exercising the comparison workflow.
                            let fundamental = 142_500_000. / length;
                            let harmonic = (hz as f64 / fundamental).round().max(1.);
                            C::new(1.15, 65. * (hz as f64 / (harmonic * fundamental) - 1.))
                        } else {
                            C::new(1.15, 7. * (t - 0.46))
                        };
                        let gamma = (z - 1.) / (z + 1.);
                        data.push(Point {
                            hz,
                            s11: gamma,
                            s21: if vna_demo {
                                0.94 / C::new(1., 10. * (t - 0.5))
                            } else {
                                C::from_polar(0.94 / (1. + 4. * t * t), -6. * t)
                            },
                        });
                    }
                    return Ok(SweepResult {
                        panel: vec![],
                        data,
                        correction: None,
                        source: if demo_length.is_some() {
                            "Demo · simulated wire"
                        } else {
                            "Demo · simulated receiver"
                        }
                        .into(),
                    });
                }
                let _guard = access
                    .lock()
                    .map_err(|_| anyhow::anyhow!("USB access interrupted"))?;
                if flag.load(Ordering::Relaxed) {
                    bail!("Cancelled")
                }
                let mut dev = Usb::open(&port)?;
                let link = Link::detect(&mut dev)?.for_sweep(&mut dev, reflection)?;
                ensure!(
                    !link.is_decimal() || legacy,
                    "Segmented acquisition detected. Enable compatibility acquisition to allow changes to the instrument grid and active calibration."
                );
                let one_port = reflection && link.supports_reflection();
                let label = if one_port && link == Link::PointReadS11 {
                    "USB batches · IEEE float32"
                } else if link.point_reads() {
                    "PC point sweep · IEEE float32"
                } else if link == Link::Exact {
                    "USB batches · IEEE float32"
                } else {
                    "segmented decimal"
                };
                let measure = |dev: &mut dyn device::Console| -> Result<SweepResult> {
                    let panel = if compare_panel {
                        device::front_panel_trace(dev)?
                            .into_iter()
                            .filter(|p| (g.start..=g.stop).contains(&p.hz))
                            .collect()
                    } else {
                        vec![]
                    };
                    let correction = if use_cal {
                        let mut saved = cache
                            .lock()
                            .map_err(|_| anyhow::anyhow!("Calibration cache unavailable"))?;
                        if let Some(active) = InstrumentCal::read(dev, &port)? {
                            *saved = Some(Arc::new(active));
                        } else if saved.as_ref().is_some_and(|cal| cal.port != port) {
                            *saved = None;
                        }
                        saved.as_ref().filter(|cal| cal.covers(g)).cloned()
                    } else {
                        None
                    };
                    let data = device::acquire(dev, g, link, one_port, progress)?;
                    Ok(SweepResult {
                        panel,
                        data,
                        source: format!(
                            "{port} · {label} · {}",
                            if one_port { "S11" } else { "S11/S21" }
                        ),
                        correction,
                    })
                };
                if link == Link::Decimal {
                    measure(&mut dev)
                } else {
                    device::with_panel_paused(&mut dev, measure)
                }
            })();
            ctx.request_repaint();
            result
        });
        self.job = Some(Job {
            started: std::time::Instant::now(),
            demo_length,
            done,
            cancel,
            total: g.count,
            handle,
        });
        self.status = "Acquiring sweep".into();
        Ok(())
    }
    fn open_trace(&mut self, name: &str, points: Vec<Point>) {
        // Saved samples already include any correction applied at acquisition.
        self.cal = Default::default();
        self.correction = None;
        self.panel.clear();
        self.calibration_revision += 1;
        self.sequence += 1;
        self.file_epoch += 1;
        self.acquired_demo_length = None;
        self.source = format!("File · {name}");
        self.start = format!("{:.6}", points[0].hz as f64 / 1e6);
        self.stop = format!("{:.6}", points.last().unwrap().hz as f64 / 1e6);
        self.count = points.len().to_string();
        self.spacing.fixed = false;
        self.vna.options.active = false;
        self.efhw.active = false;
        self.comparing = false;
        self.repeat = false;
        self.view = if !points[0].s11.is_finite() {
            View::S21
        } else if !points[0].s21.is_finite() || !matches!(self.view, View::Phase | View::S21) {
            View::Swr
        } else {
            self.view
        };
        self.raw = Arc::new(points);
        self.marker = 0;
        self.rebuild();
        self.status = format!("Viewing {name} · {} points", self.data.len());
    }

    fn rebuild(&mut self) {
        self.remote.changed();
        self.data = if self.cal.enabled {
            Arc::new(self.cal.apply(&self.raw))
        } else if let Some(cal) = &self.correction {
            Arc::new(self.raw.iter().map(|&p| cal.correct(p)).collect())
        } else {
            self.raw.clone()
        };
        self.display.find_markers(&self.data);
        self.efhw.analyze(&self.data);
        self.antenna = antenna::Summary::analyze(&self.data);
        self.vna.rebuild(&self.data);
        self.update_chart();
    }
    fn update_chart(&mut self) {
        self.chart = Chart::prepare(&self.data, self.view);
        self.panel_chart = (!self.panel.is_empty()
            && matches!(self.view, View::Swr | View::Smith | View::S11))
        .then(|| Chart::prepare(&self.panel, self.view));
    }
    fn calibration_ui(&mut self, ui: &mut Ui) {
        ui.collapsing("Desktop calibration", |ui| {
            ui.small("Sweep each standard, then capture its trace.");
            let mut update = false;
            ui.horizontal_wrapped(|ui| {
                for (i, name) in ["Open", "Short", "Load", "Thru"].iter().enumerate() {
                    let label = if self.cal.standards[i].is_some() {
                        format!("{name} ✓")
                    } else {
                        name.to_string()
                    };
                    if ui
                        .add_enabled(
                            self.raw.first().is_some_and(|p| {
                                if i == 3 {
                                    p.s21.is_finite()
                                } else {
                                    p.s11.is_finite()
                                }
                            }),
                            Button::new(label),
                        )
                        .clicked()
                    {
                        self.cal.capture(i, &self.raw);
                        update = true;
                    }
                }
            });
            let ready = self.cal.reflection_ready() || self.cal.standards[3].is_some();
            update |= ui
                .add_enabled(
                    ready,
                    Checkbox::new(&mut self.cal.enabled, "Apply calibration"),
                )
                .changed();
            if ui.small_button("Clear standards").clicked() {
                self.cal = Default::default();
                update = true
            }
            if update {
                self.calibration_revision += 1;
                self.rebuild()
            }
        });
    }
    fn export(&self, path: &Path) -> Result<()> {
        let mut w = BufWriter::new(std::fs::File::create(path)?);
        let points = if self.vna.options.active {
            self.vna.points(&self.data)
        } else {
            &self.data
        };
        if points.first().is_some_and(|p| !p.s11.is_finite()) {
            writeln!(w, "Hz,S21_real,S21_imag")?;
            for p in points {
                writeln!(w, "{},{},{}", p.hz, p.s21.re, p.s21.im)?;
            }
            w.flush()?;
            return Ok(());
        }
        writeln!(w, "frequency_hz,s11_real,s11_imag,s21_real,s21_imag")?;
        for p in points {
            if p.s21.re.is_nan() && p.s21.im.is_nan() {
                writeln!(w, "{},{},{},,", p.hz, p.s11.re, p.s11.im)?;
            } else {
                writeln!(
                    w,
                    "{},{},{},{},{}",
                    p.hz, p.s11.re, p.s11.im, p.s21.re, p.s21.im
                )?;
            }
        }
        w.flush()?;
        Ok(())
    }
    fn import_controls(&mut self, ui: &mut Ui) {
        ui.collapsing("Import options", |ui| {
            ui.checkbox(&mut self.import_grid, "Sweep range and points");
            ui.checkbox(&mut self.import_chart, "Trace and SWR scale");
            ui.checkbox(&mut self.import_pins, "Replace desktop markers");
            if ui
                .small_button("Use front-panel range and points")
                .clicked()
            {
                self.import_grid = true;
                self.import_chart = false;
                self.import_pins = false;
                self.compare_panel = true;
                self.start_import(ui);
            }
        });
        if ui
            .add_enabled(
                !self.port.trim().is_empty()
                    && (self.import_grid || self.import_chart || self.import_pins),
                Button::new("Read instrument settings"),
            )
            .clicked()
        {
            self.start_import(ui);
        }
        if !self.instrument_info.is_empty() {
            ui.small(format!("At import · {}", self.instrument_info));
        }
    }
    fn start_import(&mut self, ui: &mut Ui) {
        let port = self.port.trim().to_owned();
        let ctx = ui.ctx().clone();
        let access = self.usb.access.clone();
        self.import_job = Some(thread::spawn(move || {
            let _guard = access
                .lock()
                .map_err(|_| anyhow::anyhow!("USB access interrupted"))?;
            let result = Usb::open(&port).and_then(|mut dev| PanelSettings::read(&mut dev));
            ctx.request_repaint();
            result
        }));
        self.status = "Reading instrument settings…".into();
    }
    fn apply_import(&mut self, p: PanelSettings) {
        let mut imported = Vec::new();
        if self.import_grid {
            self.start = format!("{:.6}", p.grid.start as f64 / 1e6);
            self.stop = format!("{:.6}", p.grid.stop as f64 / 1e6);
            self.count = p.grid.count.to_string();
            self.spacing.fixed = false;
            imported.push("sweep grid");
        }
        if self.import_chart {
            if let Some(view) = p.view {
                self.view = view;
                self.both_channels = matches!(view, View::S21 | View::Phase);
                imported.push("trace");
            }
            if let Some(scale) = p.scale {
                self.display.scale = scale;
                imported.push("SWR scale");
            }
        }
        if self.import_pins
            && let Some(pins) = p.pins
        {
            self.display.pins = pins;
            imported.push("markers");
        }
        self.instrument_info = format!(
            "{}  ·  {}{}",
            self.port,
            p.version,
            match p.state {
                Some(true) => "  ·  Running",
                Some(false) => "  ·  Paused",
                None => "",
            }
        );
        self.status = if imported.is_empty() {
            "Selected settings unavailable on this firmware".into()
        } else {
            format!("Imported {}", imported.join(", "))
        };
        self.update_chart();
    }
    fn display_controls(&mut self, ui: &mut Ui) {
        egui::ComboBox::from_id_salt("trace-interpolation")
            .selected_text(if self.display.sinc {
                "Line · Sinc"
            } else {
                "Line · Linear"
            })
            .width(95.)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.display.sinc, false, "Linear");
                ui.selectable_value(&mut self.display.sinc, true, "Sinc");
            })
            .response
            .on_hover_text("Display interpolation between measured sweep points");

        let menu = egui::containers::menu::MenuConfig::new()
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside);
        if self.comparing || (!self.vna.options.active && self.view == View::Swr) {
            let scale = self.display.scale;
            let label = if scale.mode == ScaleMode::Auto {
                "SWR scale · Auto".into()
            } else {
                format!("SWR scale · {}–{}", scale.low, scale.high)
            };
            egui::containers::menu::MenuButton::new(label)
                .config(menu.clone())
                .ui(ui, |ui| {
                    ui.set_min_width(205.);
                    self.display.scale.controls(ui);
                });
        }
        self.display.bands.toggles(ui);
        egui::containers::menu::MenuButton::new("Edit bands…")
            .config(menu.clone())
            .ui(ui, |ui| self.display.bands.controls(ui));
    }
    fn controls(&mut self, ui: &mut Ui) {
        ui.add_space(16.);
        ui.label("Source");
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.demo, false, "Instrument");
            if ui.selectable_value(&mut self.demo, true, "Demo").clicked()
                && self.efhw.active
                && self.wire_length.is_empty()
            {
                self.wire_length = "20".into();
            }
        });
        if !self.demo {
            ui.add_space(10.);
            ui.horizontal(|ui| {
                ui.label("Serial port");
                if ui.small_button("Refresh").clicked() {
                    self.usb.refresh();
                }
            });
            ComboBox::from_id_salt("port")
                .selected_text(if self.port.is_empty() {
                    "Select a port"
                } else {
                    &self.port
                })
                .show_ui(ui, |ui| {
                    for p in &self.ports {
                        ui.selectable_value(&mut self.port, p.clone(), p);
                    }
                });
            ui.horizontal(|ui| {
                ui.add(
                    TextEdit::singleline(&mut self.port)
                        .desired_width(110.)
                        .hint_text("COM or /dev/cu…"),
                );
                if ui
                    .add_enabled(!self.port.trim().is_empty(), Button::new("Check USB"))
                    .clicked()
                {
                    self.usb.check();
                }
            });
            ui.checkbox(
                &mut self.use_instrument_cal,
                "Use instrument S11 calibration",
            );
            if self.use_instrument_cal
                && ui
                    .small_button("Reload S11 calibration on next scan")
                    .clicked()
                && let Ok(mut cache) = self.cached_cal.lock()
            {
                *cache = None
            }
            ui.checkbox(&mut self.compare_panel,"Overlay front-panel S11").on_hover_text("Capture the instrument trace before changing its grid. Only overlapping measured frequencies are shown.");
            self.import_controls(ui);
            if self.vna.options.active {
                ui.label("VNA · S11 and S21");
            } else {
                ui.checkbox(&mut self.both_channels, "Also measure S21 (slower)")
                        .on_hover_text("Enable for transmission and Thru calibration. Older hostscan firmware always reads both channels.");
            }
            ui.checkbox(&mut self.allow_decimal, "Segmented USB compatibility");
            if self.allow_decimal {
                ui.small("Only used without hostscan. This fallback changes the instrument grid and clears active calibration. USB readings use six decimal places.");
            }
        }
        ui.separator();
        ui.columns(2, |cols| {
            cols[0].label("Start · MHz");
            cols[0].text_edit_singleline(&mut self.start);
            cols[1].label("Stop · MHz");
            cols[1].text_edit_singleline(&mut self.stop);
        });
        let limits = self.limits();
        ui.collapsing("Centre and span", |ui| {
            if let (Ok(start), Ok(stop)) = (self.start.parse::<f64>(), self.stop.parse::<f64>()) {
                let mut centre = (start + stop) * 0.5;
                let mut span = stop - start;
                ui.horizontal_wrapped(|ui| {
                    ui.label("Centre");
                    let c = ui
                        .add(
                            DragValue::new(&mut centre)
                                .speed(0.01)
                                .max_decimals(6)
                                .suffix(" MHz"),
                        )
                        .changed();
                    ui.label("Span");
                    let w = ui
                        .add(
                            DragValue::new(&mut span)
                                .speed(0.01)
                                .max_decimals(6)
                                .suffix(" MHz"),
                        )
                        .changed();
                    if c || w {
                        let lo = centre - span / 2.;
                        let hi = centre + span / 2.;
                        if limits.mhz().contains(&lo)
                            && limits.mhz().contains(&hi)
                            && span >= 0.000001
                        {
                            self.start = format!("{lo:.6}");
                            self.stop = format!("{hi:.6}");
                        }
                    }
                });
            }
            if ui.button(format!("Max range · {limits}")).clicked() {
                self.start = limits.mhz().start().to_string();
                self.stop = limits.mhz().end().to_string();
            }
        });
        self.spacing
            .controls(ui, &self.start, &self.stop, &mut self.count, limits);
    }
    fn stop_sweep(&mut self) {
        if let Some(job) = &self.job {
            self.repeat = false;
            job.cancel.store(true, Ordering::Relaxed);
            self.status = "Stopping after the current command…".into();
        }
    }

    fn sweep_controls(&mut self, ui: &mut Ui) {
        let stopping = self
            .job
            .as_ref()
            .is_some_and(|job| job.cancel.load(Ordering::Relaxed));
        ui.horizontal(|ui| {
            ui.add_enabled(!stopping, Checkbox::new(&mut self.repeat, "Repeat sweep"))
                .on_hover_text("Uncheck to finish after this pass.");
            if let Some(job) = &self.job {
                let fraction = job.done.load(Ordering::Relaxed) as f32 / job.total as f32;
                ui.add(
                    ProgressBar::new(fraction)
                        .desired_width(ui.available_width())
                        .show_percentage(),
                );
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(100));
            }
        });
        if self.job.is_some() {
            let label = if stopping {
                "Stopping…"
            } else {
                "Stop sweep"
            };
            let button = Button::new(RichText::new(label).strong().color(Color32::BLACK))
                .fill(Color32::from_rgb(255, 138, 115))
                .min_size(vec2(ui.available_width(), 36.));
            if ui
                .add_enabled(!stopping, button)
                .on_hover_text("Stop this pass and turn off repeat (Esc)")
                .clicked()
            {
                self.stop_sweep();
            }
            return;
        }
        if ui
            .add_sized(
                [ui.available_width(), 36.],
                Button::new(RichText::new("Run sweep").strong().color(Color32::BLACK)).fill(GREEN),
            )
            .clicked()
            && let Err(e) = self.launch(ui.ctx().clone())
        {
            self.status = format!("{e:#}")
        }
    }
}
impl eframe::App for Studio {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(
            storage,
            "studio-settings-v1",
            &Preferences {
                spacing: self.spacing.clone(),
                targets: self.efhw.targets.clone(),
                wire_length: self.wire_length.clone(),
                vna: self.vna.options.clone(),
                start: self.start.clone(),
                stop: self.stop.clone(),
                count: self.count.clone(),
                port: self.port.clone(),
                view: self.view,
                display: self.display.clone(),
                both_channels: self.both_channels,
                use_instrument_cal: self.use_instrument_cal,
            },
        );
    }
    fn logic(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        if self.import_job.as_ref().is_some_and(|j| j.is_finished()) {
            match self.import_job.take().unwrap().join() {
                Ok(Ok(p)) => self.apply_import(p),
                Ok(Err(e)) => self.status = format!("Import failed · {e:#}"),
                Err(_) => self.status = "Settings worker stopped".into(),
            }
        }
        if self.import_job.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(120));
        }
        if self.job.as_ref().is_some_and(|j| j.handle.is_finished()) {
            let job = self.job.take().unwrap();
            match job.handle.join() {
                Ok(Ok(SweepResult {
                    data,
                    source,
                    correction,
                    panel,
                })) => {
                    if self.correction != correction {
                        self.calibration_revision += 1;
                    }
                    self.correction = correction;
                    if source != self.source
                        || data.len() != self.raw.len()
                        || data.first().map(|p| p.hz) != self.raw.first().map(|p| p.hz)
                        || data.last().map(|p| p.hz) != self.raw.last().map(|p| p.hz)
                    {
                        self.cal = Default::default();
                        self.calibration_revision += 1;
                    }
                    self.acquired_demo_length = job.demo_length;
                    self.sequence += 1;
                    if data.first().is_some_and(|p| p.s21.re.is_nan())
                        && matches!(self.view, View::S21 | View::Phase)
                    {
                        self.view = View::Swr;
                    }
                    let tracked = self.display.marker_at_sample(
                        &self.data,
                        self.marker,
                        self.marker_manager.selected_id,
                    );
                    self.panel = panel;
                    self.raw = Arc::new(data);
                    self.source = source;
                    self.marker = self.marker.min(self.raw.len() - 1);
                    self.rebuild();
                    if let Some(pin) = self
                        .display
                        .pins
                        .iter()
                        .find(|p| Some(p.id) == tracked && !p.disabled)
                        && let Some(index) = settings::nearest(&self.data, pin.hz)
                    {
                        self.marker = index;
                    }
                    self.status = format!(
                        "Sweep complete in {:.1} s",
                        job.started.elapsed().as_secs_f64()
                    );
                    if self.repeat
                        && !self.closing
                        && !job.cancel.load(Ordering::Relaxed)
                        && let Err(e) = self.launch(ctx.clone())
                    {
                        self.status = format!("{e:#}")
                    }
                }
                Ok(Err(e)) => {
                    self.repeat = false;
                    self.status = format!("{e:#}");
                }
                Err(_) => {
                    self.repeat = false;
                    self.status = "Acquisition worker stopped".into();
                }
            }
        }
        if let Some(job) = &self.job {
            ctx.request_repaint_after(std::time::Duration::from_millis(120));
            if ctx.input(|i| i.viewport().close_requested()) {
                self.closing = true;
                job.cancel.store(true, Ordering::Relaxed);
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                self.status = "Finishing the current command before closing".into();
            }
        } else if self.closing {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        if let Some(message) = self.png_result.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.status = message;
            self.png_result = None;
        }
        self.poll_marker_transfer();
        if self.marker_manager.transfer.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        self.front
            .tick(ctx, self.port.trim(), self.demo || self.usb.disconnected());
        let busy = self.usb_activity().is_some();
        self.usb
            .tick(ctx, &mut self.port, &mut self.ports, self.demo, busy);
        self.web_requests(ctx);
    }
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        #[cfg(windows)]
        windows_startup::first_ui();
        if self.job.is_some() && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.stop_sweep();
        }
        self.panel_window(ui.ctx());
        self.marker_window(ui.ctx());
        if let Some((name, points)) = self.files.show(
            ui.ctx(),
            self.port.trim(),
            !self.demo && self.job.is_none() && self.import_job.is_none() && !self.screens.busy(),
            self.usb.access.clone(),
        ) {
            self.open_trace(&name, points);
        }
        let can_capture = !self.usb.syncing()
            && !self.demo
            && !self.port.trim().is_empty()
            && self.job.is_none()
            && self.import_job.is_none()
            && !self.files.busy();
        self.screens.show(
            ui.ctx(),
            self.port.trim(),
            can_capture,
            self.usb.access.clone(),
        );
        let activity = self.usb_activity();
        let mut png_path = None;
        let mut chart_rect = None;
        let single_chart = !self.vna.options.active && !self.comparing;
        let can_export = !self.data.is_empty() && self.png_result.is_none();
        let png_destination = || {
            rfd::FileDialog::new()
                .add_filter("PNG image", &["png"])
                .set_file_name("sweep.png")
                .save_file()
                .map(|p| p.with_extension("png"))
        };
        ui.spacing_mut().item_spacing = vec2(10., 8.);
        egui::Panel::top("header").show(ui, |ui| {
            ui.add_space(6.);
            ui.horizontal(|ui| {
                ui.heading(STUDIO_TITLE);
                self.usb.header(ui, self.demo, activity);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.menu_button("Files", |ui| {
                        if ui.add_enabled(!self.screens.busy(), Button::new("Open instrument screenshot…"))
                            .on_hover_text("Choose a PNG from the SCREEN folder on the mounted bootloader drive")
                            .clicked() {
                            ui.close();
                            self.screens.open_png(ui.ctx());
                        }
                        if ui
                            .add_enabled(
                                activity.is_none() && !self.demo && !self.port.trim().is_empty(),
                                Button::new("Instrument traces…"),
                            )
                            .clicked()
                        {
                            ui.close();
                            self.files.open(self.port.trim(), self.usb.access.clone());
                        }
                        if single_chart && ui.add_enabled(can_export, Button::new("Save workspace PNG…")).clicked() {
                            ui.close();
                            png_path = png_destination().map(|p| (p,false));
                        }
                        ui.separator();
                        if ui
                            .add_enabled(
                                activity.is_none(),
                                Button::new("Open saved trace…"),
                            )
                            .clicked()
                        {
                            ui.close();
                            if let Some(path) = rfd::FileDialog::new()
                                .add_filter("Studio or instrument traces", &["csv","s1p","CSV","S1P"])
                                .pick_file()
                            {
                                match trace_file::load(&path) {
                                    Ok(points) => self.open_trace(&path.file_name().unwrap_or_default().to_string_lossy(),points),
                                    Err(e) => self.status = format!("Open failed · {e:#}"),
                                }
                            }
                        }
                        if ui
                            .add_enabled(
                                self.data.first().is_some_and(|p|p.s11.is_finite()),
                                Button::new("Export S11 Touchstone…"),
                            )
                            .clicked()
                        {
                            ui.close();
                            if let Some(path) = rfd::FileDialog::new()
                                .add_filter("Touchstone S11", &["s1p"])
                                .set_file_name("sweep.s1p")
                                .save_file()
                            {
                                self.status = match trace_file::save_s1p(&path, &self.data) {
                                    Ok(()) => format!("Saved {}", path.display()),
                                    Err(e) => format!("Export failed · {e:#}"),
                                };
                            }
                        }
                    });
                    if ui
                        .add_enabled(
                            can_export,
                            Button::new(if single_chart { "Save chart PNG…" } else { "Save workspace PNG…" }),
                        ).on_hover_text(if single_chart { "Save the displayed plot with its axes, traces and markers" } else { "Save the displayed measurement workspace" })
                        .clicked()
                    {
                        png_path = png_destination().map(|p| (p,single_chart));
                    }
                    if ui.add_enabled(can_capture && !self.screens.busy() && !self.files.busy(), Button::new("Capture LCD"))
                        .on_hover_text("Read the instrument screen over USB and preview it before saving")
                        .on_disabled_hover_text("Select an instrument port and finish any active USB operation first")
                        .clicked() {
                        self.screens.start(self.port.trim(), self.usb.access.clone());
                        ui.ctx().request_repaint();
                    }
                    if ui
                        .add_enabled(
                            !self.data.is_empty(),
                            Button::new(if self.comparing {
                                "Export latest sweep CSV"
                            } else {
                                "Export CSV"
                            }),
                        )
                        .clicked()
                        && let Some(p) = rfd::FileDialog::new()
                            .add_filter("CSV", &["csv"])
                            .set_file_name("sweep.csv")
                            .save_file()
                    {
                        self.status = match self.export(&p) {
                            Ok(()) => format!("Saved {}", p.display()),
                            Err(e) => format!("Export failed · {e}"),
                        };
                    }
                });
            });
            ui.add_space(5.);
        });
        egui::Panel::left("controls")
            .default_size(270.)
            .resizable(true)
            .show(ui, |ui| {
                let controls_enabled = self.import_job.is_none()
                    && !self.files.busy()
                    && !self.screens.busy()
                    && !self.usb.syncing();
                let scroll_height = (ui.available_height() - 92.).max(0.);
                ScrollArea::vertical()
                    .max_height(scroll_height)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.add_space(10.);
                        self.remote.controls(ui);
                        if ui.button("Instrument front panel…").clicked() {
                            self.front.open = true;
                        }
                        ui.heading("Acquisition");
                        ui.horizontal_wrapped(|ui| {
                            if ui.button("Manage markers…").clicked() {
                                self.marker_manager.open = true;
                            }
                            let mut visible = !self.display.hide_markers;
                            if ui.checkbox(&mut visible, "Show markers").changed() {
                                self.display.hide_markers = !visible;
                            }
                        });
                        ui.add_enabled_ui(controls_enabled && self.job.is_none(), |ui| {
                            self.controls(ui)
                        });
                        ui.separator();
                        ui.add_enabled_ui(self.job.is_none(), |ui| self.calibration_ui(ui));
                        ui.label(&self.status);
                    });
                ui.separator();
                ui.add_enabled_ui(controls_enabled, |ui| self.sweep_controls(ui));
            });
        let marker_rect = self.marker_dock(ui);
        let measurement = CentralPanel::default().show(ui, |ui| {
            ui.add_space(8.);
            ui.horizontal_wrapped(|ui| {
                if ui
                    .selectable_label(
                        !self.comparing && !self.vna.options.active && !self.efhw.active,
                        "Antenna",
                    )
                    .clicked()
                {
                    self.comparing = false;
                    self.efhw.active = false;
                    self.vna.options.active = false;
                }
                if ui
                    .selectable_label(self.vna.options.active, "VNA")
                    .clicked()
                {
                    self.comparing = false;
                    self.efhw.active = false;
                    self.vna.options.active = true;
                }
                let transmission_only = self.data.first().is_some_and(|p| !p.s11.is_finite());
                if !transmission_only
                    && ui
                        .selectable_label(self.efhw.active, "EFHW")
                        .on_hover_text("End-fed half-wave antenna analyzer")
                        .clicked()
                {
                    self.efhw.active = true;
                    self.comparing = false;
                    self.vna.options.active = false;
                    if self.demo && self.wire_length.is_empty() {
                        self.wire_length = "20".into();
                    }
                    self.view = View::Swr;
                    self.update_chart();
                }
                if !transmission_only
                    && ui
                        .selectable_label(self.comparing, "Wire comparison")
                        .clicked()
                {
                    self.efhw.active = false;
                    self.comparing = true;
                    self.vna.options.active = false;
                }
                ui.separator();
                if !self.vna.options.active && !self.comparing {
                    for view in View::ALL {
                        if transmission_only && !matches!(view, View::S21 | View::Phase) {
                            continue;
                        }
                        if self.efhw.active && matches!(view, View::S21 | View::Phase) {
                            continue;
                        }
                        if self.data.first().is_some_and(|p| p.s21.re.is_nan())
                            && matches!(view, View::S21 | View::Phase)
                        {
                            continue;
                        }
                        if ui
                            .selectable_value(&mut self.view, view, view.title())
                            .changed()
                        {
                            self.update_chart()
                        }
                    }
                    ui.separator();
                }
                self.display_controls(ui);
                if !self.data.is_empty() {
                    ui.label(format!(
                        "{} points  ·  {}  ·  {}",
                        self.data.len(),
                        self.source,
                        if self.cal.enabled {
                            "desktop cal"
                        } else if self.correction.is_some() {
                            "instrument S11 cal"
                        } else if self.source.starts_with("File · ") {
                            "from file"
                        } else {
                            "raw"
                        }
                    ));
                }
            });
            if self.efhw.active {
                ui.horizontal_wrapped(|ui| {
                    ui.strong("EFHW antenna analyzer");
                    if ui
                        .add_enabled(activity.is_none(), Button::new("Set 1–30 MHz · 10 kHz"))
                        .on_hover_text("Set up 2,901 points for the next sweep")
                        .clicked()
                    {
                        self.hf_sweep();
                    }
                    if ui.button("Compare wire changes").clicked() {
                        self.comparing = true;
                        self.efhw.active = false;
                    }
                });
                if self.source == "Demo · simulated receiver" {
                    ui.label("Run an EFHW demo sweep to simulate the wire harmonics.");
                }
                self.efhw.show(
                    ui,
                    &self.data,
                    &mut self.marker,
                    &mut self.wire_length,
                    self.acquired_demo_length,
                );
            }
            if self.vna.options.active {
                self.vna.show(
                    ui,
                    &self.data,
                    &mut self.marker,
                    &mut self.display,
                    self.marker_manager.selected_id,
                );
                return;
            }
            if self.comparing {
                self.comparison.show(
                    ui,
                    &comparison::CaptureInput {
                        points: &self.data,
                        source: &self.source,
                        sequence: self.sequence,
                        calibration: self.calibration_revision,
                        demo_length: self.acquired_demo_length,
                        idle: self.job.is_none(),
                    },
                    &mut self.wire_length,
                    &mut self.display,
                );
                return;
            }
            if self.panel_chart.is_some() {
                ui.horizontal(|ui| {
                    ui.colored_label(TRACE_YELLOW, "USB sweep");
                    ui.colored_label(
                        comparison::AMBER,
                        format!("Front panel · {} points", self.panel.len()),
                    );
                });
            }
            ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                let mut probe_gap = Rect::NOTHING;
                if let Some(&p) = self.data.get(self.marker) {
                    let z = 50. * (1. + p.s11) / (1. - p.s11);
                    ui.horizontal_wrapped(|ui| {
                        let id = self.display.marker_at_sample(
                            &self.data,
                            self.marker,
                            self.marker_manager.selected_id,
                        );
                        let ink = id
                            .map(chart::marker_color)
                            .unwrap_or_else(|| chart::cursor_text(ui));
                        let name = id.map_or_else(|| "Free".to_owned(), |id| format!("M{id}"));
                        ui.label(
                            RichText::new(format!("{name:<4}"))
                                .monospace()
                                .strong()
                                .color(ink),
                        );
                        ui.label(
                            RichText::new(format!("{:>11.6} MHz", p.hz as f64 / 1e6))
                                .monospace()
                                .color(ink),
                        );
                        let mut last = ui.label(
                            RichText::new(if !p.s11.is_finite() {
                                format!(
                                    "S21 {:>7.2} dB  {:>6.1}°",
                                    View::S21.value(p),
                                    View::Phase.value(p)
                                )
                            } else if self.view == View::Swr {
                                format!("SWR {:>9}", chart::compact_swr(p))
                            } else {
                                format!(
                                    "SWR {:>6}   ·   Z {:>8.2} {:+8.2}j Ω",
                                    chart::swr_label(p),
                                    z.re,
                                    z.im
                                )
                            })
                            .monospace()
                            .color(ink),
                        );
                        if self.view != View::Swr && p.s11.is_finite() && p.s21.is_finite() {
                            last = ui.label(
                                RichText::new(format!(
                                    "S21 {:>7.2} dB  {:>6.1}°",
                                    View::S21.value(p),
                                    View::Phase.value(p)
                                ))
                                .monospace()
                                .color(ink),
                            );
                        }
                        let left = ui.available_rect_before_wrap().left();
                        let width = if self.efhw.active {
                            ui.available_size_before_wrap().x
                        } else {
                            self.antenna.show(ui, &self.data, &mut self.marker)
                        };
                        probe_gap = Rect::from_min_size(
                            pos2(left, last.rect.top()),
                            vec2(width, last.rect.height()),
                        );
                    });
                }
                let plot = ui
                    .with_layout(Layout::top_down(Align::Min), |ui| {
                        if self.data.is_empty() {
                            self.chart.frequency_range = self
                                .spacing
                                .grid(&self.start, &self.stop, &self.count, self.limits())
                                .ok()
                                .map(|g| (g.start, g.stop));
                        }
                        self.chart.draw(
                            ui,
                            self.view,
                            &self.data,
                            &mut self.marker,
                            (
                                self.panel_chart.as_ref(),
                                TRACE_YELLOW,
                                Id::unique("measurement viewport").with(self.file_epoch),
                            ),
                            &mut self.display,
                        )
                    })
                    .inner;
                chart_rect = Some(plot.0);
                if let Some(probe) = plot.1 {
                    probe.paint_footer(ui, probe_gap, self.view);
                }
            });
        });
        if let Some((path, chart_only)) = png_path {
            let rect = if chart_only {
                let Some(rect) = chart_rect else {
                    self.status = "No chart available to save".into();
                    return;
                };
                rect
            } else {
                marker_rect.map_or(measurement.response.rect, |r| {
                    r.union(measurement.response.rect)
                })
            };
            let scale = ui.ctx().pixels_per_point();
            let ctx = ui.ctx().clone();
            let (tx, rx) = std::sync::mpsc::channel();
            self.png_result = Some(rx);
            ui.ctx().request_screenshot(move |screen| {
                let bounds = Rect::from_min_size(
                    Pos2::ZERO,
                    vec2(screen.width() as f32, screen.height() as f32),
                );
                let pixels = Rect::from_min_max(
                    (rect.min.to_vec2() * scale).to_pos2(),
                    (rect.max.to_vec2() * scale).to_pos2(),
                )
                .intersect(bounds);
                let result = (|| -> Result<()> {
                    ensure!(pixels.is_positive(), "Empty chart area");
                    let crop = screen.region(&pixels, None);
                    let rgb: Vec<u8> = crop
                        .pixels
                        .iter()
                        .flat_map(|p| [p.r(), p.g(), p.b()])
                        .collect();
                    image::save_buffer_with_format(
                        &path,
                        &rgb,
                        crop.width() as u32,
                        crop.height() as u32,
                        image::ColorType::Rgb8,
                        image::ImageFormat::Png,
                    )?;
                    Ok(())
                })();
                let message = match result {
                    Ok(()) => format!("Saved {}", path.display()),
                    Err(e) => format!("PNG export failed · {e}"),
                };
                let _ = tx.send(message);
                ctx.request_repaint();
            });
        }
    }
}

#[cfg(test)]
mod studio_tests {
    use super::*;

    #[test]
    fn efhw_demo_uses_requested_step_and_full_grid() -> Result<()> {
        let mut app = Studio::new();
        app.demo = true;
        app.efhw.active = true;
        app.wire_length = "20".into();
        app.hf_sweep();
        app.launch(Context::default())?;
        let result = app.job.take().unwrap().handle.join().unwrap()?;
        assert_eq!(result.data.len(), 2901);
        assert!(result.data.windows(2).all(|p| p[1].hz - p[0].hz == 10_000));
        let best = result
            .data
            .iter()
            .filter(|p| (7_000_000..=7_200_000).contains(&p.hz))
            .min_by(|a, b| a.s11.norm().total_cmp(&b.s11.norm()))
            .unwrap();
        assert!(best.hz.abs_diff(7_125_000) <= 5000);
        Ok(())
    }
}
