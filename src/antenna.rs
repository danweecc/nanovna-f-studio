use crate::{chart::View, device::Point, settings::nearest};
use eframe::egui::{Align, Layout, Ui, UiBuilder};

#[derive(Default)]
pub struct Summary {
    best: Option<usize>,
    resonance: Option<f64>,
    width: Option<f64>,
}
impl Summary {
    pub fn analyze(data: &[Point]) -> Self {
        let Some(best) = (0..data.len())
            .filter(|&i| View::Swr.value(data[i]).is_finite())
            .min_by(|&i, &j| data[i].s11.norm_sqr().total_cmp(&data[j].s11.norm_sqr()))
        else {
            return Self::default();
        };
        let reactance = |p: Point| (50. * (1. + p.s11) / (1. - p.s11)).im;
        let distance = |hz: f64| (hz - data[best].hz as f64).abs();
        let resonance = data
            .windows(2)
            .filter_map(|pair| {
                let a = reactance(pair[0]);
                let b = reactance(pair[1]);
                if !a.is_finite() || !b.is_finite() {
                    return None;
                }
                if a == 0. && b == 0. {
                    return None;
                }
                if a * b > 0. {
                    return None;
                }
                Some(pair[0].hz as f64 + (pair[1].hz - pair[0].hz) as f64 * a / (a - b))
            })
            .min_by(|&a, &b| distance(a).total_cmp(&distance(b)));
        let edge = |step: isize| -> Option<f64> {
            let mut i = best;
            let threshold = 1. / 3.;
            while let Some(j) = i.checked_add_signed(step).filter(|&j| j < data.len()) {
                let a = data[i].s11.norm();
                let b = data[j].s11.norm();
                if a > threshold || !b.is_finite() {
                    return None;
                }
                if b > threshold {
                    let t = (threshold - a) / (b - a);
                    return Some(data[i].hz as f64 * (1. - t) + data[j].hz as f64 * t);
                }
                i = j;
            }
            None
        };
        let width = edge(-1).zip(edge(1)).map(|(a, b)| b - a);
        Self {
            best: Some(best),
            resonance,
            width,
        }
    }
    /// Add the antenna readings to the cursor's wrapping row.
    pub fn show(&self, ui: &mut Ui, data: &[Point], marker: &mut usize) -> f32 {
        let Some(i) = self.best else {
            return ui.available_size_before_wrap().x;
        };
        let minimum = format!(
            "Min SWR {:.2} at {:.6} MHz",
            View::Swr.value(data[i]),
            data[i].hz as f64 / 1e6
        );
        let resonance = self
            .resonance
            .map(|hz| (format!("X = 0 at {:.6} MHz", hz / 1e6), hz));
        let bandwidth = self
            .width
            .map(|width| format!("2:1 BW {:.3} kHz", width / 1e3));
        let readings = |ui: &mut Ui| {
            let mut selected = ui.small_button(&minimum).clicked().then_some(i);
            if let Some((label,hz)) = &resonance
                && ui.small_button(label).on_hover_text("Interpolated reactance zero nearest the best match. Select the closest sample.").clicked()
            {
                selected = nearest(data,hz.round() as u32);
            }
            if let Some(label) = &bandwidth {
                ui.label(label);
            }
            selected
        };
        let mut measure = ui.new_child(
            UiBuilder::new()
                .id_salt("antenna_readout_width")
                .layout(Layout::left_to_right(Align::Center))
                .invisible()
                .sizing_pass(),
        );
        readings(&mut measure);
        let space = ui.available_size_before_wrap().x - measure.min_size().x;
        if space > 0.0 {
            ui.add_space(space.floor());
        }
        if let Some(index) = readings(ui) {
            *marker = index;
        }
        (space - ui.spacing().item_spacing.x).max(0.)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use num_complex::Complex64 as C;
    #[test]
    fn summary_fits_the_cursor_row_and_wraps_on_small_windows() {
        let data = [Point {
            hz: 14_100_000,
            s11: C::new(0.2, 0.),
            s21: C::default(),
        }];
        let summary = Summary {
            best: Some(0),
            resonance: Some(14_100_000.),
            width: Some(20_000.),
        };
        for wide in [true, false] {
            eframe::egui::__run_test_ui(|ui| {
                ui.set_width(if wide { 1100. } else { 250. });
                ui.horizontal_wrapped(|ui| {
                    let right = ui.max_rect().right();
                    let cursor = ui.strong("Cursor   14.100000 MHz   SWR 1.500").rect;
                    summary.show(ui, &data, &mut 0);
                    let bounds = ui.min_rect();
                    assert!(bounds.right() <= right + 1.);
                    if wide {
                        assert!((bounds.right() - right).abs() <= 1.);
                        assert!(bounds.bottom() <= cursor.bottom() + 5.);
                    } else {
                        assert!(bounds.bottom() > cursor.bottom() + 5.);
                    }
                });
            });
        }
    }
    #[test]
    fn zero_reactance_and_bounded_match() {
        let data = [-0.5, 0., 0.5]
            .iter()
            .enumerate()
            .map(|(i, &x)| Point {
                hz: 1000 + 300 * i as u32,
                s11: C::new(0., x),
                s21: C::default(),
            })
            .collect::<Vec<_>>();
        let summary = Summary::analyze(&data);
        assert_eq!(summary.best, Some(1));
        assert_eq!(summary.resonance, Some(1300.));
        assert!((summary.width.unwrap() - 400.).abs() < 1e-7);
        assert!(Summary::analyze(&data[..2]).width.is_none());
    }
}
