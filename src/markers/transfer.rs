use super::{MarkerSet, Pin, Search};
use crate::{
    Studio,
    device::{Console, Usb},
};
use anyhow::{Context, Result, ensure};
use eframe::egui;
use std::thread;

// Nine decimal words follow MSET1: flags, then the manual frequencies M1..M8.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Preset([u32; 9]);

impl Preset {
    fn validate(&self) -> Result<()> {
        let f = self.0[0];
        ensure!(
            f <= 16383 && f & 3 < 3 && (f >> 2) & 15 <= 8,
            "Invalid device marker flags"
        );
        Ok(())
    }
    fn fits(&self, limits: crate::device::Limits) -> bool {
        self.0[1..].iter().all(|&v| v == 0 || limits.contains(v))
    }
    fn check_range(&self, limits: crate::device::Limits) -> Result<()> {
        ensure!(
            self.fits(limits),
            "Manual frequencies must be within {limits}"
        );
        Ok(())
    }

    fn from_set(set: &MarkerSet) -> Result<Self> {
        if let Some(original) = &set.device_preset {
            original.validate()?;
            return Ok(original.clone());
        }
        let mut words = [0; 9];
        let mut seen = [false; 8];
        let mut excluded = 255;
        let mut count = 0;
        let mut mode = None;
        for p in &set.pins {
            ensure!(
                (1..=8).contains(&p.id),
                "Device slots support M1 through M8"
            );
            let i = p.id as usize;
            ensure!(!seen[i - 1], "Duplicate marker M{i}");
            seen[i - 1] = true;
            ensure!(
                !p.disabled,
                "M{i} is disabled. Enable or remove it before exporting."
            );
            excluded &= !(1 << (i - 1));
            if p.automatic {
                let kind = p.search.unwrap_or(set.search);
                ensure!(
                    mode.is_none_or(|s| s == kind),
                    "The device requires one search mode for all automatic markers"
                );
                mode = Some(kind);
                count += 1;
            } else {
                ensure!(p.hz != 0, "M{i} needs a manual frequency");
                words[i] = p.hz;
            }
        }
        words[0] = excluded << 6
            | count << 2
            | match mode.unwrap_or(set.search) {
                Search::Dips => 0,
                Search::Peaks => 1,
                Search::Both => 2,
            };
        let result = Self(words);
        result.validate()?;
        Ok(result)
    }

    fn studio_set(self) -> MarkerSet {
        let flags = self.0[0];
        let search = [Search::Dips, Search::Peaks, Search::Both][(flags & 3) as usize];
        let mut count = (flags >> 2) & 15;
        let mut pins = Vec::new();
        for (i, &hz) in self.0[1..].iter().enumerate() {
            let mut p = Pin::manual(i as u32 + 1, hz);
            if hz == 0 {
                if count == 0 || flags & (1 << (6 + i)) != 0 {
                    continue;
                }
                count -= 1;
                p.automatic = true;
            }
            pins.push(p);
        }
        MarkerSet {
            pins,
            search,
            device_preset: Some(self),
        }
    }
}

fn read(conn: &mut impl Console, slot: u8) -> Result<Option<Preset>> {
    ensure!((1..=3).contains(&slot), "Choose device slot 1–3");
    let response = conn.command(&format!("mset {slot}"))?;
    if response.trim() == "EMPTY" {
        return Ok(None);
    }
    let mut fields = response.split_whitespace();
    ensure!(
        fields.next() == Some("MSET1"),
        "Device did not advertise a readable MSET1 slot"
    );
    let mut words = [0; 9];
    for word in &mut words {
        *word = fields
            .next()
            .context("Incomplete device marker set")?
            .parse()?;
    }
    ensure!(
        fields.next().is_none(),
        "Unexpected data after device marker set"
    );
    let preset = Preset(words);
    preset.validate()?;
    Ok(Some(preset))
}

fn write(conn: &mut impl Console, slot: u8, preset: &Preset, overwrite: bool) -> Result<bool> {
    preset.validate()?;
    if !preset.fits(crate::device::Limits::LEGACY) {
        let limits = crate::device::Limits::query(conn).unwrap_or(crate::device::Limits::LEGACY);
        preset.check_range(limits)?;
    }
    if read(conn, slot)?.is_some() && !overwrite {
        return Ok(false);
    }
    let fields = preset.0.map(|v| v.to_string()).join(" ");
    let reply = conn.command(&format!("mset {slot} {fields} !"))?;
    ensure!(
        reply.trim() == "OK",
        "Device did not confirm saving slot {slot}. Reply: {reply:?}"
    );
    ensure!(
        read(conn, slot)?.as_ref() == Some(preset),
        "Device slot {slot} failed readback verification"
    );
    Ok(true)
}

pub(crate) enum Outcome {
    Loaded(String, MarkerSet),
    Verified(String),
    Occupied(String, u8, Option<String>, Preset),
}
pub(crate) type Job = thread::JoinHandle<Result<Outcome>>;

impl Studio {
    pub(crate) fn poll_marker_transfer(&mut self) {
        if !self
            .marker_manager
            .transfer
            .as_ref()
            .is_some_and(|job| job.is_finished())
        {
            return;
        }
        let result = self.marker_manager.transfer.take().unwrap().join();
        self.marker_manager.message = match result {
            Ok(Ok(Outcome::Loaded(base, set))) => {
                let mut name = base.clone();
                for i in 2.. {
                    if !self.display.marker_sets.contains_key(&name) {
                        break;
                    }
                    name = format!("{base} ({i})");
                }
                self.display.marker_sets.insert(name.clone(), set);
                self.marker_manager.name = name.clone();
                self.marker_manager.write_source = None;
                self.marker_manager.selected_id = None;
                match self.display.load_set(&name, &self.data) {
                    Ok(()) => format!(
                        "Loaded {} markers from {base}. Saved as {name}.",
                        self.display.pins.len()
                    ),
                    Err(e) => e.to_string(),
                }
            }
            Ok(Ok(Outcome::Verified(msg))) => msg,
            Ok(Ok(Outcome::Occupied(port, slot, source, preset))) => {
                self.marker_manager.confirm = Some((port, slot, source, preset));
                format!("Slot {slot} already contains a preset.")
            }
            Ok(Err(e)) => format!("{e:#}"),
            Err(_) => "Marker transfer interrupted".into(),
        };
        self.status.clone_from(&self.marker_manager.message);
    }

    pub(super) fn marker_transfer_controls(&mut self, ui: &mut egui::Ui) {
        let blocked = if self.demo {
            Some("Choose Instrument as the acquisition source to transfer markers.")
        } else if self.port.trim().is_empty() {
            Some("Select a USB port to transfer markers.")
        } else if self.job.is_some() {
            Some("Wait for the sweep to finish, or stop repeat sweep.")
        } else {
            self.usb_activity()
        };
        let ready = blocked.is_none();
        ui.separator();
        ui.strong("Device marker sets");
        if let Some(reason) = blocked {
            ui.label(reason);
        }
        let import = ui
            .horizontal_wrapped(|ui| {
                ui.label("Device slot");
                for n in 1..=3 {
                    ui.selectable_value(&mut self.marker_manager.slot, n, n.to_string());
                }
                ui.add_enabled(ready, egui::Button::new("Read and load slot"))
                    .clicked()
            })
            .inner;
        let slot = self.marker_manager.slot;
        let export = ui
            .horizontal_wrapped(|ui| {
                ui.label("Write source");
                egui::ComboBox::from_id_salt("device-write-source")
                    .selected_text(
                        self.marker_manager
                            .write_source
                            .as_deref()
                            .unwrap_or("Current markers"),
                    )
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut self.marker_manager.write_source,
                            None,
                            "Current markers",
                        );
                        for name in self.display.marker_sets.keys() {
                            ui.selectable_value(
                                &mut self.marker_manager.write_source,
                                Some(name.clone()),
                                name,
                            );
                        }
                    });
                let source = self.marker_manager.write_source.as_ref();
                let available =
                    source.is_none_or(|name| self.display.marker_sets.contains_key(name));
                ui.add_enabled(
                    ready && available,
                    egui::Button::new(format!("Write to slot {slot}")),
                )
                .clicked()
            })
            .inner;
        if self
            .marker_manager
            .confirm
            .as_ref()
            .is_some_and(|(port, n, source, _)| {
                port != &self.port || *n != slot || source != &self.marker_manager.write_source
            })
            || import
        {
            self.marker_manager.confirm = None;
        }
        let source = self.marker_manager.write_source.as_ref();
        let name = source.cloned().unwrap_or_else(|| "Current markers".into());
        let available = source.is_none_or(|name| self.display.marker_sets.contains_key(name));
        let mut send = false;
        if self.marker_manager.confirm.is_some() {
            ui.label(format!("Save “{name}” over device slot {slot}?"));
            ui.horizontal(|ui| {
                send = ui
                    .add_enabled(ready && available, egui::Button::new("Confirm write"))
                    .clicked();
                if ui.button("Cancel").clicked() {
                    self.marker_manager.confirm = None;
                }
            });
        }
        if !send && !export && !import {
            return;
        }
        let preset = if send || export {
            let encoded = match source {
                Some(saved) => Preset::from_set(&self.display.marker_sets[saved]),
                None => Preset::from_set(&MarkerSet {
                    pins: self.display.pins.clone(),
                    search: self.display.search,
                    device_preset: None,
                }),
            };
            match encoded.and_then(|p| {
                p.check_range(self.limits())?;
                Ok(p)
            }) {
                Ok(p) => Some(p),
                Err(e) => {
                    self.marker_manager.message = e.to_string();
                    return;
                }
            }
        } else {
            None
        };
        let source = source.cloned();
        let overwrite = send
            && self
                .marker_manager
                .confirm
                .as_ref()
                .is_some_and(|(_, _, _, p)| Some(p) == preset.as_ref());
        self.marker_manager.confirm = None;
        let access = self.usb.access.clone();
        let port = self.port.trim().to_owned();
        let ctx = ui.ctx().clone();
        self.marker_manager.message = format!("Transferring device slot {slot}…");
        self.marker_manager.transfer = Some(thread::spawn(move || {
            let result = (|| {
                let _guard = access
                    .lock()
                    .map_err(|_| anyhow::anyhow!("USB access interrupted"))?;
                let mut conn = Usb::open(&port)?;
                if let Some(p) = preset {
                    if !write(&mut conn, slot, &p, overwrite)? {
                        return Ok(Outcome::Occupied(port, slot, source, p));
                    }
                    Ok(Outcome::Verified(format!(
                        "Saved and verified {name} in slot {slot}."
                    )))
                } else {
                    let p = read(&mut conn, slot)?
                        .with_context(|| format!("Device slot {slot} is empty"))?;
                    Ok(Outcome::Loaded(
                        format!("Device slot {slot}"),
                        p.studio_set(),
                    ))
                }
            })();
            ctx.request_repaint();
            result
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    struct Script(VecDeque<(&'static str, &'static str)>);
    impl Console for Script {
        fn command(&mut self, command: &str) -> Result<String> {
            let (expected, reply) = self.0.pop_front().expect("unexpected USB request");
            assert_eq!(command, expected);
            Ok(reply.into())
        }
    }

    #[test]
    fn read_completion_loads_returned_markers_and_saves_a_copy() {
        let mut studio = Studio::new();
        let set = Preset([0, 7100000, 0, 0, 0, 0, 0, 0, 0]).studio_set();
        studio.display.pins = vec![Pin::manual(4, 1000000)];
        studio.marker_manager.transfer = Some(thread::spawn(|| {
            Ok(Outcome::Loaded("Device slot 2".into(), set))
        }));
        while !studio
            .marker_manager
            .transfer
            .as_ref()
            .unwrap()
            .is_finished()
        {
            thread::yield_now();
        }
        studio.poll_marker_transfer();
        assert_eq!(studio.display.pins.len(), 1);
        assert_eq!(studio.display.pins[0].hz, 7100000);
        assert!(
            studio
                .display
                .marker_sets
                .contains_key(&studio.marker_manager.name)
        );
        assert!(studio.marker_manager.message.contains("Loaded 1"));
    }

    #[test]
    fn confirmation_visible_with_eight_pins_in_a_short_window() {
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(550., 402.));
        let mut studio = Studio::new();
        studio.port = "test".into();
        studio.demo = false;
        studio.marker_manager.open = true;
        studio.marker_manager.confirm = Some((studio.port.clone(), 1, None, Preset([0; 9])));
        studio.display.pins = (1..=8).map(|i| Pin::manual(i, i * 1000000)).collect();
        for frame in 0..4 {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ui| studio.marker_window(ui.ctx()),
            );
            out.textures_delta.clear();
            if frame == 3 {
                for label in ["Read and load slot", "Confirm write", "Cancel"] {
                    assert!(out.shapes.iter().any(|s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==label && s.clip_rect.intersect(screen).expand(1.).contains_rect(t.visual_bounding_rect()))), "{label} clipped");
                }
            }
        }
    }

    #[test]
    #[ignore = "requires a connected NanoVNA-F with mset support"]
    fn read_live_device_slots() -> Result<()> {
        let mut usb = Usb::open(&std::env::var("NANOVNA_PORT")?)?;
        for slot in 1..=3 {
            match read(&mut usb, slot)? {
                None => println!("Slot {slot} is empty"),
                Some(preset) => {
                    let set = preset.clone().studio_set();
                    ensure!(Preset::from_set(&set)? == preset, "Imported slot changed");
                    println!("Slot {slot} imported: {} markers", set.pins.len());
                }
            }
        }
        Ok(())
    }

    #[test]
    fn imported_firmware_fixture_survives_save_and_verified_write() {
        // Firmware's ARM test uses a requested auto count exceeding the eligible slots.
        const RECORD: &str = "MSET1 16354 50000 0 1000000000 17000123 0 0 0 1000000000";
        let mut conn = Script(VecDeque::from([
            ("mset 2", RECORD),
            ("mset 3", "EMPTY"),
            (
                "mset 3 16354 50000 0 1000000000 17000123 0 0 0 1000000000 !",
                "OK",
            ),
            ("mset 3", RECORD),
        ]));
        let set = read(&mut conn, 2).unwrap().unwrap().studio_set();
        assert_eq!(set.pins.len(), 4);
        let saved = serde_json::to_string(&set).unwrap();
        let restored = serde_json::from_str(&saved).unwrap();
        assert!(write(&mut conn, 3, &Preset::from_set(&restored).unwrap(), false).unwrap());
        assert!(conn.0.is_empty());
    }

    #[test]
    fn studio_slots_and_tracking_survive_transfer() {
        let mut auto = Pin::manual(8, 0);
        auto.automatic = true;
        auto.search = Some(Search::Peaks);
        let mut set = MarkerSet {
            device_preset: None,
            search: Search::Both,
            pins: vec![Pin::manual(3, 7100000), auto.clone()],
        };
        let restored = Preset::from_set(&set).unwrap().studio_set();
        assert_eq!(restored.search, Search::Peaks);
        assert_eq!(
            restored
                .pins
                .iter()
                .map(|p| (p.id, p.hz, p.automatic))
                .collect::<Vec<_>>(),
            [(3, 7100000, false), (8, 0, true)]
        );
        auto.id = 5;
        auto.search = Some(Search::Dips);
        set.pins.push(auto);
        assert!(Preset::from_set(&set).is_err());
    }

    #[test]
    fn extended_marker_write_checks_connected_device() -> Result<()> {
        let preset = Preset([0, 2700000000, 0, 0, 0, 0, 0, 0, 0]);
        let mut old = Script(VecDeque::from([(
            "hostscan limits",
            "Invalid grid or mode",
        )]));
        assert!(write(&mut old, 1, &preset, false).is_err());
        let mut new = Script(VecDeque::from([
            ("hostscan limits", "limits 1 10000 2700000000"),
            ("mset 1", "EMPTY"),
            ("mset 1 0 2700000000 0 0 0 0 0 0 0 !", "OK"),
            ("mset 1", "MSET1 0 2700000000 0 0 0 0 0 0 0"),
        ]));
        assert!(write(&mut new, 1, &preset, false)?);
        Ok(())
    }

    #[test]
    fn occupied_slot_requires_explicit_overwrite() {
        let mut conn = Script(VecDeque::from([(
            "mset 1",
            "MSET1 0 7100000 0 0 0 0 0 0 0",
        )]));
        assert!(!write(&mut conn, 1, &Preset([0; 9]), false).unwrap());
        assert!(conn.0.is_empty());
    }

    #[test]
    fn unsupported_probe_stops_write_and_mismatched_readback_fails() {
        let p = Preset([0; 9]);
        for invalid in ["unknown command", "MSET1 32 0", "MSET1 36 0 0 0 0 0 0 0 0"] {
            assert!(
                write(
                    &mut Script(VecDeque::from([("mset 1", invalid)])),
                    1,
                    &p,
                    false
                )
                .is_err()
            );
        }
        let mut conn = Script(VecDeque::from([
            ("mset 1", "EMPTY"),
            ("mset 1 0 0 0 0 0 0 0 0 0 !", "OK"),
            ("mset 1", "MSET1 1 0 0 0 0 0 0 0 0"),
        ]));
        assert!(write(&mut conn, 1, &p, false).is_err());
        assert!(conn.0.is_empty());
    }
}
