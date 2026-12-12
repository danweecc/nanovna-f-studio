use crate::device::{Console, Grid, Point};
use anyhow::{Context, Result, ensure};
use num_complex::Complex64 as C;

// Device one-port terms in the order returned by "data 2", "data 3" and "data 4".
#[derive(Clone, PartialEq)]
pub struct InstrumentCal {
    pub port: String,
    hz: Vec<u32>,
    terms: [Vec<C>; 3],
}

impl InstrumentCal {
    pub fn read(c: &mut dyn Console, port: &str) -> Result<Option<Self>> {
        let status = c.command("cal")?;
        if !status.split_whitespace().any(|s| s == "cal'ed") {
            return Ok(None);
        }
        let frequencies = c.command("frequencies")?;
        let hz: Vec<u32> = frequencies
            .lines()
            .map(str::parse)
            .collect::<Result<_, _>>()?;
        ensure!(
            hz.len() >= 2 && hz.windows(2).all(|w| w[0] < w[1]),
            "Invalid calibration frequency grid"
        );
        let mut terms: [Vec<C>; 3] = Default::default();
        for (i, term) in terms.iter_mut().enumerate() {
            for row in c.command(&format!("data {}", i + 2))?.lines() {
                let mut cols = row.split_whitespace();
                let z = C::new(
                    cols.next()
                        .context("Missing calibration real value")?
                        .parse()?,
                    cols.next()
                        .context("Missing calibration imaginary value")?
                        .parse()?,
                );
                ensure!(
                    cols.next().is_none() && z.is_finite(),
                    "Invalid S11 calibration coefficient"
                );
                term.push(z);
            }
            ensure!(
                term.len() == hz.len(),
                "Calibration terms and frequencies differ in length"
            );
        }
        ensure!(
            c.command("frequencies")? == frequencies && c.command("cal")? == status,
            "Instrument calibration changed during transfer"
        );
        Ok(Some(Self {
            port: port.into(),
            hz,
            terms,
        }))
    }
    pub fn covers(&self, g: Grid) -> bool {
        g.start >= self.hz[0] && g.stop <= self.hz[self.hz.len() - 1]
    }
    pub fn correct(&self, p: Point) -> Point {
        let i = self
            .hz
            .partition_point(|&f| f < p.hz)
            .clamp(1, self.hz.len() - 1);
        let t = (p.hz - self.hz[i - 1]) as f64 / (self.hz[i] - self.hz[i - 1]) as f64;
        let term = |k: usize| self.terms[k][i - 1] * (1. - t) + self.terms[k][i] * t;
        let delta = p.s11 - term(0);
        Point {
            s11: delta / (term(2) + term(1) * delta),
            ..p
        }
    }
}
