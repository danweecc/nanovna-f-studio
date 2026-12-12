use crate::{
    Studio,
    device::{Console, Usb},
};
use anyhow::{Result, anyhow, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use eframe::egui::{self, ColorImage, TextureHandle};
use image::ImageEncoder;
use serde::Deserialize;
use std::{
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

#[derive(Clone, Copy, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Input {
    Refresh,
    Tap { frame: u64, x: u32, y: u32 },
    Key { frame: u64, key: Key },
}
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Key {
    Up,
    Down,
    Press,
    Hold,
}
struct Frame {
    tiles: crate::screen_tiles::Tiles,
    display: Option<(ColorImage, String)>,
}
#[derive(Default)]
pub struct Panel {
    pub open: bool,
    tiles: crate::screen_tiles::Tiles,
    repeat: bool,
    pending: Option<Input>,
    next_refresh: Option<std::time::Instant>,
    port: String,
    worker: Option<thread::JoinHandle<Result<Frame>>>,
    texture: Option<TextureHandle>,
    pub png: String,
    pub version: u64,
    pub status: String,
    save_message: String,
    size: [u32; 2],
}
impl Panel {
    pub fn busy(&self) -> bool {
        self.worker.is_some()
    }
    pub fn tick(&mut self, ctx: &egui::Context, port: &str, demo: bool) {
        Usb::expire_panel(port, demo);
        if self.worker.as_ref().is_some_and(|w| w.is_finished()) {
            let result = self
                .worker
                .take()
                .unwrap()
                .join()
                .unwrap_or_else(|_| Err(anyhow!("Panel worker stopped")));
            match result {
                Ok(frame) => {
                    self.tiles = frame.tiles;
                    if let Some((image, png)) = frame.display {
                        self.size = image.size.map(|d| d as u32);
                        self.png = png;
                        self.texture = Some(ctx.load_texture(
                            "physical LCD",
                            image,
                            egui::TextureOptions::LINEAR,
                        ));
                        self.version += 1;
                    }
                    self.next_refresh =
                        Some(std::time::Instant::now() + Duration::from_millis(250));
                    self.status = "".into();
                }
                Err(e) => {
                    self.pending = None;
                    self.repeat = false;
                    self.version += 1;
                    self.png.clear();
                    self.texture = None;
                    self.status = format!("{e:#}");
                }
            }
        }
        if (demo || self.port != port) && !self.png.is_empty() {
            self.pending = None;
            self.tiles = Default::default();
            self.repeat = false;
            self.png.clear();
            self.texture = None;
            self.version += 1;
        }
        if !self.png.is_empty() {
            ctx.request_repaint_after(Duration::from_secs(5));
        }
        if self.busy() {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
    }
    fn start(&mut self, input: Input, port: &str, access: Arc<Mutex<()>>) -> Result<()> {
        let validate = |id: u64| -> Result<()> {
            ensure!(
                id == self.version && self.port == port && !self.png.is_empty(),
                "Refresh the instrument screen first"
            );
            Ok(())
        };
        let command = match input {
            Input::Refresh => None,
            Input::Tap { frame, x, y } => {
                validate(frame)?;
                ensure!(x < self.size[0] && y < self.size[1], "Tap outside the LCD");
                Some(format!("capture {x} {y}"))
            }
            Input::Key { frame, key } => {
                validate(frame)?;
                let value = match key {
                    Key::Up => -1,
                    Key::Down => -2,
                    Key::Press => -3,
                    Key::Hold => -4,
                };
                Some(format!("capture {value} 0"))
            }
        };
        let mut tiles = if self.port == port {
            std::mem::take(&mut self.tiles)
        } else {
            Default::default()
        };
        self.port = port.into();
        let name = self.port.clone();
        if self.png.is_empty() {
            self.status = "Reading instrument screen…".into();
        }
        self.worker = Some(thread::spawn(move || {
            let _guard = access
                .lock()
                .map_err(|_| anyhow!("USB access interrupted"))?;
            let (mut usb, tiled) = if let Some(usb) = Usb::resume_panel(&name)
                && tiles.seq != 0
            {
                (usb, true)
            } else {
                tiles = Default::default();
                let mut usb = Usb::open(&name)?;
                let tiled = match usb.capture_codecs()? {
                    crate::screen_tiles::Codecs::Tiles => true,
                    crate::screen_tiles::Codecs::Legacy => false,
                    crate::screen_tiles::Codecs::LegacyFrame(_) => {
                        anyhow::bail!("This firmware supports screenshots only")
                    }
                };
                ensure!(
                    usb.command("capture panel")? == "panel 1",
                    "This firmware needs the remote front-panel extension"
                );
                (usb, tiled)
            };
            let mut changed = false;
            if let Some(command) = command {
                ensure!(
                    usb.command(&command)? == "OK",
                    "Instrument rejected input. Refresh before trying again."
                );
                // The firmware services frame requests even inside its touch handler.
                // Drain the first frame so the UI gets to finish the input and redraw.
                if tiled {
                    (tiles, changed) = usb.tile_capture(tiles)?;
                } else {
                    usb.panel_capture()?;
                }
                thread::sleep(Duration::from_millis(450));
            }
            let raw;
            let image = if tiled {
                let updated;
                (tiles, updated) = usb.tile_capture(tiles)?;
                if !updated && !changed {
                    usb.park_panel(name);
                    return Ok(Frame {
                        tiles,
                        display: None,
                    });
                }
                &tiles.image
            } else {
                tiles = Default::default();
                raw = usb.panel_capture()?;
                &raw
            };
            let mut bytes = Vec::new();
            image::codecs::png::PngEncoder::new(&mut bytes).write_image(
                image.as_raw(),
                image.width(),
                image.height(),
                image::ExtendedColorType::Rgb8,
            )?;
            let display = Some((
                ColorImage::from_rgb(
                    [image.width() as usize, image.height() as usize],
                    image.as_raw(),
                ),
                STANDARD.encode(bytes),
            ));
            if tiled {
                usb.park_panel(name);
            }
            Ok(Frame { tiles, display })
        }));
        Ok(())
    }
}
impl Studio {
    pub fn operate_panel(&mut self, input: Input) -> Result<()> {
        ensure!(
            !self.demo && !self.port.trim().is_empty(),
            "Select an instrument port first"
        );
        ensure!(
            !self.closing && !self.front.busy() && self.usb_activity().is_none(),
            "Finish the active USB operation first"
        );
        self.front
            .start(input, self.port.trim(), self.usb.access.clone())
    }
    pub fn panel_window(&mut self, ctx: &egui::Context) {
        if !self.front.open {
            return;
        }
        let mut open = true;
        let mut input = None;
        egui::Window::new("Instrument front panel")
            .open(&mut open)
            .default_width(800.)
            .show(ctx, |ui| {
                let can_operate = !self.demo && self.usb_activity().is_none();
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(can_operate, egui::Button::new("Read screen"))
                        .clicked()
                    {
                        input = Some(Input::Refresh);
                    }
                    ui.add_enabled(
                        can_operate,
                        egui::Checkbox::new(&mut self.front.repeat, "Repeat"),
                    );
                    if ui
                        .add_enabled(!self.front.png.is_empty(), egui::Button::new("Save PNG…"))
                        .on_hover_text("Save the displayed LCD frame at its original resolution")
                        .clicked()
                        && let Some(path) = crate::screenshot::png_destination()
                    {
                        let result = STANDARD
                            .decode(&self.front.png)
                            .map_err(anyhow::Error::from)
                            .and_then(|bytes| crate::screenshot::save_png_bytes(&path, &bytes));
                        self.front.save_message = match result {
                            Ok(()) => format!("Saved {}", path.display()),
                            Err(e) => format!("Save failed · {e:#}"),
                        };
                    }
                    if !self.front.png.is_empty() {
                        for (label, key) in [
                            ("Up", Key::Up),
                            ("Down", Key::Down),
                            ("Press", Key::Press),
                            ("Hold", Key::Hold),
                        ] {
                            if ui
                                .add_enabled(can_operate, egui::Button::new(label))
                                .clicked()
                            {
                                input = Some(Input::Key {
                                    frame: self.front.version,
                                    key,
                                });
                            }
                        }
                    }
                });
                if let Some(texture) = &self.front.texture {
                    let size = texture.size_vec2();
                    let scale = (ui.available_width() / size.x)
                        .min((ctx.content_rect().height() - 140.).max(120.) / size.y)
                        .min(1.);
                    let r = ui.add(
                        egui::Image::new((texture.id(), size * scale)).sense(egui::Sense::click()),
                    );
                    if can_operate
                        && r.clicked()
                        && let Some(pos) = r.interact_pointer_pos()
                    {
                        let p = (pos - r.rect.min) / scale;
                        input = Some(Input::Tap {
                            frame: self.front.version,
                            x: (p.x as u32).min(self.front.size[0] - 1),
                            y: (p.y as u32).min(self.front.size[1] - 1),
                        });
                    }
                }
                if !self.front.status.is_empty() {
                    ui.label(&self.front.status);
                }
                if !self.front.save_message.is_empty() {
                    ui.label(&self.front.save_message);
                }
            });
        self.front.open = open;
        if !open {
            self.front.pending = None;
            self.front.repeat = false;
        }
        if self.front.busy() {
            if input.is_some() {
                self.front.pending = input;
            }
            return;
        }
        if open && !self.demo && self.usb_activity().is_none() {
            input = input.or(self.front.pending.take());
        } else {
            self.front.pending = None;
        }
        if self.front.repeat && open && !self.demo && self.usb_activity().is_none() {
            if self
                .front
                .next_refresh
                .is_none_or(|t| std::time::Instant::now() >= t)
            {
                input.get_or_insert(Input::Refresh);
            }
            ctx.request_repaint_after(Duration::from_millis(250));
        }
        if let Some(input) = input
            && let Err(e) = self.operate_panel(input)
        {
            self.front.status = e.to_string();
        }
    }
}

#[cfg(test)]
mod repeat_tests {
    use super::*;

    #[test]
    fn panel_read_keeps_foreground_idle_and_prevents_a_second_read() {
        let mut studio = Studio::new();
        studio.port = "simulated instrument".into();
        let (finish, wait) = std::sync::mpsc::channel();
        studio.front.worker = Some(thread::spawn(move || {
            wait.recv()?;
            Ok(Frame {
                tiles: Default::default(),
                display: None,
            })
        }));
        assert!(studio.usb_activity().is_none());
        assert!(studio.operate_panel(Input::Refresh).is_err());
        finish.send(()).unwrap();
        studio.front.worker.take().unwrap().join().unwrap().unwrap();
        assert!(studio.usb_activity().is_none());
    }
}
