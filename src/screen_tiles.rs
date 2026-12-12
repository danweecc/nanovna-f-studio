use anyhow::{Context, Result, ensure};
use image::{Rgb, RgbImage};
use std::io::{BufRead, BufReader, Cursor, Read};

pub enum Codecs {
    Tiles,
    Legacy,
    LegacyFrame(RgbImage),
}

// A capture-only firmware may ignore the argument and send a full binary frame.
pub fn codecs(source: &mut dyn Read) -> Result<Codecs> {
    let mut stream = BufReader::new(source);
    let mut line = Vec::new();
    let mut response = Vec::new();
    for _ in 0..2048 {
        let mut byte = [0];
        stream.read_exact(&mut byte)?;
        line.push(byte[0]);
        if line.trim_ascii_start() == b"ch> " {
            return Ok(if response == [b"tiles 1".to_vec()] {
                Codecs::Tiles
            } else {
                Codecs::Legacy
            });
        }
        if byte[0] == b'\n' {
            let text = line.trim_ascii();
            if text.starts_with(b"CAPTURE ") {
                return Ok(Codecs::LegacyFrame(crate::screenshot::read_frame(
                    Cursor::new(line).chain(stream),
                )?));
            }
            if !text.is_empty() && text != b"capture codecs" {
                response.push(text.to_vec());
            }
            line.clear();
        }
    }
    anyhow::bail!("Oversized capture capability reply")
}

#[derive(Default)]
pub struct Tiles {
    pub seq: u32,
    palette: Vec<Rgb<u8>>,
    pub image: RgbImage,
}

impl Tiles {
    // Consume the base. Only a fully verified reply can become the next base.
    pub fn read(mut self, source: &mut dyn Read) -> Result<(Self, bool)> {
        let mut stream = BufReader::new(source);
        let mut line = String::new();
        for _ in 0..3 {
            line.clear();
            stream.by_ref().take(96).read_line(&mut line)?;
            if !line.trim().is_empty() && line.trim() != format!("capture tiles {}", self.seq) {
                break;
            }
        }
        let fields: Vec<_> = line.split_ascii_whitespace().collect();
        let ["TILES", "1", w, h, seq, key] = fields.as_slice() else {
            anyhow::bail!("Invalid tile frame header");
        };
        let (w, h, seq) = (w.parse::<u32>()?, h.parse::<u32>()?, seq.parse::<u32>()?);
        ensure!(
            line.ends_with("\r\n")
                && matches!((w, h), (800, 480) | (480, 800))
                && (1..=0x7fff_ffff).contains(&seq),
            "Invalid tile frame geometry or sequence"
        );
        match *key {
            "1" => {
                self.image = RgbImage::new(w, h);
                self.palette.clear();
            }
            "0" => ensure!(
                self.seq != 0 && seq == self.seq + 1 && self.image.dimensions() == (w, h),
                "Missing tile base frame"
            ),
            _ => anyhow::bail!("Unknown tile frame type"),
        }
        let mut hash = 2166136261u32;
        let mut seen = [false; 375];
        let mut payload = [0u8; 2560];
        let mut pixels = [Rgb([0u8; 3]); 1024];
        loop {
            let mut header = [0; 6];
            stream.read_exact(&mut header)?;
            let word = |i: usize| u16::from_le_bytes([header[i], header[i + 1]]);
            let (id, added, size) = (word(0), word(2), word(4));
            if id == u16::MAX {
                ensure!(
                    hash == u32::from(added) | (u32::from(size) << 16),
                    "Tile frame checksum mismatch"
                );
                let mut prompt = [0; 4];
                stream.read_exact(&mut prompt)?;
                ensure!(&prompt == b"ch> ", "Incomplete tile frame prompt");
                break;
            }
            let (id, added, size) = (id as usize, added as usize, size as usize);
            ensure!(id < 375 && !seen[id], "Invalid or duplicate tile ID");
            seen[id] = true;
            ensure!(
                self.palette.len() + added <= 256
                    && (size == 2048 || (2..=1024).contains(&size) && size.is_multiple_of(2)),
                "Invalid tile payload length or palette"
            );
            let body = &mut payload[..2 * added + size];
            stream.read_exact(body)?;
            for b in header.iter().chain(body.iter()) {
                hash = (hash ^ u32::from(*b)).wrapping_mul(16777619);
            }
            let (colors, data) = body.split_at(added * 2);
            self.palette.extend(
                colors
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|p| crate::screenshot::rgb565(u16::from_le_bytes(*p))),
            );
            let lookup = |i: u8| {
                self.palette
                    .get(i as usize)
                    .copied()
                    .context("Undefined tile palette entry")
            };
            match size {
                2048 => {
                    for (p, b) in pixels.iter_mut().zip(data.as_chunks::<2>().0) {
                        *p = crate::screenshot::rgb565(u16::from_le_bytes(*b));
                    }
                }
                1024 => {
                    for (p, &i) in pixels.iter_mut().zip(data) {
                        *p = lookup(i)?;
                    }
                }
                _ => {
                    let mut remaining = &mut pixels[..];
                    for &[count, index] in data.as_chunks::<2>().0 {
                        let (run, rest) = remaining
                            .split_at_mut_checked(usize::from(count) + 1)
                            .context("Tile run overflow")?;
                        run.fill(lookup(index)?);
                        remaining = rest;
                    }
                    ensure!(remaining.is_empty(), "Incomplete tile runs");
                }
            }
            let cols = w / 32;
            let (x, y) = (id as u32 % cols * 32, id as u32 / cols * 32);
            for (i, p) in pixels.iter().enumerate() {
                self.image
                    .put_pixel(x + i as u32 % 32, y + i as u32 / 32, *p);
            }
        }
        ensure!(
            *key == "0" || seen.iter().all(|s| *s),
            "Incomplete tile key frame"
        );
        self.seq = seq;
        Ok((self, seen.contains(&true)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::{Console, Usb, fnv1a};

    #[test]
    fn negotiation_requires_complete_reply() {
        for (reply, tiles) in [
            ("capture codecs\r\ntiles 1\r\nch> ", true),
            ("capture codecs\r\nunknown\r\nch> ", false),
            ("tiles 10\r\nch> ", false),
            ("message: tiles 1\r\nch> ", false),
        ] {
            assert_eq!(
                matches!(codecs(&mut reply.as_bytes()).unwrap(), Codecs::Tiles),
                tiles
            );
        }
        assert!(codecs(&mut &b"tiles 1\r\nch>"[..]).is_err());
    }

    fn reply(header: &str, records: &[u8]) -> Vec<u8> {
        let mut data = header.as_bytes().to_vec();
        data.extend(records);
        data.extend(u16::MAX.to_le_bytes());
        data.extend(fnv1a(records).to_le_bytes());
        data.extend(b"ch> ");
        data
    }
    fn record(id: u16, colors: &[u16], pixels: &[u8]) -> Vec<u8> {
        let mut r = Vec::new();
        for word in [id, colors.len() as u16, pixels.len() as u16]
            .iter()
            .chain(colors)
        {
            r.extend(word.to_le_bytes());
        }
        r.extend(pixels);
        r
    }
    #[test]
    fn key_and_delta_validate_and_retain_the_palette() -> Result<()> {
        let runs = [255, 0, 255, 0, 255, 0, 255, 0];
        let mut records = record(0, &[0xf800], &runs);
        for id in 1..375 {
            records.extend(record(id, &[], &runs));
        }
        let decode =
            |base: Tiles, header, body: &[u8]| base.read(&mut reply(header, body).as_slice());
        let key = || {
            decode(Tiles::default(), "TILES 1 480 800 6 1\r\n", &records)
                .unwrap()
                .0
        };
        let indices = vec![1; 1024];
        let mut changes = record(15, &[0x07e0], &indices);
        changes.extend(record(374, &[], &[0xff; 2048]));
        let (updated, changed) = decode(key(), "TILES 1 480 800 7 0\r\n", &changes)?;
        assert!(changed);
        assert_eq!(updated.image.get_pixel(0, 32).0, [0, 255, 0]);
        assert_eq!(updated.image.get_pixel(479, 799).0, [255, 255, 255]);
        assert_eq!(updated.image.get_pixel(32, 32).0, [255, 0, 0]);
        let (updated, changed) = decode(updated, "TILES 1 480 800 8 0\r\n", &[])?;
        assert!(!changed);
        assert_eq!(updated.seq, 8);
        for invalid in [
            record(375, &[], &runs),
            record(0, &[], &[255, 1]),
            record(0, &[], &[0, 0]),
            record(0, &[], &[255, 0].repeat(5)),
            record(0, &[], &[0; 3]),
            [record(1, &[], &runs), record(1, &[], &runs)].concat(),
        ] {
            assert!(decode(key(), "TILES 1 480 800 7 0\r\n", &invalid).is_err());
        }
        assert!(decode(key(), "TILES 1 480 800 8 0\r\n", &[]).is_err());
        assert!(decode(key(), "TILES 1 800 480 7 0\r\n", &[]).is_err());
        assert!(decode(key(), "TILES 1 480 800 7 1\r\n", &changes).is_err());
        let (rotated, _) = decode(key(), "TILES 1 800 480 1 1\r\n", &records)?;
        assert_eq!(rotated.image.dimensions(), (800, 480));
        for offset in [1, 5] {
            let mut wire = reply("TILES 1 480 800 7 0\r\n", &[]);
            let i = wire.len() - offset;
            wire[i] ^= 1;
            assert!(key().read(&mut wire.as_slice()).is_err());
        }
        Ok(())
    }
    #[test]
    #[ignore = "requires firmware encoder fixtures in STUDIO_TILE_FIXTURES"]
    fn firmware_encoder_interop() -> Result<()> {
        let dir = std::path::PathBuf::from(std::env::var("STUDIO_TILE_FIXTURES")?);
        let mut frame = Tiles::default();
        for (seq, expect_changed) in [(1, true), (2, false), (3, true)] {
            let wire = std::fs::read(dir.join(format!("{seq}.wire")))?;
            let expected = std::fs::read(dir.join(format!("{seq}.rgb565")))?;
            let changed;
            (frame, changed) = frame.read(&mut wire.as_slice())?;
            assert_eq!((frame.seq, changed), (seq, expect_changed));
            assert_eq!(expected.len(), frame.image.pixels().len() * 2);
            assert!(
                frame
                    .image
                    .pixels()
                    .zip(expected.as_chunks::<2>().0)
                    .all(|(a, b)| *a == crate::screenshot::rgb565(u16::from_le_bytes(*b)))
            );
        }
        Ok(())
    }
    #[test]
    #[ignore = "read-only hardware check; set STUDIO_CAPTURE_PORT"]
    fn live_tiles() -> Result<()> {
        let port = std::env::var("STUDIO_CAPTURE_PORT")?;
        let mut usb = Usb::open(&port)?;
        ensure!(
            matches!(usb.capture_codecs()?, Codecs::Tiles),
            "tiles unavailable"
        );
        ensure!(
            usb.command("capture panel")? == "panel 1",
            "panel unavailable"
        );
        let mut frame = Tiles::default();
        for _ in 0..3 {
            let start = std::time::Instant::now();
            let changed;
            (frame, changed) = usb.tile_capture(frame)?;
            println!(
                "sequence {}, changed {changed}, {:?}",
                frame.seq,
                start.elapsed()
            );
        }
        let start = std::time::Instant::now();
        let raw = usb.panel_capture()?;
        let diff = raw
            .pixels()
            .zip(frame.image.pixels())
            .filter(|(a, b)| a != b)
            .count();
        println!("raw {:?}, {diff} pixel differences", start.elapsed());
        ensure!(
            raw.dimensions() == frame.image.dimensions() && diff == 0,
            "Display changed or frame mismatch"
        );
        Ok(())
    }
}
