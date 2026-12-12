use crate::{
    Studio,
    chart::{View, marker_color},
    device::Point,
    settings::{DisplaySettings, Pin, nearest},
};
use anyhow::{Result, ensure};
use eframe::egui::{self, Button, DragValue};
use serde::{Deserialize, Serialize};

#[derive(Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Search {
    #[default]
    Dips,
    Peaks,
    Both,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct MarkerSet {
    pins: Vec<Pin>,
    search: Search,
}
pub struct Manager {
    pub open: bool,
    frequency: f64,
    name: String,
    message: String,
}
impl Default for Manager {
    fn default() -> Self {
        Self {
            open: false,
            frequency: 7.1,
            name: String::new(),
            message: String::new(),
        }
    }
}

impl DisplaySettings {
    pub fn auto_count(&self) -> usize {
        self.pins.iter().filter(|p| p.automatic).count()
    }
    pub fn configure_auto(&mut self, count: usize, search: Search, data: &[Point]) -> Result<()> {
        ensure!(count <= 7, "Choose up to seven automatic markers");
        self.search = search;
        let mut kept = 0;
        self.pins.retain(|p| {
            if p.automatic {
                kept += 1;
            }
            !p.automatic || kept <= count
        });
        while self.auto_count() < count {
            let id = (1..)
                .find(|id| self.pins.iter().all(|p| p.id != *id))
                .unwrap();
            self.pins.push(Pin {
                automatic: true,
                ..Pin::manual(id, 0)
            });
        }
        self.find_markers(data);
        Ok(())
    }
    pub fn save_set(&mut self, name: &str) -> Result<()> {
        let name = name.trim();
        ensure!(
            !name.is_empty() && name.chars().count() <= 48,
            "Enter a set name of 1–48 characters"
        );
        self.marker_sets.insert(
            name.to_owned(),
            MarkerSet {
                pins: self.pins.clone(),
                search: self.search,
            },
        );
        Ok(())
    }
    pub fn load_set(&mut self, name: &str, data: &[Point]) -> Result<()> {
        let set = self
            .marker_sets
            .get(name.trim())
            .ok_or_else(|| anyhow::anyhow!("Choose an existing marker set"))?;
        self.pins = set.pins.clone();
        self.search = set.search;
        self.find_markers(data);
        Ok(())
    }
    pub fn find_markers(&mut self, data: &[Point]) {
        let mut slots: Vec<_> = self
            .pins
            .iter()
            .enumerate()
            .filter(|(_, p)| p.automatic && !p.disabled)
            .map(|(i, p)| (i, p.hz))
            .collect();
        if slots.is_empty() {
            return;
        }
        let reserved: std::collections::HashSet<_> = self
            .pins
            .iter()
            .filter(|p| !p.automatic && !p.disabled)
            .filter_map(|p| nearest(data, p.hz))
            .collect();
        let values: Vec<_> = data.iter().map(|p| View::Swr.value(*p)).collect();
        // A shoulder ends at the next reversal or invalid sample. Rank by the weaker
        // side's change in reflection magnitude so high SWR does not dominate.
        let mut best = Vec::new();
        let mut i = 1;
        while i + 1 < values.len() {
            let start = i;
            let v = values[i];
            while i + 1 < values.len() && values[i + 1] == v {
                i += 1
            }
            let end = i;
            i += 1;
            if !v.is_finite() || i >= values.len() {
                continue;
            }
            let (l, r) = (values[start - 1], values[i]);
            if !l.is_finite() || !r.is_finite() {
                continue;
            }
            let peak = v > l && v > r;
            let dip = v < l && v < r;
            if !(peak && self.search != Search::Dips || dip && self.search != Search::Peaks) {
                continue;
            }
            let middle = start + (end - start) / 2;
            if reserved.contains(&middle) {
                continue;
            }
            let outward = |a: f64, b: f64| a.is_finite() && if peak { a <= b } else { a >= b };
            let (mut left, mut right) = (start - 1, end + 1);
            while left > 0 && outward(values[left - 1], values[left]) {
                left -= 1
            }
            while right + 1 < values.len() && outward(values[right + 1], values[right]) {
                right += 1
            }
            let shoulder = if peak {
                values[left].max(values[right])
            } else {
                values[left].min(values[right])
            };
            if (v - shoulder).abs() < 0.02 {
                continue;
            }
            let prominence = (2. / (1. + v) - 2. / (1. + shoulder)).abs();
            let pos = best.partition_point(|&(score, _, _)| score >= prominence);
            if pos < slots.len() {
                best.insert(pos, (prominence, data[middle].hz, peak));
                best.truncate(slots.len());
            }
        }
        for &(slot, _) in &slots {
            self.pins[slot].hz = 0
        }
        for (_, hz, peak) in best {
            let n = slots
                .iter()
                .enumerate()
                .min_by_key(|(_, (_, old))| {
                    if *old == 0 {
                        u32::MAX
                    } else {
                        old.abs_diff(hz)
                    }
                })
                .unwrap()
                .0;
            let (slot, _) = slots.remove(n);
            self.pins[slot].hz = hz;
            self.pins[slot].peak = peak;
        }
    }
}
impl Studio {
    pub fn marker_window(&mut self, ctx: &egui::Context) {
        if !self.marker_manager.open {
            return;
        }
        let mut open = true;
        egui::Window::new("Manage markers")
            .open(&mut open)
            .default_width(540.)
            .resizable(true)
            .vscroll(true)
            .show(ctx, |ui| {
                ui.heading("Automatic SWR markers");
                ui.horizontal_wrapped(|ui| {
                    let mut count = self.display.auto_count();
                    let mut search = self.display.search;
                    ui.label("Count");
                    ui.add(DragValue::new(&mut count).range(0..=7));
                    for (kind, label) in [
                        (Search::Dips, "Dips"),
                        (Search::Peaks, "Peaks"),
                        (Search::Both, "Both"),
                    ] {
                        ui.selectable_value(&mut search, kind, label);
                    }
                    if count != self.display.auto_count() || search != self.display.search {
                        let _ = self.display.configure_auto(count, search, &self.data);
                    }
                });
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    ui.label("Manual frequency");
                    ui.add(
                        DragValue::new(&mut self.marker_manager.frequency)
                            .range(0.05..=1000.)
                            .max_decimals(6)
                            .speed(0.001)
                            .suffix(" MHz"),
                    );
                    if ui.button("Add manual").clicked() {
                        self.display
                            .pin((self.marker_manager.frequency * 1e6).round() as u32);
                        self.display.find_markers(&self.data);
                    }
                    if ui
                        .add_enabled(
                            !self.comparing && self.marker < self.data.len(),
                            Button::new("Pin cursor"),
                        )
                        .clicked()
                    {
                        self.display.pin(self.data[self.marker].hz);
                        self.display.find_markers(&self.data);
                    }
                    if ui
                        .add_enabled(
                            !self.data.is_empty() && !self.comparing,
                            Button::new("Pin lowest SWR"),
                        )
                        .clicked()
                        && let Some((i, p)) = self
                            .data
                            .iter()
                            .enumerate()
                            .filter(|(_, p)| View::Swr.value(**p).is_finite())
                            .min_by(|(_, a), (_, b)| {
                                View::Swr.value(**a).total_cmp(&View::Swr.value(**b))
                            })
                    {
                        self.display.pin(p.hz);
                        self.marker = i;
                        self.display.find_markers(&self.data);
                    }
                });
                let mut remove = None;
                let mut changed = false;
                for pin in &mut self.display.pins {
                    ui.push_id(pin.id, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            let mut enabled = !pin.disabled;
                            if ui.checkbox(&mut enabled, "On").changed() {
                                pin.disabled = !enabled;
                                changed = true
                            }
                            ui.colored_label(marker_color(pin.id), format!("M{}", pin.id));
                            if pin.automatic {
                                if pin.hz == 0 {
                                    ui.label("Auto · waiting for a match");
                                } else {
                                    ui.label(format!(
                                        "Auto {} · {:.6} MHz",
                                        if pin.peak { "peak" } else { "dip" },
                                        pin.hz as f64 / 1e6
                                    ));
                                    if ui.button("Make manual").clicked() {
                                        pin.automatic = false;
                                        changed = true
                                    }
                                }
                            } else {
                                let mut mhz = pin.hz as f64 / 1e6;
                                if ui
                                    .add(
                                        DragValue::new(&mut mhz)
                                            .range(0.05..=1000.)
                                            .max_decimals(6)
                                            .speed(0.001)
                                            .suffix(" MHz"),
                                    )
                                    .changed()
                                {
                                    pin.hz = (mhz * 1e6).round() as u32;
                                    changed = true
                                }
                            }
                            if let Some(i) = nearest(&self.data, pin.hz)
                                && ui
                                    .add_enabled(
                                        !pin.disabled && !self.comparing,
                                        Button::new("Go"),
                                    )
                                    .clicked()
                            {
                                self.marker = i
                            }
                            if ui.button("Delete").clicked() {
                                remove = Some(pin.id)
                            }
                        });
                    });
                }
                if let Some(id) = remove {
                    self.display.pins.retain(|p| p.id != id);
                    changed = true
                }
                if changed {
                    self.display.find_markers(&self.data);
                }
                ui.separator();
                ui.heading("Marker sets");
                ui.horizontal_wrapped(|ui| {
                    egui::ComboBox::from_id_salt("saved-marker-sets")
                        .selected_text("Saved sets")
                        .show_ui(ui, |ui| {
                            for name in self.display.marker_sets.keys() {
                                ui.selectable_value(
                                    &mut self.marker_manager.name,
                                    name.clone(),
                                    name,
                                );
                            }
                        });
                    ui.add(
                        egui::TextEdit::singleline(&mut self.marker_manager.name)
                            .hint_text("Set name")
                            .desired_width(145.)
                            .char_limit(48),
                    );
                    let name = self.marker_manager.name.trim();
                    let exists = self.display.marker_sets.contains_key(name);
                    if ui
                        .add_enabled(
                            !name.is_empty(),
                            Button::new(if exists { "Replace set" } else { "Save set" }),
                        )
                        .clicked()
                    {
                        self.marker_manager.message = match self.display.save_set(name) {
                            Ok(()) => format!("Saved {name}"),
                            Err(e) => e.to_string(),
                        };
                    }
                    if ui.add_enabled(exists, Button::new("Load")).clicked() {
                        let _ = self.display.load_set(name, &self.data);
                        self.marker_manager.message = format!("Loaded {name}");
                    }
                    if ui.add_enabled(exists, Button::new("Delete set")).clicked() {
                        self.display.marker_sets.remove(name);
                        self.marker_manager.message = format!("Deleted {name}");
                    }
                });
                ui.label(&self.marker_manager.message);
            });
        self.marker_manager.open = open;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use num_complex::Complex64;
    fn trace(swr: &[f64]) -> Vec<Point> {
        swr.iter()
            .enumerate()
            .map(|(i, v)| Point {
                hz: 100_000 + i as u32 * 1000,
                s11: Complex64::new((v - 1.) / (v + 1.), 0.),
                s21: Complex64::default(),
            })
            .collect()
    }
    #[test]
    fn automatic_search_handles_plateaus_gaps_and_manual_markers() {
        let mut display = DisplaySettings::default();
        let data = trace(&[5., 2., 2., 2., 6., 3., 5., f64::NAN, 1., 2.]);
        display.configure_auto(7, Search::Both, &data).unwrap();
        let found = |d: &DisplaySettings| {
            d.pins
                .iter()
                .filter(|p| p.automatic && p.hz > 0)
                .map(|p| (p.hz, p.peak))
                .collect::<Vec<_>>()
        };
        let hits = found(&display);
        assert_eq!(hits.len(), 3);
        for hit in [(102000, false), (104000, true), (105000, false)] {
            assert!(hits.contains(&hit))
        }
        display.pin(102000);
        display.configure_auto(3, Search::Dips, &data).unwrap();
        assert_eq!(found(&display), vec![(105000, false)]);
        display.configure_auto(2, Search::Peaks, &data).unwrap();
        assert_eq!(found(&display), vec![(104000, true)]);
        display.find_markers(&trace(&[2., 2., 2.]));
        assert!(found(&display).is_empty());
        assert_eq!(display.auto_count(), 2);
    }
    #[test]
    fn saved_sets_survive_preferences_and_recalculate_on_recall() {
        let mut settings: DisplaySettings =
            serde_json::from_str(r#"{"pins":[{"id":5,"hz":90000}]}"#).unwrap();
        assert!(!settings.pins[0].automatic && !settings.pins[0].disabled);
        settings.pins[0].disabled = true;
        settings
            .configure_auto(1, Search::Dips, &trace(&[4., 2., 4., 4.]))
            .unwrap();
        settings.save_set("HF").unwrap();
        let encoded = serde_json::to_string(&settings).unwrap();
        let mut restored: DisplaySettings = serde_json::from_str(&encoded).unwrap();
        restored.pins.clear();
        restored.load_set("HF", &trace(&[4., 4., 2., 4.])).unwrap();
        assert!(restored.pins[0].disabled);
        assert_eq!(restored.pins[1].hz, 102000);
        assert!(restored.configure_auto(8, Search::Both, &[]).is_err());
        assert!(restored.save_set(" ").is_err());
    }
}
