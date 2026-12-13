use crate::device::Point;
use anyhow::{Context, Result, ensure};
use num_complex::Complex64 as C;
use std::{
    fs::File,
    io::{BufRead, BufReader, BufWriter, Write},
    path::Path,
};

pub fn load(path: &Path) -> Result<Vec<Point>> {
    let s1p = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("s1p"));
    parse(BufReader::new(File::open(path)?), s1p)
}

// Studio exports five columns. The instrument stores one complex channel per file.
enum Columns {
    Reflection,
    Transmission,
    Studio([usize; 5], usize),
}

pub fn parse(reader: impl BufRead, s1p: bool) -> Result<Vec<Point>> {
    let mut data: Vec<Point> = Vec::new();
    let mut columns = None;
    let missing = C::new(f64::NAN, f64::NAN);
    for (n, line) in reader.lines().enumerate() {
        let line = line?;
        let text = line.trim_start_matches('\u{feff}').trim();
        let text = if s1p {
            text.split('!').next().unwrap_or("").trim()
        } else {
            text
        };
        if text.is_empty() {
            continue;
        }
        let Some(format) = &columns else {
            columns = Some(if s1p {
                let header = text.to_ascii_uppercase();
                let fields: Vec<_> = header.split_whitespace().collect();
                ensure!(
                    matches!(fields.as_slice(),["#","HZ","S","RI","R",v] if v.parse::<f64>()==Ok(50.)),
                    "Expected 50 Ω Touchstone in Hz, S RI format"
                );
                Columns::Reflection
            } else {
                let header = text.to_ascii_lowercase();
                let cols: Vec<_> = header.split(',').map(str::trim).collect();
                if cols == ["hz", "s21_real", "s21_imag"] {
                    Columns::Transmission
                } else {
                    let col = |key: &str| {
                        cols.iter()
                            .position(|&name| name == key)
                            .with_context(|| format!("Missing {key} column"))
                    };
                    Columns::Studio(
                        [
                            col("frequency_hz")?,
                            col("s11_real")?,
                            col("s11_imag")?,
                            col("s21_real")?,
                            col("s21_imag")?,
                        ],
                        cols.len(),
                    )
                }
            });
            continue;
        };
        let sample = (|| -> Result<Point> {
            let row: Vec<_> = if s1p {
                text.split_whitespace().collect()
            } else {
                text.split(',').map(str::trim).collect()
            };
            let pair = |a: usize, b: usize| -> Result<C> {
                let z = C::new(row[a].parse()?, row[b].parse()?);
                ensure!(z.is_finite(), "Non-finite measurement");
                Ok(z)
            };
            let (freq, s11, s21) = match *format {
                Columns::Reflection | Columns::Transmission => {
                    ensure!(row.len() == 3, "Expected frequency and two components");
                    let z = pair(1, 2)?;
                    if s1p {
                        (0, z, missing)
                    } else {
                        (0, missing, z)
                    }
                }
                Columns::Studio([f, r, i, tr, ti], len) => {
                    ensure!(row.len() == len, "Unexpected column count");
                    let transmission = if row[tr].is_empty() && row[ti].is_empty() {
                        missing
                    } else {
                        pair(tr, ti)?
                    };
                    (f, pair(r, i)?, transmission)
                }
            };
            let hz = row[freq].parse()?;
            ensure!(
                data.last().is_none_or(|p| p.hz < hz),
                "Frequencies must increase"
            );
            Ok(Point { hz, s11, s21 })
        })()
        .with_context(|| format!("Trace row {}", n + 1))?;
        data.try_reserve(1)?;
        data.push(sample);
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
    fn rejects_invalid_device_samples() {
        for input in [
            "# Hz S DB R 50\n1 0 0\n2 0 0",
            "# Hz S RI R 50\n1 0 0\n2 NaN 0",
            "# Hz S RI R 50\n1 0 0\n1 0 0",
            "# Hz S RI R 50\n1 0 0\n2 0",
        ] {
            assert!(parse(input.as_bytes(), true).is_err());
        }
        assert!(parse(&b"Hz,S21_real,S21_imag\n1,0,1\n2,0,inf"[..], false).is_err());
    }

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
        let mut data = load(&csv)?;
        assert!(data[0].s21.re.is_nan());
        save_s1p(&s1p, &data)?;
        let exported = std::fs::read_to_string(&s1p)?;
        assert!(exported.contains("# Hz S RI R 50\n50000 0.25 -0.5\n60000 0 0\n"));
        assert_eq!(load(&s1p)?[0].s11, data[0].s11);
        data[1].s11.re = f64::NAN;
        assert!(save_s1p(&s1p, &data).is_err());
        assert_eq!(std::fs::read_to_string(&s1p)?, exported);
        std::fs::write(&csv, format!("{header}\n60000,0,0,,\n50000,0,0,,\n"))?;
        assert!(load(&csv).is_err());
        std::fs::remove_file(csv)?;
        std::fs::remove_file(s1p)?;
        std::fs::remove_dir(dir)?;
        Ok(())
    }
}
