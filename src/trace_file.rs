use crate::device::Point;
use anyhow::{Context, Result, ensure};
use num_complex::Complex64 as C;
use std::{
    fs::File,
    io::{BufRead, BufReader, BufWriter, Write},
    path::Path,
};

pub fn load_csv(path: &Path) -> Result<Vec<Point>> {
    let mut lines = BufReader::new(File::open(path)?).lines();
    let header = lines.next().context("Empty CSV")??;
    let cols: Vec<_> = header
        .trim_start_matches('\u{feff}')
        .split(',')
        .map(str::trim)
        .collect();
    let col = |key: &str| {
        cols.iter()
            .position(|&name| name == key)
            .with_context(|| format!("Missing {key} column"))
    };
    let [f, r, i, tr, ti] = [
        col("frequency_hz")?,
        col("s11_real")?,
        col("s11_imag")?,
        col("s21_real")?,
        col("s21_imag")?,
    ];
    let mut data: Vec<Point> = vec![];
    for (n, line) in lines.enumerate() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let p = (|| -> Result<Point> {
            let row: Vec<_> = line.split(',').map(str::trim).collect();
            ensure!(row.len() == cols.len(), "Unexpected column count");
            let hz = row[f].parse()?;
            ensure!(
                data.last().is_none_or(|p| p.hz < hz),
                "Frequencies must increase"
            );
            let s21 = if row[tr].is_empty() && row[ti].is_empty() {
                C::new(f64::NAN, f64::NAN)
            } else {
                C::new(row[tr].parse()?, row[ti].parse()?)
            };
            Ok(Point {
                hz,
                s11: C::new(row[r].parse()?, row[i].parse()?),
                s21,
            })
        })()
        .with_context(|| format!("CSV row {}", n + 2))?;
        data.try_reserve(1)?;
        data.push(p);
    }
    ensure!(data.len() >= 2, "At least two samples required");
    Ok(data)
}
pub fn save_s1p(path: &Path, data: &[Point]) -> Result<()> {
    ensure!(
        data.iter().all(|p| p.s11.is_finite()),
        "Touchstone requires finite S11 at every frequency"
    );
    let mut out = BufWriter::new(File::create(path)?);
    writeln!(out, "! NanoVNA-F Studio\n# Hz S RI R 50")?;
    for p in data {
        writeln!(out, "{} {} {}", p.hz, p.s11.re, p.s11.im)?
    }
    out.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reopen_reflection_only_csv_and_export_touchstone() -> Result<()> {
        let dir = std::env::temp_dir().join(format!(
            "nanovna-trace-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
        std::fs::create_dir(&dir)?;
        let csv = dir.join("sweep.csv");
        let s1p = dir.join("antenna.s1p");
        let header = "frequency_hz,s11_real,s11_imag,s21_real,s21_imag";
        std::fs::write(&csv, format!("{header}\n50000,0.25,-0.5,,\n60000,0,0,,\n"))?;
        let mut data = load_csv(&csv)?;
        assert!(data[0].s21.re.is_nan());
        save_s1p(&s1p, &data)?;
        let exported = std::fs::read_to_string(&s1p)?;
        assert!(exported.contains("# Hz S RI R 50\n50000 0.25 -0.5\n60000 0 0\n"));
        data[1].s11.re = f64::NAN;
        assert!(save_s1p(&s1p, &data).is_err());
        assert_eq!(std::fs::read_to_string(&s1p)?, exported);
        std::fs::write(&csv, format!("{header}\n60000,0,0,,\n50000,0,0,,\n"))?;
        assert!(load_csv(&csv).is_err());
        std::fs::remove_file(csv)?;
        std::fs::remove_file(s1p)?;
        std::fs::remove_dir(dir)?;
        Ok(())
    }
}
