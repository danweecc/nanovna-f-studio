use crate::device::{Console, Usb};
use anyhow::{Context, Result, ensure};
use eframe::egui;
use std::{io::Write, path::PathBuf, thread, time::Duration};

#[derive(Default, PartialEq, Debug)]
struct Directory {
    free: u64,
    total: u64,
    files: Vec<(String, usize)>,
}

fn valid(name: &str) -> bool {
    name.split_once('.').is_some_and(|(stem, ext)| {
        (1..=8).contains(&stem.len())
            && stem
                .bytes()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || matches!(c, b'_' | b'-'))
            && matches!(ext, "S1P" | "CSV")
    })
}

fn checked(dev: &mut impl Console, cmd: &str) -> Result<String> {
    let reply = dev.command(cmd)?;
    if reply == "OK" {
        return Ok(String::new());
    }
    Ok(reply
        .strip_suffix("\nOK")
        .with_context(|| {
            format!(
                "{cmd} failed · {}",
                reply.lines().last().unwrap_or("No response")
            )
        })?
        .into())
}

fn directory(dev: &mut impl Console) -> Result<Directory> {
    let info = checked(dev, "fs info")?;
    let fields: Vec<_> = info.split_whitespace().collect();
    let ["free", free, "total", total] = fields.as_slice() else {
        anyhow::bail!("Invalid storage report")
    };
    let mut dir = Directory {
        free: free.parse()?,
        total: total.parse()?,
        files: vec![],
    };
    for line in checked(dev, "fs list")?.lines() {
        let (name, size) = line.split_once(' ').context("Invalid trace listing")?;
        ensure!(valid(name), "Unexpected instrument filename");
        dir.files.push((name.into(), size.parse()?));
    }
    Ok(dir)
}

fn save(dev: &mut impl Console) -> Result<String> {
    let reply = dev.command("fs save")?;
    let name = reply
        .strip_prefix("OK FILE/")
        .filter(|s| valid(s))
        .with_context(|| format!("Save failed · {reply}"))?;
    Ok(name.into())
}

fn download(dev: &mut impl Console, name: &str, size: usize, path: &std::path::Path) -> Result<()> {
    ensure!(valid(name), "Invalid trace name");
    let reply = checked(dev, &format!("fs get {name}"))?;
    let mut rows = reply.lines();
    ensure!(
        rows.next() == Some(format!("bytes {size}").as_str()),
        "Trace size changed. Refresh the list."
    );
    let checksum = rows
        .next_back()
        .and_then(|s| s.strip_prefix("fnv1a "))
        .context("Missing checksum")?;
    let mut data = Vec::new();
    for row in rows {
        ensure!(
            row.is_ascii() && row.len() % 2 == 0,
            "Invalid trace encoding"
        );
        for i in (0..row.len()).step_by(2) {
            data.push(u8::from_str_radix(&row[i..i + 2], 16)?);
        }
    }
    let hash = crate::device::fnv1a(&data);
    ensure!(
        data.len() == size && checksum == format!("{hash:08x}"),
        "Trace length or checksum mismatch"
    );
    let mut file =
        std::fs::File::create_new(path).context("Choose a new filename for the download")?;
    file.write_all(&data)?;
    file.sync_all()?;
    Ok(())
}

fn delete(dev: &mut impl Console, name: &str) -> Result<()> {
    ensure!(valid(name), "Invalid trace name");
    checked(dev, &format!("fs delete {name}"))?;
    Ok(())
}

enum Action {
    Refresh,
    Save,
    Download(String, usize, PathBuf),
    Delete(String),
}
type FileJob = thread::JoinHandle<Result<(String, Option<Directory>)>>;

#[derive(Default)]
pub struct Browser {
    open: bool,
    port: String,
    dir: Option<Directory>,
    message: String,
    confirm: Option<String>,
    worker: Option<FileJob>,
}
impl Browser {
    pub fn busy(&self) -> bool {
        self.worker.is_some()
    }
    pub fn open(&mut self, port: &str, access: std::sync::Arc<std::sync::Mutex<()>>) {
        self.open = true;
        self.port = port.to_owned();
        self.dir = None;
        self.start(Action::Refresh, access);
    }
    fn start(&mut self, action: Action, access: std::sync::Arc<std::sync::Mutex<()>>) {
        self.confirm = None;
        let port = self.port.clone();
        self.message = match action {
            Action::Save => "Saving instrument sweep…",
            Action::Download(..) => "Downloading and verifying…",
            Action::Delete(_) => "Deleting trace…",
            Action::Refresh => "Reading instrument storage…",
        }
        .into();
        self.worker = Some(thread::spawn(move || {
            let _guard = access
                .lock()
                .map_err(|_| anyhow::anyhow!("USB access interrupted"))?;
            let mut dev = Usb::open(&port)?;
            let message = match action {
                Action::Refresh => String::new(),
                Action::Save => format!("Saved {} on the instrument", save(&mut dev)?),
                Action::Download(name, size, path) => {
                    download(&mut dev, &name, size, &path)?;
                    return Ok((format!("Verified and saved {}", path.display()), None));
                }
                Action::Delete(name) => {
                    delete(&mut dev, &name)?;
                    format!("Deleted {name}")
                }
            };
            Ok((
                message.clone(),
                Some(directory(&mut dev).with_context(|| format!("{message} · Refresh failed"))?),
            ))
        }));
    }
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        port: &str,
        enabled: bool,
        access: std::sync::Arc<std::sync::Mutex<()>>,
    ) {
        if self.worker.as_ref().is_some_and(|w| w.is_finished()) {
            match self.worker.take().unwrap().join() {
                Ok(Ok((message, dir))) => {
                    self.message = message;
                    if dir.is_some() {
                        self.dir = dir;
                    }
                }
                Ok(Err(e)) => {
                    self.message = format!("{e:#}");
                    self.dir = None;
                }
                Err(_) => self.message = "USB worker stopped".into(),
            }
        }
        if self.busy() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if !self.open {
            return;
        }
        if port != self.port && !self.busy() {
            self.open = false;
            return;
        }
        let mut action = None;
        let mut open = true;
        egui::Window::new(format!("Instrument traces · {}", self.port))
            .id(egui::Id::unique("device_files"))
            .open(&mut open)
            .default_width(440.)
            .show(ctx, |ui| {
                if let Some(d) = &self.dir {
                    ui.label(format!(
                        "{:.2} MiB free of {:.2} MiB   ·   {} traces",
                        d.free as f64 / 1048576.,
                        d.total as f64 / 1048576.,
                        d.files.len()
                    ));
                }
                ui.add_enabled_ui(enabled && !self.busy(), |ui| {
                    ui.horizontal(|ui| {
                        if ui.button("Refresh").clicked() {
                            action = Some(Action::Refresh)
                        }
                        if ui
                            .add_enabled(
                                self.dir.is_some(),
                                egui::Button::new("Save instrument sweep"),
                            )
                            .on_hover_text("Save the last complete sweep on the NanoVNA-F")
                            .clicked()
                        {
                            action = Some(Action::Save)
                        }
                    });
                    if let Some(name) = self.confirm.clone() {
                        ui.separator();
                        ui.label(format!("Permanently delete {name} from the instrument?"));
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                self.confirm = None;
                            }
                            if ui.button("Delete permanently").clicked() {
                                action = Some(Action::Delete(name));
                            }
                        });
                    } else if let Some(d) = &self.dir {
                        ui.separator();
                        if d.files.is_empty() {
                            ui.label("No traces saved on the instrument.");
                        }
                        egui::ScrollArea::vertical()
                            .max_height(320.)
                            .show(ui, |ui| {
                                for (name, size) in &d.files {
                                    ui.horizontal(|ui| {
                                        ui.monospace(format!("{name:12} {size:6} B"));
                                        if ui.button("Download…").clicked()
                                            && let Some(path) = rfd::FileDialog::new()
                                                .set_file_name(name)
                                                .save_file()
                                        {
                                            action =
                                                Some(Action::Download(name.clone(), *size, path));
                                        }
                                        if ui.button("Delete…").clicked() {
                                            self.confirm = Some(name.clone());
                                        }
                                    });
                                }
                            });
                    }
                });
                if !self.message.is_empty() {
                    ui.label(&self.message);
                }
            });
        self.open = open;
        if let Some(action) = action {
            self.start(action, access);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_unsafe_paths_and_bad_checksums() {
        for name in [
            "../A.S1P",
            "UPDATE.BIN",
            "A.S1P\rfs save",
            "A/B.CSV",
            "*.CSV",
        ] {
            assert!(!valid(name));
        }
        struct Corrupt;
        impl Console for Corrupt {
            fn command(&mut self, _: &str) -> Result<String> {
                Ok("bytes 1\nff\nfnv1a 00000000\nOK".into())
            }
        }
        assert!(
            download(&mut Corrupt, "TR0001.S1P", 1, std::path::Path::new(""))
                .unwrap_err()
                .to_string()
                .contains("checksum")
        );
    }
    #[test]
    #[ignore = "requires a connected NanoVNA-F and creates one disposable trace"]
    fn instrument_trace_roundtrip() -> Result<()> {
        let port = std::env::var("NANOVNA_TEST_PORT")?;
        let mut dev = Usb::open(&port)?;
        let version = dev.command("version")?;
        ensure!(
            version.contains("base14.22"),
            "Unexpected device: {version}"
        );
        let before = directory(&mut dev)?;
        println!("{version} before {before:?}");
        let name = save(&mut dev)?;
        ensure!(
            !before.files.iter().any(|(n, _)| n == &name),
            "Existing filename"
        );
        let after = directory(&mut dev)?;
        println!("after save {after:?}");
        let size = after
            .files
            .iter()
            .find(|(n, _)| n == &name)
            .context("Saved file missing")?
            .1;
        let path = PathBuf::from("captures").join(format!(
            "studio-{}-{name}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_secs()
        ));
        download(&mut dev, &name, size, &path)?;
        let data = std::fs::read_to_string(&path)?;
        let rows: Vec<_> = data
            .lines()
            .filter(|s| !s.starts_with(['!', '#']))
            .collect();
        ensure!(
            data.contains("# HZ S RI R 50") && rows.len() >= 2,
            "Unexpected file"
        );
        let mut last = 0;
        for row in &rows {
            let fields: Vec<_> = row.split_whitespace().collect();
            ensure!(
                fields.len() == 3
                    && fields[0].parse::<u32>()? > last
                    && fields[1].parse::<f64>()?.is_finite()
                    && fields[2].parse::<f64>()?.is_finite(),
                "Invalid sample"
            );
            last = fields[0].parse()?;
        }
        println!(
            "Verified {} rows, first {:?}, last {:?}, {}",
            rows.len(),
            rows.first(),
            rows.last(),
            path.display()
        );
        ensure!(
            directory(&mut dev)? == after,
            "Directory changed during transfer"
        );
        delete(&mut dev, &name)?;
        let end = directory(&mut dev)?;
        println!("after delete {end:?}");
        ensure!(end == before, "Storage did not return to initial state");
        Ok(())
    }
}
