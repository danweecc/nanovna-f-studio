use crate::device::Point;
use num_complex::Complex64 as C;

#[derive(Default)]
pub struct Calibration {
    pub standards: [Option<Vec<C>>; 4],
    pub enabled: bool,
}

impl Calibration {
    pub fn capture(&mut self, slot: usize, raw: &[Point]) {
        self.standards[slot] = Some(
            raw.iter()
                .map(|p| if slot == 3 { p.s21 } else { p.s11 })
                .collect(),
        );
    }
    pub fn reflection_ready(&self) -> bool {
        self.standards[..3].iter().all(Option::is_some)
    }
    pub fn apply(&self, raw: &[Point]) -> Vec<Point> {
        let [open, short, load, thru] = &self.standards;
        raw.iter()
            .enumerate()
            .map(|(i, p)| {
                let mut p = *p;
                if let (Some(o), Some(s), Some(l)) = (open, short, load) {
                    // Invert the one-port error model using ideal +1, -1 and 0 standards.
                    let a = o[i] - l[i];
                    let b = s[i] - l[i];
                    let m = p.s11 - l[i];
                    p.s11 = m * (a - b) / (m * (a + b) - 2. * a * b);
                }
                if let Some(t) = thru {
                    p.s21 /= t[i]
                }
                p
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn removes_complex_one_port_errors_and_thru_tracking() {
        let drift = C::new(0.035, -0.011);
        let tracking = C::new(0.84, 0.072);
        let source_match = C::new(0.12, -0.091);
        let transmission = C::new(0.51, -0.32);
        let measured = |g: C, t: C| Point {
            hz: 50_000,
            s11: drift + tracking * g / (1. - source_match * g),
            s21: t * transmission,
        };
        let mut c = Calibration::default();
        for (i, g) in [1., -1., 0., 0.].into_iter().enumerate() {
            c.capture(i, &[measured(g.into(), 1.0.into())])
        }
        let g = C::new(0.081, 0.279);
        let t = C::new(-0.21, 0.993);
        let result = c.apply(&[measured(g, t)])[0];
        assert!((result.s11 - g).norm() < 1e-12 && (result.s21 - t).norm() < 1e-12);
    }
}
