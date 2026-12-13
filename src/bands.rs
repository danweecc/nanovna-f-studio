use eframe::egui::*;
use serde::{Deserialize, Serialize};

const HAM: Color32 = Color32::from_rgb(102, 190, 255);

// Display ranges from the alternative firmware's antenna band table.
const VHF_UHF: &[(&str, u32, u32)] = &[
    ("6 m", 50_000_000, 54_000_000),
    ("2 m", 144_000_000, 146_000_000),
    ("70 cm", 430_000_000, 440_000_000),
];

#[derive(Clone, Serialize, Deserialize)]
struct Band {
    label: String,
    start: u32,
    stop: u32,
}

impl Band {
    fn visible(&self, left: f64, right: f64) -> Option<(f64, f64)> {
        let start = left.max(self.start as f64);
        let stop = right.min(self.stop as f64);
        (start < stop).then_some((start, stop))
    }
}

fn parse_plan(text: &str) -> Result<Vec<Band>, usize> {
    fn hz(input: &str) -> Option<u32> {
        let value = (input.trim().parse::<f64>().ok()? * 1e6).round();
        (1.0..=u32::MAX as f64)
            .contains(&value)
            .then_some(value as u32)
    }
    let mut bands = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let row = index + 1;
        let mut fields = line.split(',');
        let label = fields.next().unwrap_or_default().trim();
        let start = fields.next().and_then(hz).ok_or(row)?;
        let stop = fields.next().and_then(hz).ok_or(row)?;
        if label.is_empty() || start >= stop || fields.next().is_some() {
            return Err(row);
        }
        bands.push(Band {
            label: label.into(),
            start,
            stop,
        });
    }
    Ok(bands)
}

#[derive(Clone, Serialize, Deserialize)]
struct Plan {
    #[serde(default)]
    preset_revision: u8,
    enabled: bool,
    bands: Vec<Band>,
    #[serde(skip)]
    draft: Option<String>,
}

impl Plan {
    fn preset() -> Self {
        let bands = crate::comparison::BANDS
            .iter()
            .chain(VHF_UHF)
            .map(|&(name, start, stop)| Band {
                label: name.into(),
                start,
                stop,
            })
            .collect();
        Self {
            preset_revision: 1,
            enabled: false,
            bands,
            draft: None,
        }
    }

    fn format_ranges(bands: &[Band]) -> String {
        bands
            .iter()
            .map(|b| {
                format!(
                    "{}, {}, {}",
                    b.label,
                    b.start as f64 / 1e6,
                    b.stop as f64 / 1e6
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn editor(&mut self, ui: &mut Ui) {
        let draft = self
            .draft
            .get_or_insert_with(|| Self::format_ranges(&self.bands));
        ui.small("One per line · Name, start MHz, stop MHz");
        ScrollArea::vertical().max_height(165.).show(ui, |ui| {
            ui.add(
                TextEdit::multiline(draft)
                    .desired_width(300.)
                    .desired_rows(3)
                    .font(TextStyle::Monospace),
            );
        });
        let parsed = parse_plan(draft);
        let valid = match &parsed {
            Err(row) => {
                ui.colored_label(
                    Color32::LIGHT_RED,
                    format!("Check line {row} · use increasing MHz up to 4294.967295"),
                );
                false
            }
            Ok(bands) => !bands.is_empty(),
        };
        ui.horizontal(|ui| {
            if ui.add_enabled(valid, Button::new("Apply")).clicked()
                && let Ok(bands) = parsed
            {
                self.bands = bands;
                self.enabled = true;
                self.draft = None;
            }
            if ui.button("Undo edits").clicked() {
                self.draft = None;
            }
            if ui.button("Load preset").clicked() {
                let preset = Self::preset();
                self.draft = Some(Self::format_ranges(&preset.bands));
            }
        });
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Bands {
    #[serde(deserialize_with = "load_ham")]
    ham: Plan,
}

fn load_ham<'de, D: serde::Deserializer<'de>>(source: D) -> Result<Plan, D::Error> {
    let mut plan = Plan::deserialize(source)?;
    if plan.preset_revision == 0 {
        for &(label, start, stop) in VHF_UHF {
            let covered = plan.bands.iter().any(|b| {
                (b.start < stop && start < b.stop)
                    || b.label
                        .replace(' ', "")
                        .eq_ignore_ascii_case(&label.replace(' ', ""))
            });
            if !covered {
                plan.bands.push(Band {
                    label: label.into(),
                    start,
                    stop,
                });
            }
        }
        plan.preset_revision = 1;
    }
    Ok(plan)
}

impl Default for Bands {
    fn default() -> Self {
        Self {
            ham: Plan::preset(),
        }
    }
}

impl Bands {
    pub fn controls(&mut self, ui: &mut Ui) {
        ui.set_width(320.);
        self.ham.editor(ui);
    }

    pub fn toggles(&mut self, ui: &mut Ui) {
        ui.checkbox(&mut self.ham.enabled, RichText::new("Ham bands").color(HAM))
            .on_hover_text("Highlight the configured amateur radio bands on frequency plots");
    }

    pub fn describe(&self, ui: &mut Ui, hz: u32) {
        if self.ham.enabled {
            for band in &self.ham.bands {
                if (band.start..=band.stop).contains(&hz) {
                    ui.colored_label(
                        HAM,
                        format!(
                            "Ham · {}  {}–{} MHz",
                            band.label,
                            band.start as f64 / 1e6,
                            band.stop as f64 / 1e6
                        ),
                    );
                }
            }
        }
    }

    pub fn paint(&self, painter: &Painter, area: Rect, left: f64, right: f64) {
        let painter = painter.with_clip_rect(area);
        let x = |hz| area.left() + ((hz - left) / (right - left)) as f32 * area.width();
        if self.ham.enabled {
            let y = area.top() + 13.;
            let mut label_end = area.left();
            let mut visible: Vec<_> = self
                .ham
                .bands
                .iter()
                .filter_map(|band| {
                    let (start, stop) = band.visible(left, right)?;
                    Some((band, x(start), x(stop)))
                })
                .collect();
            visible.sort_by_key(|(band, _, _)| band.start);
            for (band, a, b) in visible {
                let rect = Rect::from_x_y_ranges(a..=b, area.y_range());
                painter.rect_filled(rect, 0., HAM.gamma_multiply(0.13));
                painter.line_segment([pos2(a, y), pos2(b.max(a + 1.), y)], (2., HAM));
                let label =
                    painter.layout_no_wrap(band.label.clone(), FontId::proportional(11.), HAM);
                let max_left = area.right() - label.size().x;
                let start = ((a + b) * 0.5 - label.size().x * 0.5)
                    .min(max_left)
                    .max(area.left());
                if start >= label_end && start <= max_left {
                    label_end = start + label.size().x + 5.;
                    painter.galley(pos2(start, y + 1.), label, HAM);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upgrades_saved_ham_plan_once_and_keeps_custom_ranges() {
        let mut saved = serde_json::to_value(Bands::default()).unwrap();
        let ham = saved["ham"].as_object_mut().unwrap();
        ham.remove("preset_revision");
        ham.insert("enabled".into(), true.into());
        ham.insert(
            "bands".into(),
            serde_json::json!([{"label":"Local repeater","start":145000000,"stop":145100000}]),
        );
        let mut bands: Bands = serde_json::from_value(saved).unwrap();
        assert!(bands.ham.enabled);
        assert_eq!(
            Plan::format_ranges(&bands.ham.bands),
            "Local repeater, 145, 145.1\n6 m, 50, 54\n70 cm, 430, 440"
        );
        bands.ham.bands.pop();
        let restored: Bands = serde_json::from_value(serde_json::to_value(bands).unwrap()).unwrap();
        assert_eq!(restored.ham.bands.len(), 2);
        let preset = Plan::format_ranges(&Plan::preset().bands);
        assert!(preset.ends_with("6 m, 50, 54\n2 m, 144, 146\n70 cm, 430, 440"));
    }

    #[test]
    fn clips_highlights_and_preserves_hz_precision() {
        let bands = parse_plan("Test, 7.000001, 7.1\n").unwrap();
        assert_eq!(
            bands[0].visible(7e6, 7.05e6),
            Some((7_000_001., 7_050_000.))
        );
        assert_eq!(bands[0].visible(7.1e6, 8e6), None);
        assert_eq!(parse_plan("A,1,2\nB,3,2").err(), Some(2));
        assert!(parse_plan("A,NaN,10").is_err());
    }

    #[test]
    fn opens_legacy_settings_with_mars_enabled() {
        let mut saved = serde_json::to_value(Bands::default()).unwrap();
        saved["mars"] = serde_json::json!({"enabled":true,"bands":[{"label":"Coverage","start":2000000,"stop":30000000}]});
        let loaded: Bands = serde_json::from_value(saved.clone()).unwrap();
        let updated = serde_json::to_value(loaded).unwrap();
        assert_eq!(updated["ham"], saved["ham"]);
        assert!(updated.get("mars").is_none());
    }
}
