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
        format!("{value:.3}")
    }
}
// Usr/antenna.c draws the live trace in GOLD (RGB565 0xFE8A). Expand by bit replication.
pub const TRACE_YELLOW: Color32 = Color32::from_rgb(255, 211, 82);
pub fn marker_color(id: u32) -> Color32 {
    // antenna_marker_colors from the firmware, in M1 through M7 order.
    let colors: [u16; 7] = [0x5dff, 0xfca0, 0xb39f, 0x67d2, 0xfc58, 0xff8b, 0xffff];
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

pub struct Series {
    pub title: &'static str,
    pub unit: &'static str,
    pub values: Vec<f64>,
    pub bounds: Option<(f64, f64)>,
    pub phase: bool,
}
pub struct Chart {
    pub series: Option<Series>,
    lines: Vec<Vec<[f64; 2]>>,
    flags: Vec<(u32, u32, bool)>,
    undefined: usize,
    infinite: usize,
    low: f64,
    high: f64,
}
impl Default for Chart {
    fn default() -> Self {
        Self {
            series: None,
            lines: vec![],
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
            series,
            ..Default::default()
        };
        let phase = view == View::Phase || chart.series.as_ref().is_some_and(|s| s.phase);
        let mut previous = f64::NAN;
        let mut line = Vec::new();
        let mut min = f64::INFINITY;
        let mut max = f64::NEG_INFINITY;
        // Retain each bucket's extrema in acquisition order for narrow resonances.
        let bucket = points.len().div_ceil(1800).max(1);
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
                    flush(&mut line, &mut lo, &mut hi);
                    if !line.is_empty() {
                        chart.lines.push(std::mem::take(&mut line))
                    }
                }
                previous = y;
                if gap {
                    continue;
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
        layer: (Option<&Chart>, Color32),
        settings: &mut DisplaySettings,
    ) {
        let (baseline, color) = layer;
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
        let height = if self.series.is_some() {
            ui.available_height().max(110.)
        } else {
            (ui.available_height() - 52.).max(140.)
        };
        let (canvas, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click_and_drag());
        let painter = ui.painter_at(canvas);
        painter.rect_filled(canvas, 8., Color32::from_rgb(17, 25, 34));
        let area = Rect::from_min_max(canvas.min + vec2(62., 22.), canvas.max - vec2(38., 36.));
        if area.width() < 20. || area.height() < 20. {
            return;
        }
        let text = |pos, align, label: String| {
            painter.text(pos, align, label, FontId::monospace(11.), TEXT);
        };
        let (x0, x1) = data
            .first()
            .zip(data.last())
            .map(|(a, b)| (a.hz as f64, b.hz as f64))
            .unwrap_or((0., 1.));
        let fraction = |y: f64| {
            if log_scale {
                (y.log10() - low.log10()) / (high.log10() - low.log10())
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
            if !data.is_empty() {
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
            let columns = if area.width() < 440. { 2 } else { 4 };
            for i in 0..=columns {
                let f = i as f32 / columns as f32;
                let x = area.left() + f * area.width();
                painter.line_segment([pos2(x, area.top()), pos2(x, area.bottom())], (1., GRID));
                if !data.is_empty() {
                    text(
                        pos2(x, area.bottom() + 7.),
                        Align2::CENTER_TOP,
                        format!("{:.4} MHz", (x0 + (x1 - x0) * f as f64) / 1e6),
                    )
                }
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
            return;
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
            for line in &chart.lines {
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
        let hover = response.hover_pos().filter(|p| area.contains(*p));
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
        for pin in settings.pins.iter().filter(|p| !p.disabled && p.hz != 0) {
            let Some(i) = nearest(data, pin.hz) else {
                continue;
            };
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
        if let Some(pos) = response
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
        if let Some(pos) = hover
            && let Some(i) = pin_hit.map(|v| v.0).or_else(|| pointer_index(pos))
        {
            let p = data[i];
            let z = 50. * (1. + p.s11) / (1. - p.s11);
            response.on_hover_ui_at_pointer(|ui| {
                settings.bands.describe(ui, p.hz);
                ui.strong(format!(
                    "{}   {:.6} MHz",
                    pin_hit
                        .map(|(_, id)| format!("M{id}"))
                        .unwrap_or_else(|| "Probe".into()),
                    p.hz as f64 / 1e6
                ));
                if let Some(series) = &self.series {
                    ui.colored_label(
                        color,
                        format!("{}  {}", series.title, self.readout(i, baseline)),
                    );
                }
                ui.label(format!(
                    "SWR {}   ·   S11 {:.2} dB",
                    swr_label(p),
                    View::S11.value(p)
                ));
                ui.label(format!("Z  {:.2} {:+.2}j Ω", z.re, z.im));
                if p.s21.is_finite() {
                    ui.label(format!(
                        "S21 {:.2} dB   {:.1}°",
                        View::S21.value(p),
                        View::Phase.value(p)
                    ));
                }
            });
        }
        let xy = coordinates(*marker);
        if view != View::Smith {
            let x = map([xy[0], high]).x;
            trace.line_segment([pos2(x, area.top()), pos2(x, area.bottom())], (1., TEXT));
        }
        if xy.iter().all(|x| x.is_finite()) {
            trace.circle_filled(map(xy), 4., Color32::WHITE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
