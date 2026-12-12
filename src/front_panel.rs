use crate::{
    Studio,
    device::{Console, Usb},
};
use anyhow::{Result, anyhow, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use eframe::egui::{self, ColorImage, TextureHandle};
use image::{ImageEncoder, RgbImage};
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
    image: RgbImage,
    png: String,
}
#[derive(Default)]
pub struct Panel {
    pub open: bool,
    port: String,
    worker: Option<thread::JoinHandle<Result<Frame>>>,
    texture: Option<TextureHandle>,
    pub png: String,
    pub version: u64,
    pub status: String,
    size: [u32; 2],
}
impl Panel {
    pub fn busy(&self) -> bool {
        self.worker.is_some()
    }
    pub fn tick(&mut self, ctx: &egui::Context, port: &str, demo: bool) {
        if self.worker.as_ref().is_some_and(|w| w.is_finished()) {
            let result = self
                .worker
                .take()
                .unwrap()
                .join()
                .unwrap_or_else(|_| Err(anyhow!("Panel worker stopped")));
            match result {
                Ok(frame) => {
                    let (w, h) = frame.image.dimensions();
                    self.size = [w, h];
                    self.png = frame.png;
                    self.texture = Some(ctx.load_texture(
                        "physical LCD",
                        ColorImage::from_rgb([w as usize, h as usize], frame.image.as_raw()),
                        egui::TextureOptions::LINEAR,
                    ));
                    self.status = "".into();
                }
                Err(e) => {
                    self.png.clear();
                    self.texture = None;
                    self.status = format!("{e:#}");
                }
            }
            self.version += 1;
        }
        if (demo || self.port != port) && !self.png.is_empty() {
            self.png.clear();
            self.texture = None;
            self.version += 1;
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
        self.port = port.into();
        let name = self.port.clone();
        self.status = "Reading instrument screen…".into();
        self.worker = Some(thread::spawn(move || {
            let _guard = access
                .lock()
                .map_err(|_| anyhow!("USB access interrupted"))?;
            let mut usb = Usb::open(&name)?;
            ensure!(
                usb.command("capture panel")? == "panel 1",
                "This firmware needs the remote front-panel extension"
            );
            if let Some(command) = command {
                ensure!(
                    usb.command(&command)? == "OK",
                    "Instrument rejected input. Refresh before trying again."
                );
                // The firmware services frame requests even inside its touch handler.
                // Drain the first frame so the UI gets to finish the input and redraw.
                usb.panel_capture()?;
                thread::sleep(Duration::from_millis(450));
            }
            let image = usb.panel_capture()?;
            let mut bytes = Vec::new();
            image::codecs::png::PngEncoder::new(&mut bytes).write_image(
                image.as_raw(),
                image.width(),
                image.height(),
                image::ExtendedColorType::Rgb8,
            )?;
            Ok(Frame {
                image,
                png: STANDARD.encode(bytes),
            })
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
            !self.closing && self.usb_activity().is_none(),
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
                ui.add_enabled_ui(!self.demo && self.usb_activity().is_none(), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Read screen").clicked() {
                            input = Some(Input::Refresh);
                        }
                        if !self.front.png.is_empty() {
                            for (label, key) in [
                                ("Up", Key::Up),
                                ("Down", Key::Down),
                                ("Press", Key::Press),
                                ("Hold", Key::Hold),
                            ] {
                                if ui.button(label).clicked() {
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
                            egui::Image::new((texture.id(), size * scale))
                                .sense(egui::Sense::click()),
                        );
                        if r.clicked()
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
                });
                ui.label(&self.front.status);
            });
        self.front.open = open;
        if let Some(input) = input
            && let Err(e) = self.operate_panel(input)
        {
            self.front.status = e.to_string();
        }
    }
}
