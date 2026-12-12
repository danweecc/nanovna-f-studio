mod tuning;
use crate::{
    chart::View,
    comparison::{self, BANDS, BandResult},
    device::Point,
    settings::nearest,
};
use eframe::egui::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize)]
pub struct Targets(Vec<f64>);
impl Default for Targets {
    fn default() -> Self {
        Self(
            BANDS
                .iter()
                .map(|(_, lo, hi)| (*lo as f64 + *hi as f64) / 2e6)
                .collect(),
        )
    }
}

struct Row {
    band: usize,
    result: BandResult,
    dip: Option<usize>,
}
#[derive(Default)]
pub struct Analyzer {
    pub active: bool,
    pub targets: Targets,
    rows: Vec<Row>,
    report: bool,
    guide: tuning::Guide,
}

// Include the shoulders so a small shift out of band can still be measured.
fn find_dip(points: &[Point], lo: u32, hi: u32) -> Option<usize> {
    let first = points.partition_point(|p| p.hz < lo - lo / 20).max(1);
    let end = points
        .partition_point(|p| p.hz <= hi + hi / 20)
        .min(points.len().saturating_sub(1));
    let swr = |i: usize| View::Swr.value(points[i]);
    (first..end)
        .filter(|&i| {
            let (a, b, c) = (swr(i - 1), swr(i), swr(i + 1));
            a.is_finite() && b.is_finite() && c.is_finite() && b < a && b <= c
        })
        .min_by(|&a, &b| {
            let outside = |i: usize| !(lo..=hi).contains(&points[i].hz);
            outside(a)
                .cmp(&outside(b))
                .then_with(|| swr(a).total_cmp(&swr(b)))
        })
}
fn adjusted_length(meters: f64, dip: u32, target_mhz: f64) -> f64 {
    meters * dip as f64 / (target_mhz * 1e6)
}

impl Analyzer {
    pub fn analyze(&mut self, points: &[Point]) {
        self.rows.clear();
        self.guide.clear_measurements();
        let Some((first, last)) = points.first().zip(points.last()) else {
            return;
        };
        for (band, &(_, lo, hi)) in BANDS.iter().enumerate() {
            if first.hz > hi || last.hz < lo {
                continue;
            }
            self.rows.push(Row {
                band,
                result: comparison::analyze(points, lo, hi),
                dip: find_dip(points, lo, hi),
            });
        }
        self.guide.measure(&self.rows, points);
    }
    pub fn show(
        &mut self,
        ui: &mut Ui,
        points: &[Point],
        marker: &mut usize,
        length: &mut String,
        demo_length: Option<f64>,
    ) {
        ui.horizontal_wrapped(|ui| {
            ui.label("Wire length · m");
            ui.add(
                TextEdit::singleline(length)
                    .desired_width(70.)
                    .hint_text("e.g. 20"),
            );
            ui.selectable_value(&mut self.report, false, "Tuning guide");
            ui.selectable_value(&mut self.report, true, "Band report");
        });
        let meters = length
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v > 0.);
        if points.is_empty() {
            ui.label("Run an HF sweep or open a Studio CSV to analyze the antenna.");
            return;
        }
        if self.rows.is_empty() {
            ui.label("The sweep misses the 160–10 m study bands.");
            return;
        }
        let stale = demo_length.is_some() && demo_length != meters;
        if stale {
            ui.colored_label(
                comparison::AMBER,
                "Run another demo sweep for this wire length.",
            );
        }
        if self.targets.0.len() != BANDS.len() {
            self.targets = Targets::default();
        }
        if !self.report {
            if stale {
                return;
            }
            let Some(meters) = meters else {
                ui.label("Enter the measured wire length from transformer to far end, or select Band report to inspect your sweep.");
                return;
            };
            let height = (ui.available_height() - 220.).clamp(115., 240.);
            ScrollArea::vertical()
                .id_salt("tuning_guide")
                .max_height(height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    self.guide
                        .show(ui, &self.rows, &mut self.targets, points, marker, meters);
                });
            return;
        }
        let height = (ui.available_height() * 0.33).clamp(80., 210.);
        ScrollArea::both()
            .id_salt("efhw_bands")
            .max_height(height)
            .auto_shrink([false,true])
            .show(ui, |ui| {
            Grid::new("efhw_report").striped(true).spacing([12.,4.]).show(ui,|ui|{
                for name in ["Band","Best SWR","2:1 kHz","Dip MHz","Target MHz","Est. wire change"]{ui.strong(name);}
                ui.end_row();
                for row in &self.rows{
                    let (name,lo,hi)=BANDS[row.band];
                    let target=&mut self.targets.0[row.band];
                    let suffix=if row.result.partial{" *"}else{""};
                    ui.label(format!("{name}{suffix}")).on_hover_text(format!("{}–{} MHz",lo as f64/1e6,hi as f64/1e6));
                    if let Some((hz,swr))=row.result.best{
                        if ui.small_button(format!("{swr:.2}")).on_hover_text(format!("Go to {:.6} MHz",hz as f64/1e6)).clicked() && let Some(i)=nearest(points,hz){*marker=i;}
                    }else{ui.weak("—");}
                    ui.label(row.result.width.map_or("—".into(),|v|format!("{:.1}",v/1e3)));
                    if let Some(i)=row.dip{
                        if ui.small_button(format!("{:.6}",points[i].hz as f64/1e6)).on_hover_text("Move the cursor to this local SWR minimum").clicked(){*marker=i;}
                    }else{ui.weak("—");}
                    ui.add(DragValue::new(target).range(lo as f64/1e6..=hi as f64/1e6).speed(0.001).fixed_decimals(6));
                    if let (Some(i),Some(m))=(row.dip,meters) && !stale{
                        let proposed=adjusted_length(m,points[i].hz,*target);
                        let change=(proposed-m)*100.;
                        let action = if change.abs()<0.05{
                            "On target".into()
                        } else if change>0. {
                            format!("Lengthen {change:.1} cm")
                        } else {
                            format!("Shorten {:.1} cm",-change)
                        };
                        ui.label(action).on_hover_text(format!("Estimated length {proposed:.3} m. Recheck all bands after adjusting."));
                    }else{ui.weak("—");}
                    ui.end_row();
                }
            });
        });
        ui.small("2:1 kHz = measured in-band coverage · * partial band · Each estimate uses one SWR dip independently.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use num_complex::Complex64 as C;
    #[test]
    fn detects_dip_and_avoids_edge_estimates() {
        let points: Vec<_> = [0.5, 0.3, 0.1, 0.2, 0.4]
            .into_iter()
            .enumerate()
            .map(|(i, r)| Point {
                hz: 7_000_000 + i as u32 * 50_000,
                s11: C::new(r, 0.),
                s21: C::default(),
            })
            .collect();
        let mut analyzer = Analyzer::default();
        analyzer.analyze(&points);
        assert_eq!(analyzer.rows.len(), 1);
        assert_eq!(analyzer.rows[0].dip, Some(2));
        analyzer.analyze(&points[..3]);
        assert_eq!(analyzer.rows[0].dip, None);
        assert!(adjusted_length(20., 7_100_000, 7.15) < 20.);
        assert!(adjusted_length(20., 7_100_000, 7.05) > 20.);
    }
}
