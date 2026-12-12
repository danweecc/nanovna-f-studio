use crate::{chart::View, device::Point, settings::nearest};
use eframe::egui::Ui;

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
    pub fn show(&self, ui: &mut Ui, data: &[Point], marker: &mut usize) {
        let Some(i) = self.best else {
            return;
        };
        ui.horizontal_wrapped(|ui|{
            if ui.small_button(format!("Min SWR {:.3} at {:.6} MHz",View::Swr.value(data[i]),data[i].hz as f64/1e6)).clicked(){*marker=i;}
            if let Some(hz)=self.resonance && ui.small_button(format!("X = 0 at {:.6} MHz",hz/1e6)).on_hover_text("Interpolated reactance zero nearest the best match. Select the closest sample.").clicked(){
                *marker=nearest(data,hz.round() as u32).unwrap_or(i);
            }
            if let Some(width)=self.width{ui.label(format!("2:1 BW {:.3} kHz",width/1e3));}
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use num_complex::Complex64 as C;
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
