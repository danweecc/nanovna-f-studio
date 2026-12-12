use super::{BANDS, Row, Targets, adjusted_length};
use crate::{
    chart::{TRACE_YELLOW, View},
    device::Point,
    settings::nearest,
};
use eframe::egui::*;
use std::f64::consts::PI;

#[derive(Default)]
pub(super) struct Guide {
    band: Option<usize>,
    dips: Vec<Dip>,
    coil: bool,
    impedance: Option<f64>,
    protect: Option<usize>,
}

#[derive(Clone, Copy, Debug)]
struct Dip {
    band: usize,
    index: usize,
    mhz: f64,
    resolution: f64,
}

impl Dip {
    fn measured(row: &Row, points: &[Point]) -> Option<Self> {
        let i = row.dip?;
        let p = points[i];
        let resolution = (p.hz - points[i - 1].hz).max(points[i + 1].hz - p.hz) as f64 / 1e6;
        // Require a resolved, usable valley, with a rise on both sides.
        let swr = View::Swr.value(p);
        if swr > 3. || resolution > p.hz as f64 / 1e8 {
            return None;
        }
        for direction in [-1, 1] {
            let mut j = i;
            loop {
                j = j.checked_add_signed(direction)?;
                let sample = *points.get(j)?;
                let value = View::Swr.value(sample);
                if !value.is_finite() || sample.hz.abs_diff(p.hz) as f64 > 0.03 * p.hz as f64 {
                    return None;
                }
                if value >= swr + 0.02 {
                    break;
                }
                if value < swr {
                    return None;
                }
            }
        }
        Some(Self {
            band: row.band,
            index: i,
            mhz: p.hz as f64 / 1e6,
            resolution,
        })
    }

    fn harmonic(self, meters: f64) -> Option<f64> {
        let order = self.mhz * meters / 142.5;
        let n = order.round();
        ((1.0..=8.0).contains(&n) && (order / n - 1.).abs() <= 0.06).then_some(n)
    }

    // First-order frequency perturbation for a series inductance on an open
    // half-wave line. MHz and microhenries cancel in the fractional shift.
    fn sensitivity(self, meters: f64, fraction: f64, impedance: f64) -> Option<f64> {
        let n = self.harmonic(meters)?;
        let current = (PI * n * fraction).sin();
        Some(2. * self.mhz * current * current / (n * impedance))
    }
}

#[derive(Clone, Copy, Debug)]
enum Change {
    Wire {
        length: f64,
    },
    Coil {
        fraction: f64,
        uh: f64,
        impedance: f64,
    },
}
impl Change {
    fn prediction(self, dip: Dip, meters: f64) -> Option<f64> {
        match self {
            Self::Wire { length } => Some(dip.mhz * meters / length),
            Self::Coil {
                fraction,
                uh,
                impedance,
            } => {
                let shift = uh * dip.sensitivity(meters, fraction, impedance)?;
                (shift <= 0.03).then_some(dip.mhz * (1. - shift))
            }
        }
    }
}

fn coil_trial(
    dip: Dip,
    target: f64,
    meters: f64,
    impedance: f64,
    others: &[Dip],
    protect: Option<usize>,
) -> Option<Change> {
    let shift = 1. - target / dip.mhz;
    if shift <= 0. || shift > 0.03 {
        return None;
    }
    let n = dip.harmonic(meters)?;
    let mut best = None;
    let mut best_score = f64::INFINITY;
    // Mirror locations are equivalent in this model. Prefer the feed-end half.
    for step in 10..=100 {
        let fraction = step as f64 / 200.;
        let sensitivity = dip.sensitivity(meters, fraction, impedance)?;
        let current_squared = sensitivity * n * impedance / (2. * dip.mhz);
        if current_squared < 0.5 {
            continue;
        }
        let uh = shift / sensitivity;
        let mut score = 0.05 / current_squared;
        for other in others.iter().filter(|d| d.band != dip.band) {
            let Some(rate) = other.sensitivity(meters, fraction, impedance) else {
                continue;
            };
            let weight = if protect == Some(other.band) { 20. } else { 1. };
            score += weight * (uh * rate / shift).powi(2);
        }
        if score < best_score {
            best_score = score;
            best = Some(Change::Coil {
                fraction,
                uh,
                impedance,
            });
        }
    }
    best
}

impl Guide {
    pub(super) fn clear_measurements(&mut self) {
        self.dips.clear();
    }

    pub(super) fn measure(&mut self, rows: &[Row], points: &[Point]) {
        self.dips = rows
            .iter()
            .filter_map(|row| Dip::measured(row, points))
            .collect();
        if !rows.iter().any(|row| Some(row.band) == self.band) {
            self.band = self.dips.first().map(|d| d.band);
        }
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        rows: &[Row],
        targets: &mut Targets,
        points: &[Point],
        marker: &mut usize,
        meters: f64,
    ) {
        let dips = &self.dips;
        if dips.is_empty() {
            ui.label("Sweep farther either side of a dip at a finer step. The guide needs a distinct minimum at 3:1 SWR or lower.");
            return;
        }
        if self.band.is_none() {
            self.band = Some(dips[0].band);
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("Tune");
            ComboBox::from_id_salt("priority_band")
                .width(75.)
                .selected_text(self.band.map_or("Select", |i| BANDS[i].0))
                .show_ui(ui, |ui| {
                    for row in rows {
                        ui.selectable_value(&mut self.band, Some(row.band), BANDS[row.band].0);
                    }
                });
            if let Some(band) = self.band {
                let (_, lo, hi) = BANDS[band];
                ui.label("Target");
                ui.add(
                    DragValue::new(&mut targets.0[band])
                        .speed(0.001)
                        .fixed_decimals(6)
                        .suffix(" MHz")
                        .range(lo as f64 / 1e6..=hi as f64 / 1e6),
                );
            }
            ui.selectable_value(&mut self.coil, false, "Adjust wire");
            ui.selectable_value(&mut self.coil, true, "Series coil");
        });
        let Some(&dip) = dips.iter().find(|d| Some(d.band) == self.band) else {
            ui.label("No resolved dip for this band. Select another band or sweep more finely across its edges.");
            return;
        };
        let target = targets.0[dip.band];
        let target_hz = (target * 1e6).round() as u32;
        let Some(target_index) = nearest(points, target_hz) else {
            ui.label("Extend the sweep to include your target frequency.");
            return;
        };
        ui.horizontal_wrapped(|ui| {
            if ui
                .small_button(format!(
                    "Dip {:.6} MHz · SWR {:.2}",
                    dip.mhz,
                    View::Swr.value(points[dip.index])
                ))
                .clicked()
            {
                *marker = dip.index;
            }
            if ui
                .small_button(format!(
                    "At {:.6} MHz · SWR {}",
                    points[target_index].hz as f64 / 1e6,
                    crate::chart::swr_label(points[target_index])
                ))
                .clicked()
            {
                *marker = target_index;
            }
            if View::Swr.value(points[target_index]) <= 2. {
                ui.small("Already within 2:1 at this sample.");
            }
        });
        if (target - dip.mhz).abs() <= dip.resolution * 0.5 {
            ui.colored_label(
                TRACE_YELLOW,
                "Keep the current wire length. The dip is on target within the sweep resolution.",
            );
            return;
        }
        let change = if !self.coil {
            let length = adjusted_length(meters, points[dip.index].hz, target);
            let delta = (length - meters) * 100.;
            let action = if delta > 0. {
                "Temporarily extend the far end by"
            } else {
                "Fold back the far end by"
            };
            ui.colored_label(
                TRACE_YELLOW,
                format!(
                    "{action} {:.1} cm. Estimated active length {length:.3} m.",
                    delta.abs()
                ),
            );
            Change::Wire { length }
        } else {
            if target > dip.mhz {
                ui.label("A series coil lowers this dip. Select Adjust wire to raise it.");
                return;
            }
            if dip.harmonic(meters).is_none() {
                ui.label(
                    "Check your wire length. This dip does not fit the unloaded half-wave model.",
                );
                return;
            }
            let options: Vec<_> = dips
                .iter()
                .filter(|d| d.band != dip.band && d.harmonic(meters).is_some())
                .collect();
            if !options.iter().any(|d| Some(d.band) == self.protect) {
                self.protect = None;
            }
            let impedance = self.impedance.get_or_insert(600.);
            ui.horizontal_wrapped(|ui| {
                ui.label("Minimize shift");
                ComboBox::from_id_salt("protected_band")
                    .width(95.)
                    .selected_text(self.protect.map_or("All bands", |i| BANDS[i].0))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.protect, None, "All bands");
                        for d in options {
                            ui.selectable_value(&mut self.protect, Some(d.band), BANDS[d.band].0);
                        }
                    });
                ui.label("Wire model Z₀");
                ui.add(
                    DragValue::new(impedance)
                        .speed(5.)
                        .range(100.0..=1200.)
                        .suffix(" Ω"),
                )
                .on_hover_text(
                    "Assumed effective wire impedance. This is separate from the 50 Ω VNA port.",
                );
            });
            let Some(trial) = coil_trial(dip, target, meters, *impedance, dips, self.protect)
            else {
                ui.label(
                    "The shift exceeds the 3% small-loading model. Try a wire adjustment first.",
                );
                return;
            };
            if let Change::Coil { fraction, uh, .. } = trial {
                ui.colored_label(TRACE_YELLOW,format!("Try a {uh:.3} µH series coil {:.2} m along the wire from the transformer ({:.2} m from the far end).",meters*fraction,meters*(1.-fraction)));
                ui.small("Estimate for a straight, unloaded EFHW. Keep the overall span. Coil leads, bends and nearby objects can shift the result.");
            }
            trial
        };
        ui.horizontal_wrapped(|ui| {
            ui.small("Estimated dips");
            for &d in dips {
                let Some(after) = change.prediction(d, meters) else {
                    continue;
                };
                let (name, lo, hi) = BANDS[d.band];
                let color = if after < lo as f64 / 1e6 || after > hi as f64 / 1e6 {
                    crate::comparison::AMBER
                } else {
                    ui.visuals().text_color()
                };
                ui.colored_label(color, format!("{name} {after:.4} MHz"))
                    .on_hover_text(format!(
                        "Measured {:.6} MHz · predicted shift {:+.1} kHz",
                        d.mhz,
                        (after - d.mhz) * 1000.
                    ));
            }
        });
        ui.small("Capture a baseline in Wire comparison, make one reversible change, then resweep all bands before trimming.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use num_complex::Complex64;

    fn dip(band: usize, mhz: f64) -> Dip {
        Dip {
            band,
            index: 1,
            mhz,
            resolution: 0.001,
        }
    }

    #[test]
    fn wire_predictions_move_all_dips_by_the_same_ratio() {
        let wire = Change::Wire {
            length: adjusted_length(20., 7_125_000, 7.1),
        };
        assert!((wire.prediction(dip(2, 7.125), 20.).unwrap() - 7.1).abs() < 1e-9);
        assert!((wire.prediction(dip(4, 14.25), 20.).unwrap() - 14.2).abs() < 1e-9);
    }

    #[test]
    fn center_loading_moves_fundamental_and_spares_second_harmonic() {
        let first = dip(2, 7.125);
        let second = dip(4, 14.25);
        let change = coil_trial(first, 7.1, 20., 600., &[first, second], Some(4)).unwrap();
        let Change::Coil { fraction, uh, .. } = change else {
            panic!()
        };
        assert!((fraction - 0.5).abs() < 1e-9);
        assert!((uh - 0.14774).abs() < 0.001);
        assert!((change.prediction(first, 20.).unwrap() - 7.1).abs() < 1e-9);
        assert!((change.prediction(second, 20.).unwrap() - 14.25).abs() < 1e-9);
        assert!(coil_trial(first, 7.2, 20., 600., &[], None).is_none());
        assert!(coil_trial(first, 6.6, 20., 600., &[], None).is_none());
        assert!(coil_trial(first, 7.1, 12., 600., &[], None).is_none());
    }

    #[test]
    fn rejects_a_shallow_ripple_and_identifies_simulated_harmonics() {
        let mut samples = Vec::new();
        for i in 0..=2900 {
            let hz = 1_000_000 + i * 10_000;
            let harmonic = (hz as f64 / 7_125_000.).round().max(1.);
            let z = Complex64::new(1.15, 65. * (hz as f64 / (harmonic * 7_125_000.) - 1.));
            samples.push(Point {
                hz,
                s11: (z - 1.) / (z + 1.),
                s21: Complex64::default(),
            });
        }
        let mut analyzer = super::super::Analyzer::default();
        analyzer.analyze(&samples);
        let bands: Vec<_> = analyzer
            .rows
            .iter()
            .filter_map(|r| Dip::measured(r, &samples))
            .map(|d| d.band)
            .collect();
        assert_eq!(bands, vec![2, 4, 6, 8]);
        for (i, p) in samples.iter_mut().enumerate() {
            p.s11 = Complex64::new(if i == 610 { 0.0999 } else { 0.1 }, 0.);
        }
        analyzer.analyze(&samples);
        assert!(
            analyzer
                .rows
                .iter()
                .all(|r| Dip::measured(r, &samples).is_none())
        );
    }
}
