use crate::{
    chart::{Chart, TRACE_YELLOW, View},
    device::Point,
};
use eframe::egui::*;
use std::sync::Arc;

pub const AMBER: Color32 = Color32::from_rgb(244, 184, 96);
// Study windows in Hz. These are comparison presets, independent of licensing.
pub(crate) const BANDS: &[(&str, u32, u32)] = &[
    ("160 m", 1_800_000, 2_000_000),
    ("80 m", 3_500_000, 3_800_000),
    ("40 m", 7_000_000, 7_200_000),
    ("30 m", 10_100_000, 10_150_000),
    ("20 m", 14_000_000, 14_350_000),
    ("17 m", 18_068_000, 18_168_000),
    ("15 m", 21_000_000, 21_450_000),
    ("12 m", 24_890_000, 24_990_000),
    ("10 m", 28_000_000, 29_700_000),
];

struct Capture {
    points: Arc<Vec<Point>>,
    source: String,
    sequence: u64,
    calibration: u64,
    length: f64,
    chart: Chart,
}

#[derive(Default)]
pub struct Comparison {
    baseline: Option<Capture>,
    modified: Option<Capture>,
    marker: usize,
    rows: Vec<(String, BandResult, BandResult)>,
}
#[derive(Default)]
pub(crate) struct BandResult {
    pub(crate) best: Option<(u32, f64)>,
    pub(crate) width: Option<f64>,
    pub(crate) partial: bool,
}

pub(crate) fn analyze(points: &[Point], start: u32, stop: u32) -> BandResult {
    let first = points.partition_point(|p| p.hz < start);
    let end = points.partition_point(|p| p.hz <= stop);
    let samples = &points[first..end];
    let best = samples
        .iter()
        .filter_map(|p| {
            let swr = View::Swr.value(*p);
            swr.is_finite().then_some((p.hz, swr))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1));
    let mut result = BandResult {
        best,
        partial: points[0].hz > start || points.last().unwrap().hz < stop,
        width: None,
    };
    if samples.len() < 2 {
        return result;
    }
    // Linear interpolation in reflection magnitude; SWR <= 2 corresponds to |S11| <= 1/3.
    let mut width = 0.;
    for pair in points[first.saturating_sub(1)..end.saturating_add(1).min(points.len())].windows(2)
    {
        let [a, b] = [pair[0], pair[1]];
        let left = a.hz.max(start) as f64;
        let right = b.hz.min(stop) as f64;
        if left >= right {
            continue;
        }
        let (ra, rb) = (a.s11.norm(), b.s11.norm());
        if !ra.is_finite() || !rb.is_finite() {
            return result;
        }
        let (under_a, under_b) = (ra <= 1. / 3., rb <= 1. / 3.);
        if under_a && under_b {
            width += right - left;
        } else if under_a != under_b {
            let cross = (a.hz as f64 + (b.hz - a.hz) as f64 * (1. / 3. - ra) / (rb - ra))
                .clamp(left, right);
            width += if under_a { cross - left } else { right - cross };
        }
    }
    result.width = Some(width);
    result
}

impl Comparison {
    pub fn show(
        &mut self,
        ui: &mut Ui,
        studio: &CaptureInput<'_>,
        length: &mut String,
        settings: &mut crate::settings::DisplaySettings,
    ) {
        let mut save_baseline = false;
        let mut save_modified = false;
        let mut meters = None;
        ui.horizontal_wrapped(|ui| {
            ui.label("Wire length (m)");
            ui.add(TextEdit::singleline(length).desired_width(70.));
            meters = length.trim().parse::<f64>().ok().filter(|n| n.is_finite() && *n > 0.);
            let ready = meters.is_some() && !studio.points.is_empty() && studio.idle
                && studio.source != "Demo · simulated receiver"
                && studio.demo_length.is_none_or(|n| Some(n) == meters);
            let compatible = self.baseline.as_ref().is_some_and(|b| {
                b.sequence < studio.sequence && b.source == studio.source
                    && b.calibration == studio.calibration
                    && b.points.len() == studio.points.len()
                    && b.points[0].hz == studio.points[0].hz
                    && b.points.last().unwrap().hz == studio.points.last().unwrap().hz
            });
            let label = if self.baseline.is_some() { "Replace baseline" } else { "Capture baseline" };
            save_baseline = ui.add_enabled(ready, Button::new(label)).clicked();
            save_modified = ui.add_enabled(ready && compatible, Button::new("Capture modified"))
                .on_disabled_hover_text("Enter the new length and complete another sweep with the same source, frequency grid and calibration.")
                .clicked();
        });
        if save_baseline || save_modified {
            let capture = Capture {
                points: studio.points.clone(),
                source: studio.source.to_owned(),
                calibration: studio.calibration,
                sequence: studio.sequence,
                length: meters.unwrap(),
                chart: Chart::prepare(studio.points, View::Swr),
            };
            if save_baseline {
                self.baseline = Some(capture);
                self.modified = None;
                self.rows.clear();
                self.marker = 0;
            } else if let Some(b) = &self.baseline {
                self.rows = BANDS
                    .iter()
                    .filter(|(_, lo, hi)| {
                        *hi >= capture.points[0].hz && *lo <= capture.points.last().unwrap().hz
                    })
                    .map(|(name, lo, hi)| {
                        (
                            (*name).to_owned(),
                            analyze(&b.points, *lo, *hi),
                            analyze(&capture.points, *lo, *hi),
                        )
                    })
                    .collect();
                self.modified = Some(capture);
            }
        }
        let Some(b) = &self.baseline else {
            ui.label("Enter the wire length, run a sweep and capture the baseline.");
            return;
        };
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(AMBER, format!("Baseline  {} m", b.length));
            if let Some(m) = &self.modified {
                ui.colored_label(
                    TRACE_YELLOW,
                    format!(
                        "Modified  {} m   ({:+.2} cm)",
                        m.length,
                        (m.length - b.length) * 100.
                    ),
                );
            }
            ui.weak(&b.source);
        });
        if let Some(m) = &self.modified {
            ui.label("Usable bandwidth · total measured in-band span at SWR ≤ 2:1");
            ScrollArea::both()
                .max_height(170.)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    Grid::new("wire_report").striped(true).show(ui, |ui| {
                        for h in [
                            "Band",
                            "Baseline MHz / SWR",
                            "Modified MHz / SWR",
                            "Shift kHz",
                            "BW kHz (before → after)",
                            "Δ BW kHz",
                        ] {
                            ui.strong(h);
                        }
                        ui.end_row();
                        for (name, a, b) in &self.rows {
                            ui.label(if a.partial {
                                format!("{name} (partial)")
                            } else {
                                name.clone()
                            });
                            for v in [a, b] {
                                ui.label(v.best.map_or("—".into(), |(hz, s)| {
                                    format!("{:.5} / {:.2}", hz as f64 / 1e6, s)
                                }));
                            }
                            ui.label(a.best.zip(b.best).map_or("—".into(), |(x, y)| {
                                format!("{:+.2}", (y.0 as f64 - x.0 as f64) / 1e3)
                            }));
                            let width = |v: Option<f64>| {
                                v.map_or("—".into(), |w| format!("{:.2}", w / 1e3))
                            };
                            ui.label(format!("{} → {}", width(a.width), width(b.width)));
                            ui.label(
                                a.width.zip(b.width).map_or("—".into(), |(x, y)| {
                                    format!("{:+.2}", (y - x) / 1e3)
                                }),
                            );
                            ui.end_row();
                        }
                    });
                });
            if self.rows.is_empty() {
                ui.label("The sweep is outside the preset HF band windows.");
            }
            let size = vec2(
                ui.available_width(),
                (ui.available_height()
                    - ui.text_style_height(&TextStyle::Body)
                    - ui.spacing().item_spacing.y)
                    .max(1.),
            );
            ui.allocate_ui(size, |ui| {
                m.chart.draw(
                    ui,
                    View::Swr,
                    &m.points,
                    &mut self.marker,
                    (
                        Some(&b.chart),
                        TRACE_YELLOW,
                        Id::unique("comparison viewport"),
                    ),
                    settings,
                );
            });
        } else {
            ui.label("Change the wire length, repeat the sweep, then capture the modified trace.");
            let size = vec2(
                ui.available_width(),
                (ui.available_height()
                    - ui.text_style_height(&TextStyle::Body)
                    - ui.spacing().item_spacing.y)
                    .max(1.),
            );
            ui.allocate_ui(size, |ui| {
                b.chart.draw(
                    ui,
                    View::Swr,
                    &b.points,
                    &mut self.marker,
                    (None, AMBER, Id::unique("comparison viewport")),
                    settings,
                );
            });
        }
        let active = self.modified.as_ref().unwrap_or(b);
        let p = active.points[self.marker];
        ui.label(format!(
            "Marker   {:.6} MHz    Baseline SWR {}{}",
            p.hz as f64 / 1e6,
            crate::chart::swr_label(b.points[self.marker]),
            self.modified.as_ref().map_or(String::new(), |_| format!(
                "    Modified SWR {}",
                crate::chart::swr_label(p)
            ))
        ));
    }
}

pub struct CaptureInput<'a> {
    pub points: &'a Arc<Vec<Point>>,
    pub source: &'a str,
    pub sequence: u64,
    pub calibration: u64,
    pub idle: bool,
    pub demo_length: Option<f64>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use num_complex::Complex64;

    fn trace(magnitudes: &[f64]) -> Vec<Point> {
        magnitudes
            .iter()
            .enumerate()
            .map(|(i, r)| Point {
                hz: 7_000_000 + i as u32 * 10_000,
                s11: Complex64::new(*r, 0.),
                s21: Complex64::default(),
            })
            .collect()
    }

    #[test]
    fn reports_shift_and_sums_disjoint_usable_spans() {
        let before = analyze(&trace(&[0., 2. / 3., 0.1, 2. / 3.]), 7_000_000, 7_030_000);
        let after = analyze(
            &trace(&[2. / 3., 0., 2. / 3., 2. / 3.]),
            7_000_000,
            7_030_000,
        );
        assert_eq!(before.best.unwrap().0, 7_000_000);
        assert_eq!(after.best.unwrap(), (7_010_000, 1.));
        assert!((before.width.unwrap() - (5000. + 20000. * 7. / 17.)).abs() < 1e-6);
        assert_eq!(after.width, Some(10_000.));
    }

    #[test]
    fn clips_crossings_at_band_and_sweep_edges() {
        let data = trace(&[0., 0., 0., 2. / 3.]);
        let band = analyze(&data, 7_005_000, 7_027_000);
        assert!(!band.partial);
        assert_eq!(band.width, Some(20_000.));
        let band = analyze(&data, 6_990_000, 7_030_000);
        assert!(band.partial);
        assert_eq!(band.width, Some(25_000.));
    }

    #[test]
    fn distinguishes_zero_bandwidth_from_missing_data() {
        assert_eq!(
            analyze(&trace(&[0.8, 0.9]), 7_000_000, 7_010_000).width,
            Some(0.)
        );
        assert!(
            analyze(&trace(&[0., f64::NAN, 0.]), 7_000_000, 7_020_000)
                .width
                .is_none()
        );
        let sparse = analyze(&trace(&[0., 0.]), 7_002_000, 7_008_000);
        assert!(sparse.best.is_none() && sparse.width.is_none());
    }
}
