use crate::{
    device::Point,
    settings::{DisplaySettings, nearest},
};
use eframe::egui::*;
use num_complex::Complex64 as C;

#[derive(Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum View {
    Swr,
    Smith,
    S11,
    S21,
    Phase,
}
impl View {
    pub const ALL: [Self; 5] = [Self::Swr, Self::Smith, Self::S11, Self::S21, Self::Phase];
    pub fn title(self) -> &'static str {
        match self {
            Self::Swr => "SWR",
            Self::Smith => "Smith",
            Self::S11 => "S11 · dB",
            Self::S21 => "S21 · dB",
            Self::Phase => "S21 · phase",
        }
    }
    pub fn value(self, p: Point) -> f64 {
        match self {
            Self::Swr => {
                let r = p.s11.norm();
                if r < 1. {
                    (1. + r) / (1. - r)
                } else if r == 1. {
                    f64::INFINITY
                } else {
                    f64::NAN
                }
            }
            Self::Smith => p.s11.im,
            Self::S11 => 20. * p.s11.norm().log10(),
            Self::S21 => 20. * p.s21.norm().log10(),
            Self::Phase => p.s21.arg().to_degrees(),
        }
    }
}
pub fn swr_label(p: Point) -> String {
    let value = View::Swr.value(p);
    if value.is_nan() {
        format!("undefined (|S11| {:.4})", p.s11.norm())
    } else if value.is_infinite() {
        "∞".into()
    } else {
        format!("{value:.2}")
    }
}
pub fn compact_swr(p: Point) -> String {
    let v = View::Swr.value(p);
    if v.is_nan() {
        "—".into()
    } else if v.is_infinite() {
        "∞".into()
    } else if v >= 999_999.995 {
        format!("{v:.2e}")
    } else {
        format!("{v:.2}")
    }
}
// Usr/antenna.c draws the live trace in GOLD (RGB565 0xFE8A). Expand by bit replication.
pub const TRACE_YELLOW: Color32 = Color32::from_rgb(255, 211, 82);
pub fn marker_color(id: u32) -> Color32 {
    // M1–M7 follow antenna_marker_colors; Studio adds teal for M8.
    let colors: [u16; 8] = [
        0x5dff, 0xfca0, 0xb39f, 0x67d2, 0xfc58, 0xff8b, 0xffff, 0x069a,
    ];
    let c = colors[(id.saturating_sub(1) as usize) % colors.len()];
    let (r, g, b) = ((c >> 11) as u8, ((c >> 5) & 63) as u8, (c & 31) as u8);
    Color32::from_rgb(
        (r << 3) | (r >> 2),
        (g << 2) | (g >> 4),
        (b << 3) | (b >> 2),
    )
}
pub const GREEN: Color32 = Color32::from_rgb(91, 222, 179);
const GRID: Color32 = Color32::from_rgb(52, 65, 77);
const TEXT: Color32 = Color32::from_rgb(166, 183, 195);

pub fn cursor_text(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_gray(224)
    } else {
        Color32::from_gray(48)
    }
}

fn probe_text(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(255, 174, 146)
    } else {
        Color32::from_rgb(148, 54, 23)
    }
}

pub struct ProbeReading {
    location: String,
    swr: String,
    reflection: String,
    impedance: String,
    transmission: Option<String>,
    has_reflection: bool,
}

impl ProbeReading {
    fn new(p: Point, pin: Option<u32>) -> Self {
        let z = 50. * (1. + p.s11) / (1. - p.s11);
        let name = pin.map_or_else(|| "Probe".to_owned(), |id| format!("M{id}"));
        Self {
            location: format!("{name:<5} {:>11.6} MHz", p.hz as f64 / 1e6),
            swr: format!("SWR {:>9}", compact_swr(p)),
            reflection: format!("S11 {:>7.2} dB", View::S11.value(p)),
            impedance: format!("Z {:>8.2} {:+8.2}j Ω", z.re, z.im),
            has_reflection: p.s11.is_finite(),
            transmission: p.s21.is_finite().then(|| {
                format!(
                    "S21 {:>7.2} dB  {:>6.1}°",
                    View::S21.value(p),
                    View::Phase.value(p)
                )
            }),
        }
    }

    pub fn paint_footer(&self, ui: &Ui, gap: Rect, view: View) {
        if !gap.is_positive() {
            return;
        }
        let font = TextStyle::Monospace.resolve(ui.style());
        let color = probe_text(ui);
        let mut line = self.location.clone();
        let mut fitted = None;
        let metrics = match view {
            View::S21 | View::Phase if !self.has_reflection => {
                [self.transmission.as_deref(), None, None, None]
            }
            View::S21 | View::Phase => [
                self.transmission.as_deref(),
                Some(self.swr.as_str()),
                Some(self.reflection.as_str()),
                Some(self.impedance.as_str()),
            ],
            View::S11 => [
                Some(self.reflection.as_str()),
                Some(self.swr.as_str()),
                Some(self.impedance.as_str()),
                self.transmission.as_deref(),
            ],
            View::Smith => [
                Some(self.impedance.as_str()),
                Some(self.swr.as_str()),
                Some(self.reflection.as_str()),
                self.transmission.as_deref(),
            ],
            View::Swr => [Some(self.swr.as_str()), None, None, None],
        };
        for metric in std::iter::once(None).chain(metrics.into_iter().flatten().map(Some)) {
            if let Some(metric) = metric {
                line.push_str("   ·   ");
                line.push_str(metric);
            }
            let galley = ui
                .painter()
                .layout_no_wrap(line.clone(), font.clone(), color);
            if galley.size().x > gap.width() {
                break;
            }
            fitted = Some(galley);
        }
        if let Some(galley) = fitted {
            let pos = pos2(gap.left(), gap.center().y - galley.size().y * 0.5);
            ui.painter().galley(pos, galley, color);
        }
    }
}

pub struct Series {
    pub title: &'static str,
    pub unit: &'static str,
    pub values: Vec<f64>,
    pub bounds: Option<(f64, f64)>,
    pub phase: bool,
}
// Symmetric six-tap Lanczos window. Extend the end slopes across each
// segment boundary so a straight trace stays straight up to its endpoints.
fn sinc_path(line: &[[f64; 2]], steps: usize, smith: bool) -> Vec<[f64; 2]> {
    if line.len() < 3 || steps < 2 {
        return line.to_vec();
    }
    let weights: Vec<[f64; 6]> = (1..steps)
        .map(|k| {
            let t = k as f64 / steps as f64;
            let mut w = std::array::from_fn(|j| {
                let x = std::f64::consts::PI * (t + 2. - j as f64);
                (x.sin() / x) * ((x / 3.).sin() / (x / 3.))
            });
            let sum: f64 = w.iter().sum();
            for v in &mut w {
                *v /= sum;
            }
            w
        })
        .collect();
    let total = (line.len() - 1) * steps + 1;
    let mut out = Vec::with_capacity(total.min(16_384));
    let bucket = if total <= 16_384 {
        1
    } else {
        total.div_ceil(8192)
    };
    let mut samples = Vec::with_capacity(bucket);
    let mut emit = |point: [f64; 2]| {
        if bucket == 1 {
            out.push(point);
            return;
        }
        samples.push(point);
        if samples.len() == bucket {
            if out.is_empty() {
                out.push(samples[0]);
            }
            let mut low = 0;
            let mut high = 0;
            for i in 1..samples.len() {
                if samples[i][1] < samples[low][1] {
                    low = i;
                }
                if samples[i][1] >= samples[high][1] {
                    high = i;
                }
            }
            out.push(samples[low.min(high)]);
            if low != high {
                out.push(samples[low.max(high)]);
            }
            samples.clear();
        }
    };
    for (i, pair) in line.windows(2).enumerate() {
        let [a, b] = [pair[0], pair[1]];
        emit(a);
        for (k, w) in weights.iter().enumerate() {
            let t = (k + 1) as f64 / steps as f64;
            let mut point = std::array::from_fn(|d| a[d] + t * (b[d] - a[d]));
            for (j, weight) in w.iter().enumerate() {
                let offset = j as isize - 2;
                let idx = (i as isize + offset).clamp(0, line.len() as isize - 1) as usize;
                let distance = (i as isize + offset) - idx as isize;
                for d in (if smith { 0 } else { 1 })..2 {
                    let value = if distance == 0 {
                        line[idx][d]
                    } else {
                        let slope = if distance < 0 {
                            line[1][d] - line[0][d]
                        } else {
                            line[idx][d] - line[idx - 1][d]
                        };
                        line[idx][d] + distance as f64 * slope
                    };
                    // Interpolate the residual about this interval's straight line.
                    point[d] += weight * (value - (a[d] + offset as f64 * (b[d] - a[d])));
                }
            }
            emit(point);
        }
    }
    out.extend(samples);
    out.push(*line.last().unwrap());
    out
}

#[derive(Clone, Copy)]
struct AxisWindow {
    start: f64,
    end: f64,
}

impl AxisWindow {
    const FULL: Self = Self { start: 0., end: 1. };

    fn pan(self, delta: f64, limits: Self) -> Self {
        let span = self.end - self.start;
        let start =
            (self.start + delta * span).clamp(limits.start, (limits.end - span).max(limits.start));
        Self {
            start,
            end: start + span,
        }
    }

    fn zoom(self, pointer: f64, scroll: f32, minimum: f64) -> Self {
        self.zoom_within(pointer, scroll, minimum, Self::FULL)
    }
    fn zoom_within(self, pointer: f64, scroll: f32, minimum: f64, limits: Self) -> Self {
        let span = self.end - self.start;
        let next = (span * (-f64::from(scroll) / 180.).exp()).clamp(minimum, 1.);
        let start = (self.start + pointer.clamp(0., 1.) * (span - next))
            .clamp(limits.start, (limits.end - next).max(limits.start));
        Self {
            start,
            end: start + next,
        }
    }
}

pub struct Chart {
    pub frequency_range: Option<(u32, u32)>,
    pub series: Option<Series>,
    lines: Vec<Vec<[f64; 2]>>,
    sinc_segments: Vec<Vec<[f64; 2]>>,
    sinc_steps: usize,
    sinc_lines: std::sync::OnceLock<Vec<Vec<[f64; 2]>>>,
    flags: Vec<(u32, u32, bool)>,
    undefined: usize,
    infinite: usize,
    low: f64,
    high: f64,
}
impl Default for Chart {
    fn default() -> Self {
        Self {
            frequency_range: None,
            series: None,
            lines: vec![],
            sinc_segments: vec![],
            sinc_steps: 0,
            sinc_lines: Default::default(),
            flags: vec![],
            undefined: 0,
            infinite: 0,
            low: 0.,
            high: 1.,
        }
    }
}
impl Chart {
    pub fn prepare(points: &[Point], view: View) -> Self {
        Self::build(points, view, None)
    }
    pub fn from_series(points: &[Point], series: Series) -> Self {
        Self::build(points, View::S21, Some(series))
    }
    fn value(&self, view: View, p: Point, index: usize) -> f64 {
        self.series
            .as_ref()
            .map_or_else(|| view.value(p), |s| s.values[index])
    }
    fn build(points: &[Point], view: View, series: Option<Series>) -> Self {
        let mut chart = Self {
            frequency_range: points.first().zip(points.last()).map(|(a, b)| (a.hz, b.hz)),
            series,
            ..Default::default()
        };
        // Bound render geometry independently of acquisition size. Interpolate
        // original samples only; extrema retained by decimation are unevenly spaced.
        if points.len() >= 3 {
            let first = points[0].hz as f64;
            let step = (points.last().unwrap().hz as f64 - first) / (points.len() - 1) as f64;
            if step > 0.
                && points.windows(2).all(|p| p[0].hz < p[1].hz)
                && points
                    .iter()
                    .enumerate()
                    .all(|(i, p)| (p.hz as f64 - first - step * i as f64).abs() <= 1.)
            {
                chart.sinc_steps = (16_384 / points.len()).clamp(2, 32);
            }
        }
        let phase = view == View::Phase || chart.series.as_ref().is_some_and(|s| s.phase);
        let mut previous = f64::NAN;
        let mut line = Vec::new();
        let mut min = f64::INFINITY;
        let mut max = f64::NEG_INFINITY;
        // Retain each bucket's extrema in acquisition order for narrow resonances.
        let bucket = points.len().div_ceil(1800).max(1);
        let retain_native = bucket > 1 && (view != View::Smith || chart.sinc_steps >= 2);
        let mut native = Vec::new();
        for (block, chunk) in points.chunks(bucket).enumerate() {
            let mut flagged: [Option<(u32, u32)>; 2] = [None, None];
            let mut lo = None;
            let mut hi = None;
            let flush = |line: &mut Vec<[f64; 2]>,
                         lo: &mut Option<(usize, [f64; 2])>,
                         hi: &mut Option<(usize, [f64; 2])>| {
                if let (Some(a), Some(b)) = (lo.take(), hi.take()) {
                    let (a, b) = if a.0 <= b.0 { (a, b) } else { (b, a) };
                    line.push(a.1);
                    if a.0 != b.0 {
                        line.push(b.1)
                    }
                }
            };
            for (i, &p) in chunk.iter().enumerate() {
                let y = chart.value(view, p, block * bucket + i);
                if view == View::Swr && !y.is_finite() {
                    let range = flagged[usize::from(y.is_nan())].get_or_insert((p.hz, p.hz));
                    range.1 = p.hz;
                    if y.is_nan() {
                        chart.undefined += 1;
                    } else {
                        chart.infinite += 1;
                    }
                }
                let x = if view == View::Smith {
                    p.s11.re
                } else {
                    p.hz as f64
                };
                let gap = !x.is_finite() || !y.is_finite();
                if gap || (phase && (previous - y).abs() > 180.) {
                    if !native.is_empty() {
                        chart.sinc_segments.push(std::mem::take(&mut native));
                    }
                    flush(&mut line, &mut lo, &mut hi);
                    if !line.is_empty() {
                        chart.lines.push(std::mem::take(&mut line))
                    }
                }
                previous = y;
                if gap {
                    continue;
                }
                if retain_native {
                    native.push([x, y]);
                }
                min = min.min(y);
                max = max.max(y);
                if lo.is_none_or(|(_, q)| y < q[1]) {
                    lo = Some((i, [x, y]))
                }
                if hi.is_none_or(|(_, q)| y >= q[1]) {
                    hi = Some((i, [x, y]))
                }
            }
            flush(&mut line, &mut lo, &mut hi);
            for (index, range) in flagged.into_iter().enumerate() {
                if let Some((lo, hi)) = range {
                    chart.flags.push((lo, hi, index == 1))
                }
            }
        }
        if !line.is_empty() {
            chart.lines.push(line)
        }
        if !native.is_empty() {
            chart.sinc_segments.push(native);
        }
        if min <= max {
            let pad = ((max - min) * 0.06).max(0.01);
            chart.low = min - pad;
            chart.high = max + pad;
        }
        if view == View::Swr {
            chart.low = 1.;
            chart.high = chart.high.max(2.);
        }
        chart
    }
    pub fn readout(&self, index: usize, reference: Option<&Chart>) -> String {
        let Some(series) = &self.series else {
            return String::new();
        };
        let value = series.values[index];
        if !value.is_finite() {
            return "—".into();
        }
        let mut result = format!("{value:.3} {}", series.unit);
        if let Some(r) = reference.and_then(|chart| chart.series.as_ref()) {
            let other = r.values[index];
            if other.is_finite() {
                let mut delta = value - other;
                if series.phase {
                    delta = (delta + 180.).rem_euclid(360.) - 180.;
                }
                result.push_str(&format!("   Ref {other:.3}   Δ {delta:+.3}"));
            }
        }
        result
    }
    pub fn draw(
        &self,
        ui: &mut Ui,
        view: View,
        data: &[Point],
        marker: &mut usize,
        layer: (Option<&Chart>, Color32, Id),
        settings: &mut DisplaySettings,
    ) -> (Rect, Option<ProbeReading>) {
        let (baseline, color, zoom_id) = layer;
        let low = baseline.map_or(self.low, |b| self.low.min(b.low));
        let high = baseline.map_or(self.high, |b| self.high.max(b.high));
        let (low, high, log_scale) = if view == View::Swr {
            settings.scale.axis(low, high)
        } else {
            let bounds = self
                .series
                .as_ref()
                .and_then(|s| s.bounds)
                .unwrap_or((low, high));
            (bounds.0, bounds.1, false)
        };
        let height = ui.available_height().max(1.);
        let (canvas, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click_and_drag());
        let painter = ui.painter_at(canvas);
        painter.rect_filled(canvas, 8., Color32::from_rgb(17, 25, 34));
        let area = Rect::from_min_max(canvas.min + vec2(62., 22.), canvas.max - vec2(38., 36.));
        if area.width() < 20. || area.height() < 20. {
            return (canvas, None);
        }
        let text = |pos, align, label: String| {
            painter.text(pos, align, label, FontId::monospace(11.), TEXT);
        };
        let (x0, x1) = self
            .frequency_range
            .map(|(start, stop)| (start as f64, stop as f64))
            .unwrap_or((0., 1.));
        let swr_id = zoom_id.with((
            "swr",
            settings.scale.mode as u8,
            settings.scale.low.to_bits(),
            settings.scale.high.to_bits(),
        ));
        let span = x1 - x0;
        let usable = view != View::Smith && data.len() >= 2 && span > 0.;
        let minimum = 4. / (data.len().saturating_sub(1).max(4) as f64);
        let mut frequency = AxisWindow::FULL;
        if usable && let Some((left, right)) = ui.data(|d| d.get_temp::<(f64, f64)>(zoom_id)) {
            let width = ((right - left) / span).clamp(minimum, 1.);
            let start = ((left - x0) / span).clamp(0., 1. - width);
            frequency = AxisWindow {
                start,
                end: start + width,
            };
        }
        let mut swr = ui
            .data(|d| d.get_temp::<AxisWindow>(swr_id))
            .unwrap_or(AxisWindow::FULL);
        let bounds_id = swr_id.with("zoom base");
        let (base_low, base_high, base_log) = ui
            .data(|d| d.get_temp::<(f64, f64, bool)>(bounds_id))
            .unwrap_or((low, high, log_scale));
        // The preset defines the initial window; the trace defines how far it can pan.
        let axis_fraction = |value: f64| {
            if base_log {
                (value / base_low).ln() / (base_high / base_low).ln()
            } else {
                (value - base_low) / (base_high - base_low)
            }
        };
        let swr_limits = if view == View::Swr && usable {
            AxisWindow {
                start: axis_fraction(1.).min(0.).min(swr.start),
                end: axis_fraction(baseline.map_or(self.high, |b| self.high.max(b.high)))
                    .max(1.)
                    .max(swr.end),
            }
        } else {
            AxisWindow::FULL
        };
        if view != View::Smith
            && data.len() >= 2
            && let Some(pos) = response.hover_pos()
        {
            let frequency_axis =
                pos.y >= area.bottom() && (area.left()..=area.right()).contains(&pos.x);
            let swr_axis = view == View::Swr
                && pos.x <= area.left()
                && (area.top()..=area.bottom()).contains(&pos.y);
            if frequency_axis || swr_axis {
                let wheel = ui.input_mut(|i| std::mem::take(&mut i.smooth_scroll_delta.y));
                if wheel != 0. {
                    if frequency_axis {
                        let anchor = f64::from((pos.x - area.left()) / area.width());
                        frequency = frequency.zoom(anchor, wheel, minimum);
                    } else {
                        swr = swr.zoom_within(
                            f64::from((area.bottom() - pos.y) / area.height()),
                            wheel,
                            0.005,
                            swr_limits,
                        );
                    }
                }
            }
        }
        if response.secondary_clicked() && usable {
            frequency = AxisWindow::FULL;
            swr = AxisWindow::FULL;
            ui.data_mut(|d| {
                d.remove::<AxisWindow>(swr_id);
                d.remove::<(f64, f64, bool)>(bounds_id);
            });
        }
        let zoomed = usable && (frequency.start > 0. || frequency.end < 1.);
        let pan_swr =
            view == View::Swr && usable && swr.end - swr.start < swr_limits.end - swr_limits.start;
        let can_pan = zoomed || pan_swr;
        let panning = can_pan
            && response.dragged_by(PointerButton::Primary)
            && ui.input(|i| {
                i.pointer
                    .press_origin()
                    .is_some_and(|pos| area.contains(pos))
            });
        if panning {
            let delta = response.drag_delta();
            if zoomed {
                frequency = frequency.pan(-f64::from(delta.x / area.width()), AxisWindow::FULL);
            }
            if pan_swr {
                swr = swr.pan(f64::from(delta.y / area.height()), swr_limits);
            }
        }
        let (x0, x1) = (x0 + frequency.start * span, x0 + frequency.end * span);
        if usable {
            ui.data_mut(|d| {
                if zoomed {
                    d.insert_temp(zoom_id, (x0, x1));
                } else {
                    d.remove::<(f64, f64)>(zoom_id);
                }
            });
        }
        let vertical = view == View::Swr && (swr.start != 0. || swr.end != 1.);
        let (low, high, log_scale) = if vertical {
            ui.data_mut(|d| {
                d.insert_temp(swr_id, swr);
                *d.get_temp_mut_or_insert_with(bounds_id, || (low, high, log_scale))
            })
        } else {
            if view == View::Swr {
                ui.data_mut(|d| {
                    d.remove::<AxisWindow>(swr_id);
                    d.remove::<(f64, f64, bool)>(bounds_id);
                });
            }
            (low, high, log_scale)
        };
        let (low, high) = if vertical {
            let value = |f| {
                if log_scale {
                    low * (high / low).powf(f)
                } else {
                    low + (high - low) * f
                }
            };
            (value(swr.start), value(swr.end))
        } else {
            (low, high)
        };
        let fraction = |y: f64| {
            if log_scale {
                (y.max(low * 0.01).log10() - low.log10()) / (high.log10() - low.log10())
            } else {
                (y - low) / (high - low)
            }
        };
        let map = |p: [f64; 2]| {
            if view == View::Smith {
                let radius = area.width().min(area.height()) * 0.48;
                area.center() + vec2(p[0] as f32, -p[1] as f32) * radius
            } else {
                pos2(
                    area.left() + ((p[0] - x0) / (x1 - x0)) as f32 * area.width(),
                    area.bottom() - fraction(p[1]) as f32 * area.height(),
                )
            }
        };
        if view == View::Smith {
            let radius = area.width().min(area.height()) * 0.48;
            painter.circle_stroke(area.center(), radius, (1., TEXT));
            painter.line_segment([map([-1., 0.]), map([1., 0.])], (1., GRID));
            for r in [0.2, 0.5, 1., 2., 5.] {
                painter.circle_stroke(
                    map([r / (1. + r), 0.]),
                    radius / (1. + r) as f32,
                    (1., GRID),
                );
                for sign in [-1., 1.] {
                    let arc = (0..100)
                        .map(|i| {
                            let z = C::new(i as f64 / (100 - i) as f64, r * sign);
                            let g = (z - 1.) / (z + 1.);
                            map([g.re, g.im])
                        })
                        .chain([map([1., 0.])])
                        .collect();
                    painter.add(Shape::line(arc, (1., GRID)));
                }
            }
            text(area.left_bottom(), Align2::LEFT_TOP, "Z₀  50 Ω".into());
        } else {
            if self.frequency_range.is_some() && x1 > x0 {
                settings.bands.paint(&painter, area, x0, x1);
            }
            let divisions = if area.height() < 85. { 2 } else { 4 };
            for i in 0..=divisions {
                let f = i as f32 / divisions as f32;
                let y = area.bottom() - f * area.height();
                painter.line_segment([pos2(area.left(), y), pos2(area.right(), y)], (1., GRID));
                let label = if log_scale {
                    format!("{:.1}", low * (high / low).powf(f as f64))
                } else {
                    format!("{:.2}", low + (high - low) * f as f64)
                };
                text(pos2(area.left() - 6., y), Align2::RIGHT_CENTER, label);
            }
            let columns = ((area.width() / 105.).floor() as usize).clamp(1, 8).min(
                if self.frequency_range.is_some() {
                    (x1 - x0).max(1.) as usize
                } else {
                    8
                },
            );
            for i in 0..=columns {
                let f = i as f64 / columns as f64;
                let x = area.left() + f as f32 * area.width();
                painter.line_segment([pos2(x, area.top()), pos2(x, area.bottom())], (1., GRID));
                if self.frequency_range.is_some() {
                    let label = format!("{:.6}", (x0 + (x1 - x0) * f).round() / 1e6);
                    let label = label.trim_end_matches('0').trim_end_matches('.');
                    let align = if i == 0 {
                        Align2::LEFT_TOP
                    } else if i == columns {
                        Align2::RIGHT_TOP
                    } else {
                        Align2::CENTER_TOP
                    };
                    text(pos2(x, area.bottom() + 2.), align, label.into());
                }
            }
            text(
                pos2(area.center().x, area.bottom() + 17.),
                Align2::CENTER_TOP,
                "Frequency (MHz)".into(),
            );
        }
        let hover = response.hover_pos().filter(|pos| area.contains(*pos));
        if let Some(pos) = hover {
            ui.ctx().set_cursor_icon(if panning {
                CursorIcon::Grabbing
            } else {
                CursorIcon::Crosshair
            });
            let guides = painter.with_clip_rect(area);
            let stroke = Stroke::new(1., Color32::from_gray(156));
            for endpoints in [
                [pos2(area.left(), pos.y), pos2(area.right(), pos.y)],
                [pos2(pos.x, area.top()), pos2(pos.x, area.bottom())],
            ] {
                guides.extend(Shape::dashed_line(&endpoints, stroke, 5., 4.));
            }
        }
        if data.is_empty() {
            painter.text(
                area.center(),
                Align2::CENTER_CENTER,
                "Run a sweep to view measurements",
                FontId::proportional(17.),
                TEXT,
            );
            return (canvas, None);
        }
        if view == View::Swr && (log_scale || self.undefined > 0 || self.infinite > 0) {
            text(
                pos2(area.left(), canvas.top() + 3.),
                Align2::LEFT_TOP,
                format!(
                    "{}   ·   {} undefined   ·   {} infinite",
                    if log_scale { "Log SWR" } else { "Linear SWR" },
                    self.undefined,
                    self.infinite
                ),
            );
        }
        let trace = painter.with_clip_rect(area);
        for &(lo, hi, undefined) in &self.flags {
            let y = area.top() + if undefined { 3. } else { 7. };
            let start = map([lo as f64, high]).x;
            let end = map([hi as f64, high]).x;
            trace.line_segment(
                [pos2(start - 0.7, y), pos2(end + 0.7, y)],
                (
                    2.,
                    if undefined {
                        Color32::LIGHT_RED
                    } else {
                        Color32::GOLD
                    },
                ),
            );
        }
        for (chart, color) in baseline
            .into_iter()
            .map(|b| (b, crate::comparison::AMBER))
            .chain([(self, color)])
        {
            let detail;
            let lines = if zoomed
                && (frequency.end - frequency.start) * data.len() as f64 <= 16_384.
                && !chart.sinc_segments.is_empty()
            {
                detail = chart
                    .sinc_segments
                    .iter()
                    .filter_map(|line| {
                        let start = line.partition_point(|p| p[0] < x0).saturating_sub(1);
                        let stop = (line.partition_point(|p| p[0] <= x1) + 1).min(line.len());
                        if stop <= start || line[stop - 1][0] < x0 || line[start][0] > x1 {
                            return None;
                        }
                        let slice = &line[start..stop];
                        Some(if settings.sinc && chart.sinc_steps >= 2 {
                            sinc_path(slice, chart.sinc_steps, false)
                        } else {
                            slice.to_vec()
                        })
                    })
                    .collect::<Vec<_>>();
                &detail
            } else if settings.sinc && chart.sinc_steps >= 2 {
                chart.sinc_lines.get_or_init(|| {
                    let src = if chart.sinc_segments.is_empty() {
                        &chart.lines
                    } else {
                        &chart.sinc_segments
                    };
                    src.iter()
                        .map(|line| sinc_path(line, chart.sinc_steps, view == View::Smith))
                        .collect()
                })
            } else {
                &chart.lines
            };
            for line in lines {
                if line.len() == 1 {
                    trace.circle_filled(map(line[0]), 2., color);
                } else {
                    trace.add(Shape::line(
                        line.iter().copied().map(map).collect(),
                        (1.8, color),
                    ));
                }
            }
        }
        let coordinates = |i: usize| {
            let p = data[i];
            if view == View::Smith {
                [p.s11.re, p.s11.im]
            } else {
                [p.hz as f64, self.value(view, p, i)]
            }
        };
        let pointer_index = |pos: Pos2| -> Option<usize> {
            if view == View::Smith {
                data.iter()
                    .enumerate()
                    .filter(|(_, p)| p.s11.is_finite())
                    .min_by(|(a, _), (b, _)| {
                        map(coordinates(*a))
                            .distance_sq(pos)
                            .total_cmp(&map(coordinates(*b)).distance_sq(pos))
                    })
                    .map(|(i, _)| i)
            } else {
                let f = ((pos.x - area.left()) / area.width()).clamp(0., 1.) as f64;
                nearest(data, (x0 + (x1 - x0) * f).round() as u32)
            }
        };
        let mut pin_hit = None;
        for pin in settings
            .pins
            .iter()
            .filter(|p| !settings.hide_markers && !p.disabled && p.hz != 0)
        {
            let Some(i) = nearest(data, pin.hz) else {
                continue;
            };
            if view != View::Smith && !(x0..=x1).contains(&(data[i].hz as f64)) {
                continue;
            }
            let xy = coordinates(i);
            let pos = if xy.iter().all(|v| v.is_finite()) {
                map(xy)
            } else if view != View::Smith {
                pos2(map([xy[0], high]).x, area.top())
            } else {
                continue;
            };
            if !area.contains(pos) && view == View::Smith {
                continue;
            }
            let pos = area.clamp(pos);
            let anchor = pos2(
                (pos.x + 5.).min(area.right() - 32.),
                (pos.y - 18.).max(area.top()),
            );
            let rect = trace.text(
                anchor,
                Align2::LEFT_TOP,
                format!("M{}", pin.id),
                FontId::monospace(12.),
                marker_color(pin.id),
            );
            trace.circle_stroke(pos, 5., (1.8, marker_color(pin.id)));
            if hover.is_some_and(|h| pos.distance(h) < 10. || rect.expand(3.).contains(h)) {
                pin_hit = Some((i, pin.id));
            }
        }
        if (response.clicked_by(PointerButton::Primary)
            || (!can_pan && ui.input(|i| i.pointer.primary_down())))
            && let Some(pos) = response
                .interact_pointer_pos()
                .filter(|p| area.contains(*p))
            && let Some(i) = pin_hit.map(|v| v.0).or_else(|| pointer_index(pos))
        {
            if *marker != i {
                ui.ctx().request_repaint();
            }
            *marker = i;
            if response.double_clicked() {
                settings.pin(data[i].hz);
                settings.find_markers(data);
            }
        }
        let probe = hover
            .and_then(|pos| pin_hit.map(|v| v.0).or_else(|| pointer_index(pos)))
            .map(|i| {
                let p = data[i];
                let reading = ProbeReading::new(p, pin_hit.map(|(_, id)| id));
                response.on_hover_ui_at_pointer(|ui| {
                    settings.bands.describe(ui, p.hz);
                    let ink = probe_text(ui);
                    ui.label(RichText::new(&reading.location).strong().color(ink));
                    if let Some(series) = &self.series {
                        ui.colored_label(
                            ink,
                            format!("{}  {}", series.title, self.readout(i, baseline)),
                        );
                    }
                    ui.style_mut().override_font_id =
                        Some(TextStyle::Monospace.resolve(ui.style()));
                    if !reading.has_reflection {
                        if let Some(s21) = &reading.transmission {
                            ui.colored_label(ink, s21);
                        }
                    } else if view == View::Swr {
                        ui.colored_label(ink, &reading.swr);
                    } else {
                        ui.colored_label(
                            ink,
                            format!("{}   ·   {}", reading.swr, reading.reflection),
                        );
                        ui.colored_label(ink, &reading.impedance);
                        if let Some(s21) = &reading.transmission {
                            ui.colored_label(ink, s21);
                        }
                    }
                });
                reading
            });
        let xy = coordinates(*marker);
        if view != View::Smith {
            let x = map([xy[0], high]).x;
            trace.line_segment([pos2(x, area.top()), pos2(x, area.bottom())], (1., TEXT));
        }
        if xy.iter().all(|x| x.is_finite()) {
            trace.circle_filled(map(xy), 4., Color32::WHITE);
        }
        (canvas, probe)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wheel_over_axis_changes_only_its_grid_labels() {
        let data: Vec<_> = (0..101)
            .map(|i| Point {
                hz: 1_000_000 + i * 10_000,
                s11: C::new(0.2, 0.),
                s21: C::default(),
            })
            .collect();
        let next: Vec<_> = data
            .iter()
            .step_by(2)
            .copied()
            .map(|mut p| {
                p.s11 = C::new(0.93, 0.);
                p
            })
            .collect();
        let ctx = Context::default();
        let mut area = Rect::NOTHING;
        let mut frame = |events, samples: &[Point]| {
            let chart = Chart::prepare(samples, View::Swr);
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600., 400.))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    area = chart
                        .draw(
                            ui,
                            View::Swr,
                            samples,
                            &mut 0,
                            (None, TRACE_YELLOW, Id::unique("test chart")),
                            &mut DisplaySettings::default(),
                        )
                        .0;
                },
            );
            out.textures_delta.clear();
            let mut x = Vec::new();
            let mut y = Vec::new();
            for shape in out.shapes {
                if let Shape::Text(t) = shape.shape {
                    let label = t.galley.text().to_owned();
                    if label.parse::<f64>().is_ok() {
                        if t.pos.y > area.bottom() - 36. {
                            x.push(label);
                        } else {
                            y.push(label);
                        }
                    }
                }
            }
            (x, y)
        };
        let baseline = frame(vec![], &data);
        let wheel = |p| {
            vec![
                Event::PointerMoved(p),
                Event::MouseWheel {
                    unit: MouseWheelUnit::Point,
                    delta: vec2(0., 100.),
                    modifiers: Default::default(),
                    phase: TouchPhase::Move,
                    source: MouseWheelSource::Unknown,
                },
            ]
        };
        let frequency = frame(wheel(pos2(280., 382.)), &data);
        assert_ne!(frequency.0, baseline.0);
        assert_eq!(frequency.1, baseline.1);
        let swr = frame(wheel(pos2(45., 190.)), &data);
        assert_eq!(swr.0, frequency.0);
        assert_ne!(swr.1, frequency.1);
        let renewed = frame(vec![Event::PointerMoved(pos2(280., 180.))], &next);
        assert_eq!(renewed, swr);
        let point = pos2(280., 180.);
        frame(
            vec![
                Event::PointerMoved(point),
                Event::PointerButton {
                    pos: point,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                },
            ],
            &next,
        );
        let moved = frame(vec![Event::PointerMoved(point + vec2(35., 20.))], &next);
        assert_ne!(moved.0, renewed.0);
        assert_ne!(moved.1, renewed.1);
        let pos = point + vec2(35., 20.);
        let button = |button, pressed| Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: Default::default(),
        };
        frame(vec![button(PointerButton::Primary, false)], &data);
        frame(vec![button(PointerButton::Secondary, true)], &data);
        let reset = frame(vec![button(PointerButton::Secondary, false)], &data);
        assert_eq!(reset, baseline);
        assert_eq!(frame(vec![], &data), baseline);
    }

    #[test]
    fn drag_from_full_preset_reveals_high_swr() {
        for mode in [
            crate::settings::ScaleMode::Linear,
            crate::settings::ScaleMode::Log,
        ] {
            let data = [2., 75.]
                .into_iter()
                .enumerate()
                .map(|(i, swr)| Point {
                    hz: 1_000_000 + i as u32 * 1000,
                    s11: C::new((swr - 1.) / (swr + 1.), 0.),
                    s21: C::default(),
                })
                .collect::<Vec<_>>();
            let chart = Chart::prepare(&data, View::Swr);
            let ctx = Context::default();
            let mut settings = DisplaySettings::default();
            settings.scale = crate::settings::Scale {
                mode,
                low: 1.,
                high: 20.,
            };
            let mut frame = |events| {
                let mut out = ctx.run_ui(
                    RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600., 400.))),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        chart.draw(
                            ui,
                            View::Swr,
                            &data,
                            &mut 0,
                            (None, TRACE_YELLOW, Id::unique("pan beyond preset")),
                            &mut settings,
                        );
                    },
                );
                out.textures_delta.clear();
                out.shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        Shape::Text(t) if t.pos.x < 60. => t.galley.text().parse::<f64>().ok(),
                        _ => None,
                    })
                    .fold(0., f64::max)
            };
            assert_eq!(frame(vec![]), 20.);
            let start = pos2(250., 100.);
            frame(vec![
                Event::PointerMoved(start),
                Event::PointerButton {
                    pos: start,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                },
            ]);
            assert!(frame(vec![Event::PointerMoved(start + vec2(0., 120.))]) > 20.);
        }
    }
    #[test]
    fn axis_zoom_anchors_at_pointer_and_stops_at_five_samples() {
        for anchor in [0., 0.32, 1.] {
            let min = 4. / 500.;
            let mut window = AxisWindow::FULL.zoom(anchor, 40., min);
            assert!((window.start + anchor * (window.end - window.start) - anchor).abs() < 1e-10);
            for _ in 0..100 {
                window = window.zoom(anchor, 120., min);
            }
            assert_eq!(
                (window.end * 500.).round() - (window.start * 500.).round() + 1.,
                5.
            );
            assert!(window.start >= 0. && window.end <= 1.);
            let full = window.zoom(anchor, -10000., min);
            assert_eq!((full.start, full.end), (0., 1.));
        }
    }

    #[test]
    fn probe_footer_uses_only_the_available_gap() {
        let reading = ProbeReading::new(
            Point {
                hz: 14_100_000,
                s11: C::new(0.2, 0.),
                s21: C::new(0.5, 0.),
            },
            Some(3),
        );
        for width in [20., 340., 1000.] {
            let ctx = Context::default();
            let gap = Rect::from_min_size(pos2(100., 60.), vec2(width, 30.));
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200., 300.))),
                    ..Default::default()
                },
                |ui| reading.paint_footer(ui, gap, View::Swr),
            );
            out.textures_delta.clear();
            let label = out.shapes.iter().find_map(|shape| match &shape.shape {
                Shape::Text(t) => Some(t),
                _ => None,
            });
            if width == 20. {
                assert!(label.is_none());
                continue;
            }
            let label = label.unwrap();
            assert!(gap.contains_rect(label.visual_bounding_rect()));
            let text = label.galley.text();
            assert!(
                text.starts_with("M3") && text.contains("14.100000 MHz") && text.contains("1.50")
            );
            assert!(!text.contains("S11"));
            assert!(!text.contains("S21") && !text.contains("Z "));
        }
    }

    #[test]
    fn crosshair_follows_hover_without_selecting_a_sample() {
        let samples = [1_000_000, 2_000_000].map(|hz| Point {
            hz,
            s11: C::new(0.2, 0.),
            s21: C::default(),
        });
        let chart = Chart::prepare(&samples, View::Swr);
        let ctx = Context::default();
        let mut marker = 0;
        let mut settings = DisplaySettings::default();
        let inside = pos2(320., 100.);
        let click = |pressed| Event::PointerButton {
            pos: inside,
            button: PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        for (events, over, selected) in [
            (vec![], false, 0),
            (vec![Event::PointerMoved(inside)], true, 0),
            (vec![click(true)], true, 1),
            (vec![click(false)], true, 1),
            (vec![Event::PointerMoved(pos2(5., 5.))], false, 1),
        ] {
            let mut out = ctx.run_ui(
                RawInput {
                    events,
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400., 240.))),
                    ..Default::default()
                },
                |ui| {
                    chart.draw(
                        ui,
                        View::Swr,
                        &samples,
                        &mut marker,
                        (None, TRACE_YELLOW, Id::unique("test chart")),
                        &mut settings,
                    );
                },
            );
            out.textures_delta.clear();
            assert_eq!(
                out.platform_output.cursor_icon == CursorIcon::Crosshair,
                over
            );
            assert_eq!(marker, selected);
        }
    }

    #[test]
    fn frequency_labels_fit_the_png_crop_before_and_after_a_sweep() {
        let data = [50_000, 1_000_000_000].map(|hz| Point {
            hz,
            s11: C::new(0.2, 0.),
            s21: C::default(),
        });
        for samples in [&data[..0], &data[..]] {
            for width in [360., 1200.] {
                let ctx = Context::default();
                let mut chart = Chart::prepare(samples, View::Swr);
                if samples.is_empty() {
                    chart.frequency_range = Some((50_000, 1_000_000_000));
                }
                let mut crop = Rect::NOTHING;
                let mut output = ctx.run_ui(
                    RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 320.))),
                        ..Default::default()
                    },
                    |ui| {
                        (crop, _) = chart.draw(
                            ui,
                            View::Swr,
                            samples,
                            &mut 0,
                            (None, TRACE_YELLOW, Id::unique("test chart")),
                            &mut DisplaySettings::default(),
                        );
                    },
                );
                output.textures_delta.clear();
                for label in ["0.05", "1000", "Frequency (MHz)"] {
                    assert!(output.shapes.iter().any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.text()==label && crop.intersect(s.clip_rect).contains_rect(t.visual_bounding_rect()))), "Missing or clipped {label} at {width}");
                }
            }
        }
    }

    #[test]
    fn sinc_hits_samples_and_preserves_a_straight_trace() {
        let line = [[0., 2.], [1., 4.], [2., 6.], [3., 8.]];
        let path = sinc_path(&line, 8, false);
        for (i, point) in path.iter().enumerate() {
            assert_eq!(point[0], i as f64 / 8.);
            assert!((point[1] - (2. + 2. * point[0])).abs() < 1e-12);
        }
        let peak = [[0., 0.], [1., 1.], [2., 0.], [3., 0.]];
        let curve = sinc_path(&peak, 8, false);
        assert_eq!(curve.iter().step_by(8).copied().collect::<Vec<_>>(), peak);
        assert!((curve[4][1] - 0.5).abs() > 0.01);
    }

    #[test]
    fn sinc_uses_measured_segments_and_respects_phase_wraps() {
        let points = [170_f64, 175., -178., -160., f64::NAN, 15., 35.]
            .into_iter()
            .enumerate()
            .map(|(i, deg)| Point {
                hz: 100 + i as u32 * 10,
                s11: C::default(),
                s21: C::from_polar(1., deg.to_radians()),
            })
            .collect::<Vec<_>>();
        let chart = Chart::prepare(&points, View::Phase);
        assert!(chart.sinc_steps > 1);
        assert_eq!(
            chart.lines.iter().map(Vec::len).collect::<Vec<_>>(),
            [2, 2, 2]
        );
        let mut uneven = points;
        uneven[2].hz += 4;
        assert_eq!(Chart::prepare(&uneven, View::Phase).sinc_steps, 0);
        let many = (0..9000)
            .map(|i| Point {
                hz: i + 100,
                s11: C::new(0.25, 0.),
                s21: C::default(),
            })
            .collect::<Vec<_>>();
        let dense = Chart::prepare(&many, View::Swr);
        assert_eq!(dense.sinc_segments[0].len(), many.len());
        let path = sinc_path(&dense.sinc_segments[0], dense.sinc_steps, false);
        assert!(path.len() <= 16388);
        assert_eq!(path.first().unwrap()[0], 100.);
        assert_eq!(path.last().unwrap()[0], 9099.);
    }

    #[test]
    fn swr_near_unity_has_a_physical_axis_and_explicit_overrange() {
        let p = |hz, re| Point {
            hz,
            s11: C::new(re, 0.),
            s21: C::default(),
        };
        let points = [p(1, 0.), p(2, 0.99999), p(3, 1.), p(4, 1.1)];
        let chart = Chart::prepare(&points, View::Swr);
        assert_eq!((chart.low, chart.infinite, chart.undefined), (1., 1, 1));
        assert!(chart.high > View::Swr.value(points[1]));
        assert_eq!(View::Swr.value(points[0]), 1.);
        assert!(swr_label(points[3]).contains("undefined"));
    }
}
