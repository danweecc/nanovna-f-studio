use crate::{
    chart::View,
    device::{Console, Grid, Point},
};
use anyhow::{Result, ensure};
use eframe::egui::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Debug, Default, Serialize, Deserialize)]
pub enum ScaleMode {
    #[default]
    Auto,
    Linear,
    Log,
}
#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct Scale {
    pub mode: ScaleMode,
    pub low: f64,
    pub high: f64,
}
impl Default for Scale {
    fn default() -> Self {
        Self {
            mode: ScaleMode::Linear,
            low: 1.,
            high: 20.,
        }
    }
}
impl Scale {
    pub fn axis(self, auto_low: f64, auto_high: f64) -> (f64, f64, bool) {
        if self.mode == ScaleMode::Auto
            || !self.low.is_finite()
            || !self.high.is_finite()
            || self.low < 1.
            || self.high <= self.low
        {
            (auto_low, auto_high, auto_high > 10.)
        } else {
            (self.low, self.high, self.mode == ScaleMode::Log)
        }
    }
    pub fn controls(&mut self, ui: &mut Ui) {
        ui.label("SWR scale");
        ui.horizontal(|ui| {
            for (mode, label) in [
                (ScaleMode::Auto, "Auto"),
                (ScaleMode::Linear, "Linear"),
                (ScaleMode::Log, "Log"),
            ] {
                ui.selectable_value(&mut self.mode, mode, label);
            }
        });
        if self.mode != ScaleMode::Auto {
            ui.horizontal(|ui| {
                ui.label("From");
                ui.add(
                    DragValue::new(&mut self.low)
                        .speed(0.1)
                        .range(1.0..=self.high - 0.01),
                );
                ui.label("to");
                ui.add(
                    DragValue::new(&mut self.high)
                        .speed(0.1)
                        .range(self.low + 0.01..=1e16),
                );
            });
            ui.horizontal(|ui| {
                for top in [2., 3., 5., 10., 20.] {
                    if ui.small_button(format!("{top}:1")).clicked() {
                        self.low = 1.;
                        self.high = top;
                    }
                }
            });
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pin {
    pub id: u32,
    pub hz: u32,
    #[serde(default)]
    pub automatic: bool,
    #[serde(default)]
    pub search: Option<crate::markers::Search>,
    #[serde(default)]
    pub peak: bool,
    #[serde(default)]
    pub disabled: bool,
}
impl Pin {
    pub fn manual(id: u32, hz: u32) -> Self {
        Self {
            id,
            hz,
            automatic: false,
            search: None,
            disabled: false,
            peak: false,
        }
    }
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DisplaySettings {
    pub bands: crate::bands::Bands,
    pub scale: Scale,
    pub sinc: bool,
    pub hide_markers: bool,
    pub pins: Vec<Pin>,
    pub search: crate::markers::Search,
    pub marker_sets: std::collections::BTreeMap<String, crate::markers::MarkerSet>,
}
impl DisplaySettings {
    pub fn pin(&mut self, hz: u32) {
        if self.pins.iter().any(|p| !p.automatic && p.hz == hz) {
            return;
        }
        let id = (1..)
            .find(|id| self.pins.iter().all(|p| p.id != *id))
            .unwrap();
        self.pins.push(Pin::manual(id, hz));
    }
}
pub fn nearest(data: &[Point], hz: u32) -> Option<usize> {
    if hz < data.first()?.hz || hz > data.last()?.hz {
        return None;
    }
    let i = data.partition_point(|p| p.hz < hz);
    Some(if i > 0 && hz - data[i - 1].hz <= data[i].hz - hz {
        i - 1
    } else {
        i
    })
}

pub struct PanelSettings {
    pub grid: Grid,
    pub scale: Option<Scale>,
    pub pins: Option<Vec<Pin>>,
    pub view: Option<View>,
    pub version: String,
    pub state: Option<bool>,
}
fn field<'a>(s: &'a str, key: &str) -> Option<&'a str> {
    s.split_whitespace()
        .filter_map(|v| v.split_once('='))
        .find(|(k, _)| *k == key)
        .map(|(_, v)| v)
}
impl PanelSettings {
    pub fn read(c: &mut impl Console) -> Result<Self> {
        let hz = c
            .command("frequencies")?
            .lines()
            .map(str::parse::<u32>)
            .collect::<Result<Vec<_>, _>>()?;
        ensure!(
            hz.len() >= 2 && hz.windows(2).all(|w| w[0] < w[1]),
            "Instrument did not return an increasing frequency grid"
        );
        let grid = Grid {
            start: hz[0],
            stop: hz[hz.len() - 1],
            count: hz.len(),
        }
        .validate()?;
        let version = c.command("version")?;
        let diag = c.command("rfdiag")?;
        let state = match field(&diag, "enabled") {
            Some("1") => Some(true),
            Some("0") => Some(false),
            _ => None,
        };
        let scale = match field(&diag, "swr_manual") {
            Some("0") => Some(Scale {
                mode: ScaleMode::Auto,
                ..Scale::default()
            }),
            Some("1") => (|| {
                let low = field(&diag, "lower_tenths")?.parse::<u32>().ok()? as f64 / 10.;
                let high = field(&diag, "upper_tenths")?.parse::<u32>().ok()? as f64 / 10.;
                (low >= 1. && high > low).then_some(Scale {
                    mode: ScaleMode::Linear,
                    low,
                    high,
                })
            })(),
            _ => None,
        };
        let trace = c.command("trace")?;
        let view = trace.lines().find_map(|line| {
            let mut f = line.split_whitespace();
            f.next()?.parse::<usize>().ok()?;
            match (f.next()?, f.next()?) {
                ("SWR", "S11") => Some(View::Swr),
                ("SMITH", "S11") => Some(View::Smith),
                ("LOGMAG", "S11") => Some(View::S11),
                ("LOGMAG", "S21") => Some(View::S21),
                ("PHASE", "S21") => Some(View::Phase),
                _ => None,
            }
        });
        let marker = c.command("marker")?;
        let pins = marker
            .lines()
            .map(|line| {
                let mut f = line.split_whitespace();
                let id = f.next()?.parse::<u32>().ok()?;
                let i = f.next()?.parse::<usize>().ok()?;
                let reported = f.next()?.parse::<u32>().ok()?;
                let hz = if (grid.start..=grid.stop).contains(&reported) {
                    reported
                } else {
                    *hz.get(i)?
                };
                (id > 0).then_some(Pin::manual(id, hz))
            })
            .collect::<Option<Vec<_>>>();
        Ok(Self {
            grid,
            scale,
            pins,
            view,
            version,
            state,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn default_swr_axis_is_linear_one_to_twenty() {
        assert_eq!(
            DisplaySettings::default().scale.axis(1., 3.),
            (1., 20., false)
        );
    }

    #[test]
    fn custom_scale_and_marker_frequencies() {
        let mut settings = DisplaySettings {
            scale: Scale {
                mode: ScaleMode::Log,
                low: 2.,
                high: 200.,
            },
            ..Default::default()
        };
        assert_eq!(settings.scale.axis(1., 2400.), (2., 200., true));
        settings.pin(75000);
        settings.pin(75000);
        settings.pin(90000);
        assert_eq!(settings.pins.len(), 2);
        let data = [50000, 80000, 100000].map(|hz| Point {
            hz,
            s11: Default::default(),
            s21: Default::default(),
        });
        assert_eq!(nearest(&data, 75000), Some(1));
        assert_eq!(nearest(&data, 90000), Some(1));
        assert_eq!(nearest(&data, 100001), None);
    }

    #[test]
    #[ignore = "requires a connected instrument on NANOVNA_TEST_PORT"]
    fn bench_settings_import() -> Result<()> {
        let mut dev = crate::device::Usb::open(&std::env::var("NANOVNA_TEST_PORT")?)?;
        let before = dev.command("sweep")?;
        let p = PanelSettings::read(&mut dev)?;
        println!(
            "{} · {}–{} Hz, {} points, {} markers; scale {:?}; running {:?}",
            p.version,
            p.grid.start,
            p.grid.stop,
            p.grid.count,
            p.pins.as_ref().map_or(0, Vec::len),
            p.scale.map(|s| s.axis(1., 2.)),
            p.state
        );
        assert_eq!(before, dev.command("sweep")?);
        Ok(())
    }
    #[test]
    fn optional_fields_and_marker_slots() {
        struct Panel(bool);
        impl Console for Panel {
            fn command(&mut self, s: &str) -> Result<String> {
                Ok(match s {
                    "frequencies" => "50000\n75000\n100000",
                    "version" => "next-build",
                    "rfdiag" if self.0 => {
                        "extra=42 enabled=0 upper_tenths=200 swr_manual=1 lower_tenths=15"
                    }
                    "marker" if self.0 => "3 1 75000",
                    "trace" if self.0 => "0 SMITH S11 1 0",
                    _ => "Command not recognised.",
                }
                .into())
            }
        }
        let p = PanelSettings::read(&mut Panel(true)).unwrap();
        assert_eq!(p.scale.unwrap().axis(1., 2.), (1.5, 20., false));
        assert_eq!(p.state, Some(false));
        assert_eq!(p.pins.unwrap(), vec![Pin::manual(3, 75000)]);
        assert!(matches!(p.view, Some(View::Smith)));
        let p = PanelSettings::read(&mut Panel(false)).unwrap();
        assert!(p.scale.is_none() && p.pins.is_none() && p.view.is_none());
    }
}
