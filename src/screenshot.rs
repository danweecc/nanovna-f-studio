use crate::device::{Usb, fnv1a};
use anyhow::{Context, Result, ensure};
use eframe::egui;
use image::{ImageDecoder, ImageEncoder, RgbImage};
use std::{
    fs::File,
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

fn valid_size(size: (u32, u32)) -> bool {
    matches!(size, (800, 480) | (480, 800))
}

pub(crate) fn read_frame(source: impl Read) -> Result<RgbImage> {
    let mut stream = BufReader::new(source);
    let mut line = String::new();
    for _ in 0..4 {
        line.clear();
        stream.by_ref().take(96).read_line(&mut line)?;
        if !matches!(line.trim(), "" | "capture" | "capture frame") {
            break;
        }
    }
    let fields: Vec<_> = line.split_ascii_whitespace().collect();
    let ["CAPTURE", "1", w, h, "RGB565LE", "768000"] = fields.as_slice() else {
        anyhow::bail!(
            "No compatible LCD response. Check that the firmware supports the capture command."
        );
    };
    ensure!(line.ends_with('\n'), "Incomplete LCD header");
    let size = (w.parse()?, h.parse()?);
    ensure!(valid_size(size), "Unsupported LCD dimensions");
    // Pixels can contain any byte sequence, even a complete shell prompt.
    let mut pixels = vec![0; 768000];
    stream
        .read_exact(&mut pixels)
        .context("Incomplete LCD frame")?;
    let end = format!("\r\nEND {:08x}\r\nch> ", fnv1a(&pixels));
    let mut trailer = vec![0; end.len()];
    stream
        .read_exact(&mut trailer)
        .context("Incomplete LCD checksum")?;
    ensure!(
        trailer == end.as_bytes(),
        "LCD checksum or prompt mismatch. Capture again."
    );
    let mut image = RgbImage::new(size.0, size.1);
    for (out, pair) in image.pixels_mut().zip(pixels.as_chunks::<2>().0) {
        let word = u16::from_le_bytes(*pair);
        *out = rgb565(word);
    }
    Ok(image)
}

pub(crate) fn rgb565(word: u16) -> image::Rgb<u8> {
    let (r, g, b) = (
        (word >> 11) as u8,
        ((word >> 5) & 63) as u8,
        (word & 31) as u8,
    );
    image::Rgb([
        (r << 3) | (r >> 2),
        (g << 2) | (g >> 4),
        (b << 3) | (b >> 2),
    ])
}

fn open(path: &Path) -> Result<RgbImage> {
    let decoder = image::codecs::png::PngDecoder::new(BufReader::new(File::open(path)?))?;
    ensure!(
        valid_size(decoder.dimensions()),
        "Choose an 800 × 480 or 480 × 800 instrument PNG"
    );
    Ok(image::DynamicImage::from_decoder(decoder)?.into_rgb8())
}

fn save(path: &Path, image: &RgbImage) -> Result<()> {
    let mut bytes = Vec::new();
    image::codecs::png::PngEncoder::new(&mut bytes).write_image(
        image.as_raw(),
        image.width(),
        image.height(),
        image::ExtendedColorType::Rgb8,
    )?;
    save_png_bytes(path, &bytes)
}

pub(crate) fn png_destination() -> Option<std::path::PathBuf> {
    rfd::FileDialog::new()
        .add_filter("PNG image", &["png"])
        .set_file_name("NanoVNA-F.png")
        .save_file()
        .map(|path| path.with_extension("png"))
}

pub(crate) fn save_png_bytes(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file =
        File::create_new(path).context("Choose a new PNG filename in a writable folder")?;
    if let Err(e) = file.write_all(bytes).and_then(|_| file.sync_all()) {
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(e.into());
    }
    Ok(())
}

#[derive(Default)]
pub struct Screens {
    visible: bool,
    worker: Option<thread::JoinHandle<Result<RgbImage>>>,
    preview: Option<(RgbImage, egui::TextureHandle)>,
    source: String,
    message: String,
}

impl Screens {
    pub fn busy(&self) -> bool {
        self.worker.is_some()
    }

    pub fn start(&mut self, port: &str, access: Arc<Mutex<()>>) {
        self.visible = true;
        self.preview = None;
        self.source = port.to_owned();
        self.message = "Reading the LCD over USB…".into();
        let port = port.to_owned();
        self.worker = Some(thread::spawn(move || {
            let _lock = access
                .lock()
                .map_err(|_| anyhow::anyhow!("USB access interrupted"))?;
            Usb::open(&port)?.capture()
        }));
    }

    pub fn open_png(&mut self, ctx: &egui::Context) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("Instrument PNG", &["png"])
            .pick_file()
        {
            self.source = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            self.finish(ctx, open(&path));
            ctx.request_repaint();
        }
    }

    fn finish(&mut self, ctx: &egui::Context, result: Result<RgbImage>) {
        self.visible = true;
        self.preview = None;
        match result {
            Ok(image) => {
                let size = [image.width() as usize, image.height() as usize];
                let texture = ctx.load_texture(
                    "Instrument LCD",
                    egui::ColorImage::from_rgb(size, image.as_raw()),
                    egui::TextureOptions::LINEAR,
                );
                self.preview = Some((image, texture));
                self.message.clear();
            }
            Err(e) => self.message = format!("{e:#}"),
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, port: &str, enabled: bool, access: Arc<Mutex<()>>) {
        if self.worker.as_ref().is_some_and(|w| w.is_finished()) {
            let result = self
                .worker
                .take()
                .unwrap()
                .join()
                .unwrap_or_else(|_| Err(anyhow::anyhow!("Capture worker stopped")));
            self.finish(ctx, result);
        }
        if self.busy() {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
        if !self.visible {
            return;
        }
        let mut visible = true;
        let mut capture = false;
        egui::Window::new("Instrument screenshot")
            .open(&mut visible)
            .default_width(810.)
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    capture = ui
                        .add_enabled(enabled && !self.busy(), egui::Button::new("Capture LCD"))
                        .clicked();
                    if let Some((image, _)) = &self.preview {
                        if ui.button("Save PNG…").clicked()
                            && let Some(path) = png_destination()
                        {
                            self.message = match save(&path, image) {
                                Ok(()) => format!("Saved {}", path.display()),
                                Err(e) => format!("Save failed · {e:#}"),
                            };
                        }
                        ui.label(format!("{} × {}", image.width(), image.height()));
                    }
                    ui.weak(&self.source);
                    if self.busy() {
                        ui.spinner();
                    }
                });
                if !self.message.is_empty() {
                    ui.label(&self.message);
                }
                if let Some((_, texture)) = &self.preview {
                    let size = texture.size_vec2();
                    let scale = (ui.available_width() / size.x)
                        .min((ctx.content_rect().height() - 165.).max(100.) / size.y)
                        .min(1.);
                    ui.vertical_centered(|ui| {
                        ui.image((texture.id(), size * scale));
                    });
                }
            });
        self.visible = visible;
        if capture {
            self.start(port, access);
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet() -> Vec<u8> {
        let mut frame = vec![0; 768000];
        frame[..12].copy_from_slice(b"\0\xf8\xe0\x07\x1f\0ch> \r\n");
        let mut wire = b"capture\r\nCAPTURE 1 800 480 RGB565LE 768000\r\n".to_vec();
        wire.extend_from_slice(&frame);
        wire.extend_from_slice(format!("\r\nEND {:08x}\r\nch> ", fnv1a(&frame)).as_bytes());
        wire
    }

    #[test]
    fn fragmented_binary_frame_preserves_colors_and_prompt_bytes() {
        struct Fragments<'a>(&'a [u8]);
        impl Read for Fragments<'_> {
            fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
                let n = b.len().min(73);
                self.0.read(&mut b[..n])
            }
        }
        let image = read_frame(Fragments(&packet())).unwrap();
        assert_eq!(&image.as_raw()[..9], &[255, 0, 0, 0, 255, 0, 0, 0, 255]);
    }

    #[test]
    fn rejects_unsupported_incomplete_and_corrupt_frames() {
        for input in [
            "capture?\r\nch> ",
            "CAPTURE 1 480 480 RGB565LE 768000\r\n",
            "CAPTURE 2 800 480 RGB565LE 768000\r\n",
            "CAPTURE 1 800 480 RGB565LE 42\r\n",
        ] {
            assert!(read_frame(input.as_bytes()).is_err());
        }
        let mut wire = packet();
        assert!(read_frame(&wire[..400]).is_err());
        assert!(read_frame(&wire[..wire.len() - 1]).is_err());
        wire[247] ^= 1;
        assert!(
            read_frame(&wire[..])
                .unwrap_err()
                .to_string()
                .contains("checksum")
        );
    }

    #[test]
    fn portrait_png_roundtrip_without_overwriting() {
        let path = std::env::temp_dir().join(format!(
            "studio-lcd-{}-{}.png",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut image = RgbImage::new(480, 800);
        image.put_pixel(479, 799, image::Rgb([23, 123, 211]));
        save(&path, &image).unwrap();
        assert!(save(&path, &image).is_err());
        assert!(open(&path).unwrap() == image);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    #[ignore = "Requires capture command output from the firmware LCD test harness"]
    fn firmware_frames() -> Result<()> {
        let dir = std::path::PathBuf::from(std::env::var("STUDIO_LCD_FIXTURES")?);
        for (w, h) in [(800, 480), (480, 800)] {
            let image = read_frame(File::open(dir.join(format!("{w}.bin")))?)?;
            assert_eq!(image.dimensions(), (w, h));
            assert_eq!(&image.as_raw()[..9], &[255, 0, 0, 0, 255, 0, 0, 0, 255]);
            assert_eq!(image.get_pixel(w - 1, h - 1).0, [255; 3]);
            let path = dir.join(format!("{w}-{}.png", std::process::id()));
            save(&path, &image)?;
            assert!(open(&path)? == image);
        }
        Ok(())
    }
}
