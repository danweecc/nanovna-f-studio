use crate::{
    chart::{Chart, Series, TRACE_YELLOW, View},
    comparison::AMBER,
    device::Point,
    settings::DisplaySettings,
};
use eframe::egui::*;
use serde::{Deserialize, Serialize};
use std::{f64::consts::TAU, sync::Arc};

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
enum Metric {
    Reflection,
    Transmission,
    ReflectionPhase,
    TransmissionPhase,
    Delay,
    ReturnLoss,
    InsertionLoss,
}
impl Metric {
    const ALL: [Self; 7] = [
        Self::Reflection,
        Self::Transmission,
        Self::ReflectionPhase,
        Self::TransmissionPhase,
        Self::Delay,
        Self::ReturnLoss,
        Self::InsertionLoss,
    ];
    fn title(self) -> &'static str {
        match self {
            Self::Reflection => "S11 magnitude",
            Self::Transmission => "S21 magnitude",
            Self::ReflectionPhase => "S11 phase",
            Self::TransmissionPhase => "S21 phase",
            Self::Delay => "S21 group delay",
            Self::ReturnLoss => "Return loss",
            Self::InsertionLoss => "Insertion loss",
        }
    }
    fn phase(self) -> bool {
        matches!(self, Self::ReflectionPhase | Self::TransmissionPhase)
    }
    fn reflection(self) -> bool {
        matches!(
            self,
            Self::Reflection | Self::ReflectionPhase | Self::ReturnLoss
        )
    }
    fn series(self, data: &[Point]) -> Series {
        let unit = if self.phase() {
            "°"
        } else if self == Self::Delay {
            "ns"
        } else {
            "dB"
        };
        let values = data
            .iter()
            .enumerate()
            .map(|(i, &p)| match self {
                Self::Reflection => View::S11.value(p),
                Self::Transmission => View::S21.value(p),
                Self::ReflectionPhase if p.s11.norm_sqr() > 0. => p.s11.arg().to_degrees(),
                Self::TransmissionPhase if p.s21.norm_sqr() > 0. => View::Phase.value(p),
                Self::ReflectionPhase | Self::TransmissionPhase => f64::NAN,
                Self::Delay => delay(data, i),
                Self::ReturnLoss => -View::S11.value(p),
                Self::InsertionLoss => -View::S21.value(p),
            })
            .collect();
        Series {
            title: self.title(),
            unit,
            values,
            bounds: None,
            phase: self.phase(),
        }
    }
}

// Sum adjacent phase increments before differentiating to handle wraps at ±180°.
fn delay(data: &[Point], i: usize) -> f64 {
    let first = i.saturating_sub(1);
    let last = (i + 1).min(data.len() - 1);
    let mut phase = 0.;
    for pair in data[first..=last].windows(2) {
        let ratio = pair[1].s21 * pair[0].s21.conj();
        if !ratio.is_finite() || ratio.norm_sqr() == 0. {
            return f64::NAN;
        }
        phase += ratio.arg();
    }
    -1e9 * phase / (TAU * (data[last].hz - data[first].hz) as f64)
}

struct Passband {
    peak: usize,
    left: Option<f64>,
    right: Option<f64>,
}
fn passband(data: &[Point]) -> Option<Passband> {
    let db = |i: usize| View::S21.value(data[i]);
    let peak = (0..data.len())
        .filter(|&i| db(i).is_finite())
        .max_by(|&a, &b| db(a).total_cmp(&db(b)))?;
    let threshold = db(peak) - 3.;
    let edge = |mut inside: usize, step: isize| -> Option<f64> {
        while let Some(outside) = inside.checked_add_signed(step).filter(|&i| i < data.len()) {
            let a = db(inside);
            let b = db(outside);
            if a == threshold {
                return Some(data[inside].hz as f64);
            }
            if !b.is_finite() {
                return None;
            }
            if b <= threshold {
                let t = (threshold - a) / (b - a);
                return Some(data[inside].hz as f64 * (1. - t) + data[outside].hz as f64 * t);
            }
            inside = outside;
        }
        None
    };
    Some(Passband {
        peak,
        left: edge(peak, -1),
        right: edge(peak, 1),
    })
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct Axis {
    metric: Metric,
    manual: bool,
    low: f64,
    high: f64,
}
impl Axis {
    fn new(metric: Metric) -> Self {
        let (low, high) = match metric {
            Metric::ReflectionPhase | Metric::TransmissionPhase => (-180., 180.),
            Metric::Delay => (-100., 100.),
            Metric::ReturnLoss | Metric::InsertionLoss => (0., 80.),
            _ => (-80., 10.),
        };
        Self {
            metric,
            manual: false,
            low,
            high,
        }
    }
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Options {
    pub active: bool,
    axes: [Axis; 2],
}
impl Default for Options {
    fn default() -> Self {
        Self {
            active: false,
            axes: [
                Axis::new(Metric::Transmission),
                Axis::new(Metric::Reflection),
            ],
        }
    }
}

#[derive(Default)]
struct Plot {
    chart: Chart,
    reference: Option<Chart>,
}
impl Plot {
    fn prepare(&mut self, metric: Metric, data: &[Point], reference: Option<&[Point]>) {
        self.chart = Chart::from_series(data, metric.series(data));
        self.reference = reference.map(|r| Chart::from_series(r, metric.series(r)));
    }
}

#[derive(Default)]
pub struct Workspace {
    pub options: Options,
    reference: Option<Arc<Vec<Point>>>,
    overlay: bool,
    normalize: bool,
    compatible: bool,
    normalized: Option<Vec<Point>>,
    plots: [Plot; 2],
    filter: Option<Passband>,
    has_s21: bool,
}
fn same_grid(a: &[Point], b: &[Point]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(p, q)| p.hz == q.hz)
}
fn normalize(data: &[Point], reference: &[Point]) -> Vec<Point> {
    data.iter()
        .zip(reference)
        .map(|(p, r)| {
            let mut point = *p;
            point.s21 = if r.s21.is_finite() && r.s21.norm_sqr() > 0. {
                p.s21 / r.s21
            } else {
                num_complex::Complex64::new(f64::NAN, f64::NAN)
            };
            point
        })
        .collect()
}
impl Workspace {
    pub fn rebuild(&mut self, data: &[Point]) {
        self.compatible = self.reference.as_ref().is_some_and(|r| same_grid(data, r));
        if !self.compatible {
            self.normalize = false;
        }
        self.normalized = self
            .reference
            .as_ref()
            .filter(|_| self.normalize)
            .map(|r| normalize(data, r));
        let points = self.normalized.as_deref().unwrap_or(data);
        self.filter = passband(points);
        self.has_s21 = points.iter().any(|p| p.s21.is_finite());
        for plot in &mut self.plots {
            *plot = Plot::default();
        }
    }
    pub fn points<'a>(&'a self, data: &'a [Point]) -> &'a [Point] {
        self.normalized.as_deref().unwrap_or(data)
    }
    fn reference_controls(&mut self, ui: &mut Ui, data: &Arc<Vec<Point>>) {
        let mut update = false;
        ui.horizontal_wrapped(|ui|{
            let name=if self.reference.is_some(){"Replace reference"}else{"Capture reference"};
            if ui.add_enabled(!data.is_empty(),Button::new(name)).on_hover_text("Freeze the current calibrated sweep before normalization.").clicked(){
                self.reference=Some(data.clone());
                self.overlay=true;
                self.normalize=false;
                update=true;
            }
            if self.reference.is_some(){
                if self.compatible{
                    update|=ui.checkbox(&mut self.overlay,RichText::new("Reference").color(AMBER)).changed();
                    update|=ui.checkbox(&mut self.normalize,"Normalize S21").on_hover_text("Divide complex S21 by the reference at each measured frequency. S11 is unchanged.").changed();
                }else if !update{ui.colored_label(AMBER,"Reference needs the same frequency grid");}
                if ui.button("Clear").clicked(){self.reference=None;update=true;}
            }

        });
        if update {
            self.rebuild(data);
        }
    }
    pub fn show(
        &mut self,
        ui: &mut Ui,
        data: &Arc<Vec<Point>>,
        marker: &mut usize,
        settings: &mut DisplaySettings,
        preferred_marker: Option<u32>,
    ) {
        self.reference_controls(ui, data);
        if data.is_empty() {
            ui.label("Run a sweep or open a Studio CSV to inspect S11 and S21.");
            return;
        }
        let points = self.normalized.as_deref().unwrap_or(data);
        let id = settings.marker_at_sample(data, *marker, preferred_marker);
        let ink = id
            .map(crate::chart::marker_color)
            .unwrap_or_else(|| crate::chart::cursor_text(ui));
        let label = id.map_or_else(|| "Free".to_owned(), |id| format!("M{id}"));
        ui.horizontal_wrapped(|ui| {
            if let Some(band) = &self.filter {
                let peak = points[band.peak];
                if ui
                    .small_button(format!(
                        "Peak {:.2} dB at {:.6} MHz",
                        View::S21.value(peak),
                        peak.hz as f64 / 1e6
                    ))
                    .on_hover_text("Move both cursors to peak transmission")
                    .clicked()
                {
                    *marker = band.peak;
                }
                let mhz = |v: Option<f64>| v.map_or("—".into(), |f| format!("{:.6}", f / 1e6));
                ui.label(format!(
                    "−3 dB  {} / {} MHz",
                    mhz(band.left),
                    mhz(band.right)
                ));
                if let (Some(a), Some(b)) = (band.left, band.right) {
                    ui.strong(format!("BW {:.3} kHz", (b - a) / 1e3));
                } else {
                    ui.small("BW needs both edges");
                }
            } else if !self.has_s21 {
                ui.colored_label(
                    AMBER,
                    "S21 unavailable · run a two-channel sweep or check the reference",
                );
            }
            ui.label(
                RichText::new(format!(
                    "{label:<4} {:>11.6} MHz",
                    points[*marker].hz as f64 / 1e6
                ))
                .monospace()
                .color(ink),
            );
        });
        let height = ((ui.available_height() - 86.) * 0.5).max(115.);
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (i, plot) in self.plots.iter_mut().enumerate() {
                    ui.push_id(i, |ui| {
                        let axis = &mut self.options.axes[i];
                        let color = if i == 0 {
                            TRACE_YELLOW
                        } else {
                            Color32::from_rgb(114, 190, 255)
                        };
                        ui.horizontal_wrapped(|ui| {
                            ComboBox::from_id_salt("metric")
                                .width(142.)
                                .selected_text(RichText::new(axis.metric.title()).color(color))
                                .show_ui(ui, |ui| {
                                    for metric in Metric::ALL {
                                        if ui
                                            .selectable_label(axis.metric == metric, metric.title())
                                            .clicked()
                                        {
                                            *axis = Axis::new(metric);
                                            *plot = Plot::default();
                                        }
                                    }
                                });
                            if plot.chart.series.is_none() {
                                let reference = self
                                    .reference
                                    .as_deref()
                                    .filter(|_| {
                                        self.compatible
                                            && self.overlay
                                            && (!self.normalize || axis.metric.reflection())
                                    })
                                    .map(Vec::as_slice);
                                plot.prepare(axis.metric, points, reference);
                            }
                            ui.menu_button(
                                if axis.manual {
                                    "Manual scale"
                                } else {
                                    "Auto scale"
                                },
                                |ui| {
                                    ui.checkbox(&mut axis.manual, "Manual range");
                                    ui.add_enabled_ui(axis.manual, |ui| {
                                        ui.add(
                                            DragValue::new(&mut axis.low)
                                                .speed(0.1)
                                                .prefix("Min  "),
                                        );
                                        ui.add(
                                            DragValue::new(&mut axis.high)
                                                .speed(0.1)
                                                .prefix("Max  "),
                                        );
                                    });
                                },
                            );
                            if axis.manual && axis.low >= axis.high {
                                ui.colored_label(AMBER, "Min must be below max · auto");
                            }
                            if let Some(s) = &mut plot.chart.series {
                                s.bounds = (axis.manual && axis.low < axis.high)
                                    .then_some((axis.low, axis.high));
                            }
                            if self.normalize && !axis.metric.reflection() {
                                ui.colored_label(AMBER, "Normalized");
                            }
                            ui.label(
                                RichText::new(plot.chart.readout(*marker, plot.reference.as_ref()))
                                    .monospace()
                                    .color(ink),
                            );
                        });
                        ui.allocate_ui(vec2(ui.available_width(), height), |ui| {
                            plot.chart.draw(
                                ui,
                                View::S21,
                                points,
                                marker,
                                (
                                    plot.reference.as_ref(),
                                    color,
                                    Id::unique(("vna viewport", i)),
                                ),
                                settings,
                            );
                        });
                    });
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use num_complex::Complex64 as C;

    fn point(hz: u32, db: f64) -> Point {
        Point {
            hz,
            s11: C::new(0., 0.1),
            s21: C::from_polar(10_f64.powf(db / 20.), 0.),
        }
    }
    #[test]
    fn nearest_peak_edges_interpolate_without_extrapolation() {
        let data = [-9., -5., -1., -5., -2.]
            .iter()
            .enumerate()
            .map(|(i, &db)| point(1000 + i as u32 * 100, db))
            .collect::<Vec<_>>();
        let band = passband(&data).unwrap();
        assert_eq!(band.peak, 2);
        assert!((band.left.unwrap() - 1125.).abs() < 1e-6);
        assert!((band.right.unwrap() - 1275.).abs() < 1e-6);
        assert!(passband(&data[..3]).unwrap().right.is_none());
    }
    #[test]
    fn delay_across_phase_wrap_and_missing_samples() {
        let mut data = vec![
            point(1_000_000, 0.),
            point(2_000_000, 0.),
            point(3_000_000, 0.),
        ];
        for p in &mut data {
            p.s21 = C::from_polar(1., -TAU * p.hz as f64 * 200e-9);
        }
        for i in 0..3 {
            assert!((delay(&data, i) - 200.).abs() < 1e-8);
        }
        data[1].s21 = C::default();
        assert!(delay(&data, 1).is_nan());
    }
    #[test]
    fn complex_reference_and_grid_changes() {
        let mut r = vec![point(10, -3.), point(20, -4.), point(30, -6.)];
        r[0].s21 *= C::i();
        r[1].s21 = C::default();
        let mut vna = Workspace {
            reference: Some(Arc::new(r.clone())),
            normalize: true,
            ..Default::default()
        };
        vna.rebuild(&r);
        assert!((vna.points(&r)[0].s21 - 1.).norm() < 1e-10);
        assert!(!vna.points(&r)[1].s21.is_finite());
        assert_eq!(vna.points(&r)[0].s11, r[0].s11);
        r[1].hz = 21;
        vna.rebuild(&r);
        assert!(!vna.normalize && !vna.compatible);
        let p = point(10, -6.);
        assert!((Metric::InsertionLoss.series(&[p]).values[0] - 6.).abs() < 1e-9);
        assert_eq!(Metric::ReturnLoss.series(&[p]).values[0], 20.);
        assert_eq!(Metric::ReflectionPhase.series(&[p]).values[0], 90.);
    }
}
