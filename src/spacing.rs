use crate::device::{Grid, Limits};
use anyhow::{Context, Result, ensure};
use eframe::egui::{self, Ui};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
enum Unit {
    Hz,
    #[default]
    Khz,
    Mhz,
}
impl Unit {
    fn factor(self) -> f64 {
        match self {
            Self::Hz => 1.,
            Self::Khz => 1e3,
            Self::Mhz => 1e6,
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Hz => "Hz",
            Self::Khz => "kHz",
            Self::Mhz => "MHz",
        }
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Spacing {
    pub fixed: bool,
    step: String,
    unit: Unit,
}

fn frequency(text: &str, limits: Limits) -> Result<u32> {
    let hz = (text
        .trim()
        .parse::<f64>()
        .context("Enter frequencies in MHz")?
        * 1e6)
        .round();
    ensure!(
        (limits.min as f64..=limits.max as f64).contains(&hz),
        "Choose frequencies within {limits}"
    );
    Ok(hz as u32)
}
impl Spacing {
    pub fn ten_khz() -> Self {
        Self {
            fixed: true,
            step: "10".into(),
            unit: Unit::Khz,
        }
    }
    pub fn in_hz(step: u32) -> Self {
        Self {
            fixed: true,
            step: step.to_string(),
            unit: Unit::Hz,
        }
    }
    pub fn step_hz(&self) -> Result<u32> {
        let value = self
            .step
            .trim()
            .parse::<f64>()
            .context("Enter a frequency step")?
            * self.unit.factor();
        ensure!(
            (1.0..=u32::MAX as f64).contains(&value.round())
                && (value - value.round()).abs() < 1e-6,
            "Step must be a positive whole number of Hz"
        );
        Ok(value.round() as u32)
    }
    pub fn grid(&self, start: &str, stop: &str, count: &str, limits: Limits) -> Result<Grid> {
        let start = frequency(start, limits)?;
        let stop = frequency(stop, limits)?;
        ensure!(stop > start, "Stop must be above start");
        if self.fixed {
            let step = self.step_hz()?;
            let intervals = (stop - start) / step;
            ensure!(intervals > 0, "Step exceeds the sweep span");
            Grid {
                start,
                stop: start + step * intervals,
                count: intervals as usize + 1,
            }
            .validate()
        } else {
            Grid {
                start,
                stop,
                count: count.trim().parse().context("Enter a whole point count")?,
            }
            .validate()
        }
    }
    pub fn controls(
        &mut self,
        ui: &mut Ui,
        start: &str,
        stop: &str,
        count: &mut String,
        limits: Limits,
    ) {
        let before = self.fixed;
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.fixed, false, "Sweep points");
            ui.selectable_value(&mut self.fixed, true, "Frequency step");
        });
        if before != self.fixed {
            let previous = Self {
                fixed: before,
                ..self.clone()
            };
            if let Ok(g) = previous.grid(start, stop, count, limits) {
                if self.fixed {
                    let step = ((g.stop - g.start) as f64 / (g.count - 1) as f64).round();
                    self.step = (step / self.unit.factor()).to_string();
                } else {
                    *count = g.count.to_string();
                }
            }
        }
        if self.fixed {
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.step)
                        .desired_width((ui.available_width() - 94.).max(50.))
                        .hint_text("Step"),
                );
                let old = self.unit;
                let hz = self.step_hz().ok();
                egui::ComboBox::from_id_salt("step_unit")
                    .width(72.)
                    .selected_text(old.label())
                    .show_ui(ui, |ui| {
                        for unit in [Unit::Hz, Unit::Khz, Unit::Mhz] {
                            ui.selectable_value(&mut self.unit, unit, unit.label());
                        }
                    });
                if old != self.unit
                    && let Some(hz) = hz
                {
                    self.step = (hz as f64 / self.unit.factor()).to_string();
                }
            });
        } else {
            ui.text_edit_singleline(count);
        }
        match self.grid(start, stop, count, limits) {
            Ok(g) if self.fixed => {
                let label = format!("{} points · last {:.6} MHz", g.count, g.stop as f64 / 1e6);
                if frequency(stop, limits).ok() != Some(g.stop) {
                    ui.colored_label(crate::comparison::AMBER, label)
                        .on_hover_text("Only complete steps fit inside the requested range.");
                } else {
                    ui.small(label);
                }
            }
            Ok(g) => {
                let n = (g.count - 1) as u32;
                let span = g.stop - g.start;
                if span.is_multiple_of(n) {
                    ui.small(format!("Step · {} Hz", span / n));
                } else {
                    ui.small(format!("Step · {} or {} Hz", span / n, span / n + 1));
                }
            }
            Err(err) => {
                ui.colored_label(egui::Color32::LIGHT_RED, err.to_string());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn advertised_range_applies_to_points_and_steps() {
        let extended = Limits {
            min: 10000,
            max: 2_700_000_000,
        };
        for mode in [Spacing::default(), Spacing::ten_khz()] {
            let grid = mode.grid("0.01", "2700", "501", extended).unwrap();
            assert_eq!(grid.hz(0), 10000);
            assert_eq!(grid.hz(grid.count - 1), extended.max);
            assert!(mode.grid("0.009999", "2700", "501", extended).is_err());
            assert!(mode.grid("1", "2700.000001", "501", extended).is_err());
            assert!(
                mode.grid("0.05", "1000.000001", "501", Limits::LEGACY)
                    .is_err()
            );
            assert!(mode.grid("0.05", "1000", "501", Limits::LEGACY).is_ok());
        }
    }
    #[test]
    fn exact_steps_and_partial_final_interval() {
        let mut s = Spacing {
            fixed: true,
            step: "10".into(),
            unit: Unit::Khz,
        };
        let g = s.grid("1", "30", "", Limits::LEGACY).unwrap();
        assert_eq!(g.count, 2901);
        assert!((0..g.count).all(|i| g.hz(i) == 1_000_000 + 10_000 * i as u32));
        s.step = "0.0075".into();
        s.unit = Unit::Mhz;
        let g = s.grid("1", "1.020", "", Limits::LEGACY).unwrap();
        assert_eq!((g.count, g.stop), (3, 1_015_000));
        s.unit = Unit::Hz;
        for bad in ["0", "-1", "0.5", "NaN", "30000"] {
            s.step = bad.into();
            assert!(s.grid("1", "1.02", "", Limits::LEGACY).is_err());
        }
        s.fixed = false;
        assert_eq!(
            s.grid("1", "1.02", "4", Limits::LEGACY).unwrap().hz(3),
            1_020_000
        );
    }
}
