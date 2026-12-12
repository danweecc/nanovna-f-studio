use eframe::egui::*;
use serde::{Deserialize, Serialize};

const HAM: Color32 = Color32::from_rgb(102, 190, 255);
const MARS: Color32 = Color32::from_rgb(222, 152, 255);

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
        (1.0..=1e9).contains(&value).then_some(value as u32)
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
    enabled: bool,
    bands: Vec<Band>,
    #[serde(skip)]
    draft: Option<String>,
}

impl Plan {
    fn preset(ham: bool) -> Self {
        let bands = if ham {
            crate::comparison::BANDS
                .iter()
                .map(|&(name, start, stop)| Band {
                    label: name.into(),
                    start,
                    stop,
                })
                .collect()
        } else {
            vec![Band {
                label: "2–30 MHz coverage".into(),
                start: 2_000_000,
                stop: 30_000_000,
            }]
        };
        Self {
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

    fn editor(&mut self, ui: &mut Ui, ham: bool) {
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
                    format!("Check line {row} · use increasing MHz up to 1000"),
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
                let preset = Self::preset(ham);
                self.draft = Some(Self::format_ranges(&preset.bands));
            }
        });
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Bands {
    ham: Plan,
    mars: Plan,
    #[serde(skip)]
    edit_mars: bool,
}

impl Default for Bands {
    fn default() -> Self {
        Self {
            ham: Plan::preset(true),
            mars: Plan::preset(false),
            edit_mars: false,
        }
    }
}

impl Bands {
    fn active(&self) -> impl Iterator<Item = (&Plan, Color32, &'static str)> {
        [(&self.ham, HAM, "Ham"), (&self.mars, MARS, "MARS")]
            .into_iter()
            .filter(|(plan, _, _)| plan.enabled)
    }

    pub fn controls(&mut self, ui: &mut Ui) {
        ui.set_width(320.);
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.ham.enabled, RichText::new("Ham").color(HAM));
            ui.checkbox(&mut self.mars.enabled, RichText::new("MARS").color(MARS));
        });
        ui.small("Frequency plots only. MARS defaults to broad 2–30 MHz coverage. Enter individual assignments below.");
        ui.separator();
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.edit_mars, false, "Edit Ham");
            ui.selectable_value(&mut self.edit_mars, true, "Edit MARS");
        });
        if self.edit_mars {
            self.mars.editor(ui, false);
        } else {
            self.ham.editor(ui, true);
        }
    }

    pub fn legend(&self, ui: &mut Ui) {
        for (_, color, name) in self.active() {
            ui.colored_label(color, format!("■ {name}"));
        }
    }

    pub fn describe(&self, ui: &mut Ui, hz: u32) {
        for (plan, color, name) in self.active() {
            for band in &plan.bands {
                if (band.start..=band.stop).contains(&hz) {
                    ui.colored_label(
                        color,
                        format!(
                            "{name} · {}  {}–{} MHz",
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
        for (row, (plan, color, _)) in self.active().enumerate() {
            let y = area.top() + 13. + 19. * row as f32;
            let mut label_end = area.left();
            let mut visible: Vec<_> = plan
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
                painter.rect_filled(rect, 0., color.gamma_multiply(0.13));
                painter.line_segment([pos2(a, y), pos2(b.max(a + 1.), y)], (2., color));
                let label =
                    painter.layout_no_wrap(band.label.clone(), FontId::proportional(11.), color);
                let max_left = area.right() - label.size().x;
                let start = ((a + b) * 0.5 - label.size().x * 0.5)
                    .min(max_left)
                    .max(area.left());
                if start >= label_end && start <= max_left {
                    label_end = start + label.size().x + 5.;
                    painter.galley(pos2(start, y + 1.), label, color);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn independent_overlays() {
        let mut bands = Bands::default();
        assert_eq!(bands.active().count(), 0);
        bands.ham.enabled = true;
        assert_eq!(bands.active().count(), 1);
        bands.mars.enabled = true;
        assert_eq!(bands.active().count(), 2);
        bands.ham.enabled = false;
        assert_eq!(bands.active().next().unwrap().2, "MARS");
    }
}
