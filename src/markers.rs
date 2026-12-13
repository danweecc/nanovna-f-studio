mod transfer;
use crate::{
    Studio,
    chart::{View, marker_color},
    device::Point,
    settings::{DisplaySettings, Pin, nearest},
};
use anyhow::{Result, ensure};
use eframe::egui::{self, Button, DragValue};
use serde::{Deserialize, Serialize};

const MAX_AUTO_MARKERS: usize = 8;

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Search {
    #[default]
    Dips,
    Peaks,
    Both,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct MarkerSet {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    device_preset: Option<transfer::Preset>,
    pins: Vec<Pin>,
    search: Search,
}
pub struct Manager {
    pub(crate) transfer: Option<transfer::Job>,
    slot: u8,
    write_source: Option<String>,
    confirm: Option<(String, u8, Option<String>, transfer::Preset)>,
    pub open: bool,
    table_open: Option<bool>,
    pub(crate) selected_id: Option<u32>,
    frequency: f64,
    name: String,
    message: String,
}
impl Default for Manager {
    fn default() -> Self {
        Self {
            open: false,
            transfer: None,
            slot: 1,
            confirm: None,
            write_source: None,
            table_open: None,
            selected_id: None,
            frequency: 7.1,
            name: String::new(),
            message: String::new(),
        }
    }
}

// Highest saddle on each side of a sample before a deeper valley or a gap.
// Each stack entry summarizes a span; every entry is pushed and popped at most once.
fn dip_shoulders(values: &[f64], data: &[Point], reverse: bool) -> Vec<f64> {
    let mut shoulders = vec![0.; values.len()];
    let mut spans: Vec<(usize, f64)> = Vec::new();
    let nearby_hz = data
        .first()
        .zip(data.last())
        .map_or(0, |(a, b)| b.hz.abs_diff(a.hz) / 50);
    for offset in 0..values.len() {
        let i = if reverse {
            values.len() - 1 - offset
        } else {
            offset
        };
        let floor = values[i];
        if !floor.is_finite() {
            spans.clear();
            continue;
        }
        let mut high = floor;
        // Equal valleys give precedence to the earlier one.
        while spans
            .last()
            .is_some_and(|&(j, _)| values[j] > floor || (reverse && values[j] == floor))
        {
            high = high.max(spans.pop().unwrap().1);
        }
        // Within 2% of the sweep span, a shallow saddle generally belongs to
        // the same trough. Keep the measured crest in the stack so suppression
        // of a ripple never reduces the prominence of the wider resonance.
        let shallow_neighbour = spans.last().is_some_and(|&(j, _)| {
            data[i].hz.abs_diff(data[j].hz) <= nearby_hz && high < floor * 1.12
        });
        shoulders[i] = if shallow_neighbour { floor } else { high };
        spans.push((i, high));
    }
    shoulders
}

impl DisplaySettings {
    pub fn marker_at_sample(
        &self,
        data: &[Point],
        index: usize,
        preferred: Option<u32>,
    ) -> Option<u32> {
        if self.hide_markers {
            return None;
        }
        self.pins
            .iter()
            .filter(|p| !p.disabled && p.hz != 0 && nearest(data, p.hz) == Some(index))
            .min_by_key(|p| (Some(p.id) != preferred, p.id))
            .map(|p| p.id)
    }

    pub fn auto_count(&self) -> usize {
        self.pins.iter().filter(|p| p.automatic).count()
    }
    pub fn set_marker_type(
        &mut self,
        id: u32,
        search: Option<Search>,
        fallback: u32,
        data: &[Point],
    ) -> Result<()> {
        let count = self.auto_count();
        let pin = self
            .pins
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or_else(|| anyhow::anyhow!("Marker has been removed"))?;
        ensure!(
            search.is_none() || pin.automatic || count < MAX_AUTO_MARKERS,
            "All {MAX_AUTO_MARKERS} automatic marker slots are in use"
        );
        pin.automatic = search.is_some();
        pin.search = search;
        if !pin.automatic && pin.hz == 0 {
            pin.hz = fallback;
        }
        self.find_markers(data);
        Ok(())
    }
    pub fn configure_auto(&mut self, count: usize, search: Search, data: &[Point]) -> Result<()> {
        ensure!(
            count <= MAX_AUTO_MARKERS,
            "Choose up to {MAX_AUTO_MARKERS} automatic markers"
        );
        if self.search != search {
            for p in &mut self.pins {
                p.search = None;
            }
        }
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
                device_preset: None,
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
        let left_saddles = dip_shoulders(&values, data, false);
        let right_saddles = dip_shoulders(&values, data, true);
        let mut lowest_dip: Option<(f64, u32)> = None;
        let mut best_by_kind = [Vec::new(), Vec::new()];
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
            if !peak && !dip {
                continue;
            }
            let middle = start + (end - start) / 2;
            if reserved.contains(&middle) {
                continue;
            }
            // A ripple at the bottom of a broad resonance can give the lowest
            // measured dip a very small shoulder. Always retain that dip.
            if dip && lowest_dip.is_none_or(|(swr, _)| v < swr) {
                lowest_dip = Some((v, data[middle].hz));
            }
            let shoulder = if dip {
                left_saddles[start].min(right_saddles[end])
            } else {
                let (mut left, mut right) = (start - 1, end + 1);
                while left > 0 && values[left - 1].is_finite() && values[left - 1] <= values[left] {
                    left -= 1;
                }
                while right + 1 < values.len()
                    && values[right + 1].is_finite()
                    && values[right + 1] <= values[right]
                {
                    right += 1;
                }
                values[left].max(values[right])
            };
            // Require a distinct rise out of a valley before spending another marker
            // on it. The deepest eligible dip is retained separately above.
            let separation = if dip { (0.03 * v).max(0.05) } else { 0.02 };
            if (v - shoulder).abs() < separation {
                continue;
            }
            let prominence = (2. / (1. + v) - 2. / (1. + shoulder)).abs();
            let best = &mut best_by_kind[usize::from(peak)];
            let pos = best.partition_point(|&(score, _, _)| score >= prominence);
            if pos < slots.len() {
                best.insert(pos, (prominence, data[middle].hz, peak));
                best.truncate(slots.len());
            }
        }
        for &(slot, _) in &slots {
            self.pins[slot].hz = 0
        }
        let mut best: Vec<_> = best_by_kind.into_iter().flatten().collect();
        best.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        let lowest_hz = lowest_dip.map(|(_, hz)| hz);
        let ranked = best
            .into_iter()
            .filter_map(|(_, hz, peak)| (peak || Some(hz) != lowest_hz).then_some((hz, peak)));
        for (hz, peak) in lowest_hz.into_iter().map(|hz| (hz, false)).chain(ranked) {
            let n = slots
                .iter()
                .enumerate()
                .filter(
                    |(_, (idx, _))| match self.pins[*idx].search.unwrap_or(self.search) {
                        Search::Peaks => peak,
                        Search::Dips => !peak,
                        Search::Both => true,
                    },
                )
                .min_by_key(|(_, (idx, old))| {
                    (
                        self.pins[*idx].search.unwrap_or(self.search) == Search::Both,
                        if *old == 0 {
                            u32::MAX
                        } else {
                            old.abs_diff(hz)
                        },
                    )
                })
                .map(|(n, _)| n);
            let Some(n) = n else { continue };
            let (slot, _) = slots.remove(n);
            self.pins[slot].hz = hz;
            self.pins[slot].peak = peak;
        }
    }
}
fn type_selector(
    ui: &mut egui::Ui,
    pin: &Pin,
    default: Search,
    auto_count: usize,
    edit: &mut Option<(u32, Option<Search>)>,
) {
    let current = pin.automatic.then(|| pin.search.unwrap_or(default));
    let choices = [
        (None, "Manual"),
        (Some(Search::Dips), "Auto dip"),
        (Some(Search::Peaks), "Auto peak"),
        (Some(Search::Both), "Dip or peak"),
    ];
    let text = choices.iter().find(|(kind, _)| *kind == current).unwrap().1;
    egui::ComboBox::from_id_salt(("marker-type", pin.id))
        .width(93.)
        .selected_text(text)
        .show_ui(ui, |ui| {
            for (kind, name) in choices {
                if ui
                    .add_enabled_ui(
                        kind.is_none() || pin.automatic || auto_count < MAX_AUTO_MARKERS,
                        |ui| ui.selectable_label(current == kind, name),
                    )
                    .inner
                    .clicked()
                    && current != kind
                {
                    *edit = Some((pin.id, kind));
                }
            }
        })
        .response
        .on_hover_text("Change tracking for this marker");
}

fn marker_reading(view: View, p: Point) -> String {
    match view {
        View::Swr => crate::chart::compact_swr(p),
        View::Smith => {
            let z = 50. * (1. + p.s11) / (1. - p.s11);
            if z.re.is_finite() && z.im.is_finite() {
                format!("{:.2} {:+.2}j Ω", z.re, z.im)
            } else {
                "Z undefined".into()
            }
        }
        _ => {
            let value = view.value(p);
            if value.is_nan() {
                return "Unavailable".into();
            }
            match view {
                View::S11 => format!("S11 {value:.2} dB"),
                View::S21 => format!("S21 {value:.2} dB"),
                _ => format!("S21 {value:.1}°"),
            }
        }
    }
}

impl Studio {
    pub(crate) fn change_marker_type(&mut self, id: u32, kind: Option<Search>) -> Result<()> {
        let hz = self
            .data
            .get(self.marker)
            .map(|p| p.hz)
            .unwrap_or((self.marker_manager.frequency * 1e6).round() as u32);
        self.display.set_marker_type(id, kind, hz, &self.data)
    }
    pub fn marker_dock(&mut self, ui: &mut egui::Ui) -> Option<egui::Rect> {
        if self.display.hide_markers {
            return None;
        }
        let mut pins: Vec<_> = self.display.pins.iter().filter(|p| !p.disabled).collect();
        if pins.is_empty() {
            return None;
        }
        let auto_count = self.display.auto_count();
        let mut edit = None;
        pins.sort_by_key(|p| p.id);
        let selected = pins
            .iter()
            .copied()
            .find(|p| Some(p.id) == self.marker_manager.selected_id)
            .unwrap_or(pins[0]);
        let height = ui.available_height();
        let expanded = self
            .marker_manager
            .table_open
            .unwrap_or(pins.len() > 2 && height >= 540.);
        let swr_only = !self.vna.options.active && (self.comparing || self.view == View::Swr);
        let available = ui
            .available_rect_before_wrap()
            .intersect(ui.clip_rect())
            .width();
        let mono = egui::TextStyle::Monospace.resolve(ui.style());
        let char_width = ui
            .painter()
            .layout_no_wrap("0".into(), mono, egui::Color32::WHITE)
            .size()
            .x;
        // Reserve the scrollbar and panel margins before distributing groups.
        let reading_chars = if swr_only { 9 } else { 35 };
        let group_width = 45. + (11 + reading_chars) as f32 * char_width + 105. + 4. * 8.;
        let groups = (((available - 32.) / group_width) as usize)
            .clamp(1, 3)
            .min(pins.len());
        let stacked = available - 32. < group_width;
        let rows = pins.len().div_ceil(groups);
        let row_height =
            ui.spacing().interact_size.y.max(
                ui.text_style_height(&egui::TextStyle::Body) + 2. * ui.spacing().button_padding.y,
            ) + 3.;
        let panel_height = if expanded {
            (56. + row_height * ((rows + 1) * if stacked { 2 } else { 1 }) as f32)
                .min((height * 0.25).max(96.))
        } else {
            34.
        };
        let mut jump_to_last = false;
        let comparing = self.comparing;
        let metric = if self.vna.options.active || comparing {
            View::Swr
        } else {
            self.view
        };
        let reading = |hz| match nearest(&self.data, hz) {
            None if hz == 0 => "No match".into(),
            None if self.data.is_empty() => "No sweep".into(),
            None => "Off span".into(),
            Some(i)
                if self.vna.options.active
                    && self.data[i].s21.re.is_finite()
                    && self.data[i].s21.im.is_finite() =>
            {
                format!(
                    "{} · {}",
                    marker_reading(View::Swr, self.data[i]),
                    marker_reading(View::S21, self.data[i])
                )
            }
            Some(i) => marker_reading(metric, self.data[i]),
        };
        let dock = egui::Panel::bottom("marker-results")
            .exact_size(panel_height)
            .resizable(false)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 3.;
                ui.horizontal(|ui| {
                    if ui
                        .add(Button::new(format!("Markers ({})", pins.len())).selected(expanded))
                        .on_hover_text(if expanded {
                            "Collapse marker table"
                        } else {
                            "Expand marker table"
                        })
                        .clicked()
                    {
                        self.marker_manager.table_open = Some(!expanded);
                    }
                    if expanded {
                        if 56. + row_height * ((rows + 1) * if stacked { 2 } else { 1 }) as f32
                            > panel_height
                            && ui
                                .small_button("Last marker")
                                .on_hover_text("Scroll to the last marker")
                                .clicked()
                        {
                            jump_to_last = true;
                        }
                        if comparing {
                            ui.weak("Latest Studio sweep");
                        }
                    } else {
                        let label = |id| {
                            egui::RichText::new(format!("M{id}"))
                                .strong()
                                .color(marker_color(id))
                        };
                        egui::ComboBox::from_id_salt("marker-readout")
                            .width(56.)
                            .selected_text(label(selected.id))
                            .show_ui(ui, |ui| {
                                for p in &pins {
                                    if ui
                                        .selectable_label(p.id == selected.id, label(p.id))
                                        .clicked()
                                    {
                                        self.marker_manager.selected_id = Some(p.id);
                                        if !comparing && let Some(i) = nearest(&self.data, p.hz) {
                                            self.marker = i;
                                        }
                                    }
                                }
                            });
                        type_selector(ui, selected, self.display.search, auto_count, &mut edit);
                        if selected.hz != 0 {
                            ui.monospace(format!("{:.6} MHz", selected.hz as f64 / 1e6));
                        }
                        ui.monospace(format!(
                            "{}{:>9}",
                            if swr_only { "SWR " } else { "" },
                            reading(selected.hz)
                        ));
                    }
                });
                if expanded {
                    ui.separator();
                    // A panel can offer more layout space than is actually visible
                    // when another control or the window edge clips it.
                    let viewport = ui.available_rect_before_wrap().intersect(ui.clip_rect());
                    ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
                    egui::ScrollArea::vertical()
                        .max_width(viewport.width().max(0.))
                        .max_height((viewport.height() - 4.).max(0.))
                        .min_scrolled_height(0.)
                        .id_salt("marker-results-scroll")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.columns(groups, |columns| {
                                for (group, column) in columns.iter_mut().enumerate() {
                                    let base = pins.len() / groups;
                                    let extra = pins.len() % groups;
                                    let first = group * base + group.min(extra);
                                    let chunk =
                                        &pins[first..first + base + usize::from(group < extra)];
                                    egui::Grid::new(("marker-results-grid", group))
                                        .spacing([8., 3.])
                                        .striped(true)
                                        .show(column, |ui| {
                                            for heading in [
                                                "ID",
                                                "MHz",
                                                if swr_only { "SWR" } else { "Reading" },
                                                "Tracking",
                                            ] {
                                                if stacked && heading == "Tracking" {
                                                    continue;
                                                }
                                                ui.weak(heading);
                                            }
                                            ui.end_row();
                                            for p in chunk {
                                                let id = egui::RichText::new(format!("M{}", p.id))
                                                    .strong()
                                                    .color(marker_color(p.id));
                                                let row_label = ui
                                                    .selectable_label(p.id == selected.id, id)
                                                    .on_hover_text("Select marker");
                                                if jump_to_last && p.id == pins.last().unwrap().id {
                                                    row_label.scroll_to_me(Some(egui::Align::Max));
                                                }
                                                if row_label.clicked() {
                                                    self.marker_manager.selected_id = Some(p.id);
                                                    if !comparing
                                                        && let Some(i) = nearest(&self.data, p.hz)
                                                    {
                                                        self.marker = i;
                                                    }
                                                }
                                                ui.monospace(if p.hz == 0 {
                                                    format!("{:>11}", "—")
                                                } else {
                                                    format!("{:>11.6}", p.hz as f64 / 1e6)
                                                });
                                                let value = reading(p.hz);
                                                ui.monospace(format!(
                                                    "{value:>width$}",
                                                    width = reading_chars
                                                ));
                                                if stacked {
                                                    ui.end_row();
                                                    ui.label("");
                                                }
                                                type_selector(
                                                    ui,
                                                    p,
                                                    self.display.search,
                                                    auto_count,
                                                    &mut edit,
                                                );
                                                ui.end_row();
                                            }
                                        });
                                }
                            });
                            ui.add_space(5.);
                        });
                }
            });
        if let Some((id, kind)) = edit {
            let _ = self.change_marker_type(id, kind);
            self.marker_manager.selected_id = Some(id);
        }
        Some(dock.response.rect)
    }

    pub fn marker_window(&mut self, ctx: &egui::Context) {
        if !self.marker_manager.open {
            return;
        }
        let mut open = true;
        let limits = self.limits();
        egui::Window::new("Manage markers")
            .open(&mut open)
            .default_width(540.)
            .resizable(true)
            .vscroll(true)
            .show(ctx, |ui| {
                self.marker_transfer_controls(ui);
                if !self.marker_manager.message.is_empty() {
                    ui.label(&self.marker_manager.message);
                }
                ui.separator();
                ui.heading("Automatic SWR markers");
                ui.horizontal_wrapped(|ui| {
                    let mut count = self.display.auto_count();
                    let mut search = self.display.search;
                    ui.label("Count");
                    egui::ComboBox::from_id_salt("auto_marker_count")
                        .width(48.)
                        .selected_text(count.to_string())
                        .show_ui(ui, |ui| {
                            for n in 0..=MAX_AUTO_MARKERS {
                                ui.selectable_value(&mut count, n, n.to_string());
                            }
                        });
                    if ui
                        .add_enabled(count < MAX_AUTO_MARKERS, Button::new("Add auto marker"))
                        .clicked()
                    {
                        count += 1;
                    }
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
                            .range(limits.mhz())
                            .max_decimals(6)
                            .speed(0.001)
                            .suffix(" MHz"),
                    );
                    let hz = (self.marker_manager.frequency * 1e6).round() as u32;
                    let existing = self
                        .display
                        .pins
                        .iter()
                        .find(|p| !p.automatic && p.hz == hz);
                    if let Some(pin) = existing {
                        ui.label(format!("M{} at this frequency", pin.id));
                    } else if ui.button("Add manual").clicked() {
                        self.display.pin(hz);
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
                let mut edit = None;
                let auto_count = self.display.auto_count();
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
                            type_selector(ui, pin, self.display.search, auto_count, &mut edit);
                            if pin.automatic {
                                if pin.hz == 0 {
                                    ui.label("Auto · waiting for a match");
                                } else {
                                    ui.label(format!("{:.6} MHz", pin.hz as f64 / 1e6));
                                }
                            } else {
                                let mut mhz = pin.hz as f64 / 1e6;
                                if ui
                                    .add(
                                        DragValue::new(&mut mhz)
                                            .range(limits.mhz())
                                            .clamp_existing_to_range(false)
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
                                self.marker_manager.selected_id = Some(pin.id);
                                self.marker = i
                            }
                            if ui.button("Delete").clicked() {
                                remove = Some(pin.id)
                            }
                        });
                    });
                }
                if let Some((id, kind)) = edit {
                    let _ = self.change_marker_type(id, kind);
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
            });
        self.marker_manager.open = open;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use num_complex::Complex64;
    #[test]
    fn add_auto_button_creates_seventh_and_eighth_slots() {
        use egui::{Event, PointerButton, RawInput};
        let ctx = egui::Context::default();
        let mut studio = Studio::new();
        studio.display = DisplaySettings::default();
        studio.display.configure_auto(6, Search::Dips, &[]).unwrap();
        studio.marker_manager.open = true;
        let mut button = egui::Pos2::ZERO;
        for frame in 0..9 {
            let mut events = vec![Event::PointerMoved(button)];
            if frame >= 3 {
                events.push(Event::PointerButton {
                    pos: button,
                    button: PointerButton::Primary,
                    pressed: frame % 2 == 1,
                    modifiers: Default::default(),
                });
            }
            let mut output = ctx.run_ui(
                RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    studio.marker_window(ui.ctx());
                },
            );
            if let Some(pos) = output.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == "Add auto marker" => {
                    Some(t.visual_bounding_rect().center())
                }
                _ => None,
            }) {
                button = pos;
            }
            output.textures_delta.clear();
            if frame >= 4 {
                assert_eq!(studio.display.auto_count(), if frame < 6 { 7 } else { 8 });
            }
        }
    }

    #[test]
    fn eight_swr_rows_fit_and_keep_their_positions_when_values_change() {
        for width in [320., 740., 1380.] {
            let ctx = egui::Context::default();
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 2400.));
            let mut studio = Studio::new();
            studio.display = DisplaySettings::default();
            studio.view = View::Swr;
            studio.vna.options.active = false;
            studio.marker_manager.table_open = Some(true);
            studio.data = trace(&[1.5; 8]).into();
            for p in studio.data.iter() {
                studio.display.pin(p.hz);
            }
            let mut baseline = Vec::new();
            for frame in 0..6 {
                if frame == 3 {
                    for (i, p) in std::sync::Arc::make_mut(&mut studio.data)
                        .iter_mut()
                        .enumerate()
                    {
                        p.s11 = Complex64::new([1.0006, 1., 0.99995][i % 3], 0.);
                    }
                }
                let mut out = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        ..Default::default()
                    },
                    |ui| {
                        studio.marker_dock(ui);
                    },
                );
                out.textures_delta.clear();
                if frame != 2 && frame != 5 {
                    continue;
                }
                let mut positions = Vec::new();
                for s in &out.shapes {
                    if let egui::Shape::Text(t) = &s.shape {
                        let label = t.galley.text();
                        if label == "Manual"
                            || label.starts_with('M') && label[1..].parse::<usize>().is_ok()
                        {
                            let rect = t.visual_bounding_rect();
                            assert!(
                                s.clip_rect.intersect(screen).expand(1.).contains_rect(rect),
                                "{width} {label}: {rect:?}"
                            );
                            assert!(positions.iter().all(|r: &egui::Rect| !r.intersects(rect)));
                            positions.push(rect);
                        }
                        assert!(!label.contains("S11") && !label.contains("undefined"));
                    }
                }
                assert_eq!(positions.len(), 16, "{width}");
                if frame == 2 {
                    baseline = positions;
                } else {
                    assert_eq!(positions, baseline);
                }
            }
        }
    }

    #[test]
    fn last_marker_scrolls_fully_inside_visible_window() {
        use egui::{Event, Pos2, RawInput, Rect, pos2, vec2};
        for (w, h) in [(820., 550.), (1160., 740.)] {
            let ctx = egui::Context::default();
            let mut studio = Studio::new();
            studio.marker_manager.table_open = Some(true);
            for i in 1..=16 {
                studio.display.pin(1_000_000 * i);
            }
            let screen = Rect::from_min_size(Pos2::ZERO, vec2(w, h));
            let mut visible = false;
            for frame in 0..20 {
                let mut events = vec![Event::PointerMoved(pos2(w * 0.5, h - 32.))];
                if frame >= 3 {
                    events.push(Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: vec2(0., -160.),
                        phase: egui::TouchPhase::Move,
                        source: egui::MouseWheelSource::Unknown,
                        modifiers: Default::default(),
                    });
                }
                let mut output = ctx.run_ui(
                    RawInput {
                        screen_rect: Some(screen),
                        time: Some(frame as f64 / 30.),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        egui::Panel::left("sidebar")
                            .exact_size(270.)
                            .show(ui, |_| {});
                        studio.marker_dock(ui);
                    },
                );
                visible=output.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()=="M16" && s.clip_rect.intersect(screen).contains_rect(t.visual_bounding_rect().expand(1.))));
                output.textures_delta.clear();
                if frame == 2 {
                    assert!(!visible, "Test requires an overflowing list");
                }
            }
            assert!(visible, "Final marker clipped at {w} x {h}");
        }
    }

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
    fn broad_lowest_dip_survives_small_shoulders_and_competing_dips() {
        let data = trace(&[
            200., 75., 200., 124., 200., 2.830, 2.818, 2.831, 2.829, 8., 5.234, 9., 5.733, 10.,
        ]);
        let mut display = DisplaySettings::default();
        for count in [1, 4] {
            display.configure_auto(count, Search::Dips, &data).unwrap();
            assert_eq!(
                display.pins.iter().filter(|p| p.hz == data[6].hz).count(),
                1
            );
            assert_eq!(display.pins.iter().filter(|p| p.hz != 0).count(), count);
        }
    }

    #[test]
    fn noisy_shoulders_preserve_distinct_valleys_and_suppress_floor_ripples() {
        let data = trace(&[
            400., 116., 400., 74., 400., 24., 18.3, 18.4, 18., 18.2, 18.15, 400., 2.78, 2.82,
            2.773, 2.83, 2.79, 7., 5.8, 6.3, 4.5, 4.56, 4.52, 10.,
        ]);
        let mut display = DisplaySettings::default();
        display.configure_auto(4, Search::Dips, &data).unwrap();
        let marked = |d: &DisplaySettings, i: usize| d.pins.iter().any(|p| p.hz == data[i].hz);
        for i in [8, 14, 20] {
            assert!(marked(&display, i));
        }
        display.configure_auto(7, Search::Dips, &data).unwrap();
        for i in [6, 10, 12, 16, 22] {
            assert!(!marked(&display, i));
        }
        // Narrow neighbouring dips remain separate when the saddle is clear.
        let close = trace(&[4., 2., 3., 2., 4.]);
        display.configure_auto(2, Search::Dips, &close).unwrap();
        for i in [1, 3] {
            assert!(display.pins.iter().any(|p| p.hz == close[i].hz));
        }
    }

    #[test]
    fn one_marker_per_broad_800_mhz_trough_on_repeat_sweeps() {
        let mut display = DisplaySettings::default();
        for (crest, fourth) in [(4.8, 365), (4.85, 365), (4.75, 365), (5.4, 405)] {
            // Reconstruct the reported 501-point grid with a weaker, separate
            // dip at 730 MHz and a ripple five steps from the 800 MHz minimum.
            let knots = [
                (0, 30.),
                (159, 18.189),
                (170, 30.),
                (234, 2.806),
                (341, 6.7),
                (365, 5.85),
                (375, 6.13),
                (400, 4.459),
                (403, crest),
                (405, 4.557),
                (500, 10.),
            ];
            let mut swr = vec![0.; 501];
            for pair in knots.windows(2) {
                let [(a, lo), (b, hi)] = [pair[0], pair[1]];
                for (offset, v) in swr[a..=b].iter_mut().enumerate() {
                    *v = lo + (hi - lo) * offset as f64 / (b - a) as f64;
                }
            }
            let mut data = trace(&swr);
            for (i, p) in data.iter_mut().enumerate() {
                p.hz = 50_000 + i as u32 * 1_999_900;
            }
            display.configure_auto(4, Search::Dips, &data).unwrap();
            let mut hits: Vec<_> = display.pins.iter().map(|p| p.hz).collect();
            hits.sort_unstable();
            let mut expected = [159usize, 234, 400, fourth].map(|i| data[i].hz);
            expected.sort_unstable();
            assert_eq!(hits, expected);
        }
    }

    #[test]
    fn footer_uses_enabled_marker_at_the_measured_sample() {
        let data = trace(&[2., 1.5, 2.]);
        let mut settings = DisplaySettings::default();
        settings.pin(data[1].hz - 100);
        settings.pin(data[1].hz + 100);
        assert_eq!(settings.marker_at_sample(&data, 1, Some(2)), Some(2));
        assert_eq!(settings.marker_at_sample(&data, 0, Some(2)), None);
        settings.pins[1].disabled = true;
        assert_eq!(settings.marker_at_sample(&data, 1, Some(2)), Some(1));
        settings.pins[0].hz = 0;
        assert_eq!(settings.marker_at_sample(&data, 1, None), None);
    }

    #[test]
    fn change_one_marker_between_dip_peak_and_manual() {
        let data = trace(&[5., 2., 5., 3., 4.]);
        let mut d = DisplaySettings::default();
        d.pin(100000);
        d.pin(104000);
        d.set_marker_type(1, Some(Search::Dips), 100000, &data)
            .unwrap();
        assert_eq!(d.pins[0].hz, 101000);
        d.set_marker_type(2, Some(Search::Peaks), 100000, &data)
            .unwrap();
        assert_eq!((d.pins[1].hz, d.pins[1].peak), (102000, true));
        assert_eq!((d.pins[0].id, d.pins[0].hz), (1, 101000));
        d.save_set("mixed").unwrap();
        d.set_marker_type(2, None, 100000, &data).unwrap();
        assert_eq!((d.pins[1].automatic, d.pins[1].hz), (false, 102000));
        d.load_set("mixed", &data).unwrap();
        assert_eq!(d.pins[1].search, Some(Search::Peaks));
        d.find_markers(&trace(&[1., 2., 3.]));
        assert_eq!(d.pins[1].hz, 0);
        d.set_marker_type(2, None, 103000, &data).unwrap();
        assert_eq!(d.pins[1].hz, 103000);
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
    fn eight_automatic_markers_find_distinct_dips_and_survive_recall() {
        let data = trace(&[
            5., 2., 5., 2., 5., 2., 5., 2., 5., 2., 5., 2., 5., 2., 5., 2., 5.,
        ]);
        let mut display = DisplaySettings::default();
        display.configure_auto(8, Search::Dips, &data).unwrap();
        display.save_set("eight").unwrap();
        display.configure_auto(0, Search::Dips, &data).unwrap();
        display.load_set("eight", &data).unwrap();
        assert_eq!(display.pins.len(), 8);
        for (i, pin) in display.pins.iter().enumerate() {
            assert_eq!((pin.id, pin.hz), (i as u32 + 1, data[2 * i + 1].hz));
        }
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
        assert!(restored.configure_auto(9, Search::Both, &[]).is_err());
        assert!(restored.save_set(" ").is_err());
    }
}
