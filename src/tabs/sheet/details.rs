use super::*;
use crate::ui::popup::{self, Choice};

impl Tab {
    pub(in crate::tabs) fn details(
        &mut self,
        ui: &mut Ui,
        index: &mut usize,
        search: &mut String,
    ) -> Choice {
        let Some(grid) = self.grid.clone() else {
            return Choice::Cancel;
        };
        let len = self.matches.len();
        if *index >= len {
            return Choice::Cancel;
        }
        let from = *index;
        ui.horizontal(|ui| {
            if ui.add_enabled(*index > 0, Button::new("上一条")).clicked() {
                *index -= 1;
            }
            if ui
                .add_enabled(*index + 1 < len, Button::new("下一条"))
                .clicked()
            {
                *index += 1;
            }
            ui.colored_label(BLUE, format!("{} / {} 条", *index + 1, len));
            ui.separator();
            ui.add(popup::input(search, "查找字段名"));
        });
        let i = self.matches[*index];
        if from != *index {
            self.pick((i, self.selected.map_or(0, |p| p.1)), false);
            self.view.reveal = true;
        }
        let row = &grid.rows[i];
        let needle = search.trim().to_lowercase();
        let columns = grid
            .headers
            .iter()
            .enumerate()
            .filter_map(|(j, h)| {
                (needle.is_empty() || h.to_lowercase().contains(&needle)).then_some(j)
            })
            .collect::<Vec<_>>();
        let width = ui.available_width();
        let height = (ui.ctx().screen_rect().height() - 255.)
            .clamp(150., 365.)
            .min(50. * row.len().max(3) as f32);
        let field_width = width * 0.34;
        let head_color = Color32::from_rgb(238, 244, 251);
        let (head, _) = ui.allocate_exact_size(vec2(width, 30.), Sense::hover());
        ui.painter().rect_filled(head, 4., head_color);
        let label = |x, text: &str| {
            ui.painter().text(
                head.left_center() + vec2(x, 0.),
                Align2::LEFT_CENTER,
                text,
                FontId::proportional(13.),
                MUTED,
            );
        };
        label(
            10.,
            &format!("字段   {} / {}", columns.len(), grid.headers.len()),
        );
        label(
            field_width,
            &format!("字段值     ·     第 {} 行", self.page * PAGE_SIZE + i + 1),
        );
        let mut shown = None;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.;
            if columns.is_empty() {
                ui.allocate_ui_with_layout(
                    vec2(width, height),
                    Layout::centered_and_justified(Direction::TopDown),
                    |ui| {
                        ui.weak("没有匹配的字段");
                    },
                );
                return;
            }
            ScrollArea::vertical()
                .id_salt("detail-fields")
                .auto_shrink([false, false])
                .max_height(height)
                .show_rows(ui, 50., columns.len(), |ui, range| {
                    for k in range {
                        let j = columns[k];
                        let c = &row[j];
                        let name = &grid.headers[j];
                        let meta = self.columns.get(j).filter(|c| c.name == *name);
                        let pk = meta.is_some_and(|c| c.pk);
                        let (r, _) =
                            ui.allocate_exact_size(vec2(ui.available_width(), 50.), Sense::hover());
                        let bar = Rect::from_min_max(
                            r.min,
                            pos2(r.left() + field_width - 10., r.bottom()),
                        );
                        let copy = Rect::from_center_size(
                            r.right_center() - vec2(37., 0.),
                            vec2(58., 27.),
                        );
                        let data = Rect::from_min_max(
                            pos2(r.left() + field_width, r.top()),
                            pos2(copy.left() - 10., r.bottom()),
                        );
                        let name_hit = ui.interact(bar, ui.id().with(("name", j)), Sense::hover());
                        name_hit.on_hover_text(name);
                        let val = ui
                            .interact(data, ui.id().with(("value", j)), Sense::click())
                            .on_hover_cursor(CursorIcon::PointingHand);
                        let painter = ui.painter();
                        if val.hovered() {
                            painter.rect_filled(r, 4., Color32::from_rgb(246, 250, 255));
                        }
                        let label = painter.with_clip_rect(bar.shrink2(vec2(8., 0.)));
                        label.text(
                            bar.left_center() + vec2(10., if meta.is_some() { -9. } else { 0. }),
                            Align2::LEFT_CENTER,
                            name,
                            FontId::proportional(14.),
                            if pk { BLUE } else { MUTED },
                        );
                        if let Some(m) = meta {
                            label.text(
                                bar.left_center() + vec2(10., 10.),
                                Align2::LEFT_CENTER,
                                if pk {
                                    format!("主键   ·   {}", m.kind)
                                } else {
                                    m.kind.clone()
                                },
                                FontId::proportional(12.),
                                MUTED,
                            );
                        }
                        let text = match c.value.as_deref() {
                            None => "NULL".into(),
                            Some("") => "空字符串".into(),
                            Some(s) => short(s, 128),
                        };
                        let color = if c.truncated {
                            Color32::from_rgb(174, 88, 18)
                        } else if c.value.as_deref().is_none_or(str::is_empty) {
                            MUTED
                        } else {
                            ui.visuals().text_color()
                        };
                        let display = if c.truncated {
                            format!("[截断] {text}")
                        } else {
                            text
                        };
                        painter.with_clip_rect(data).text(
                            data.left_center(),
                            Align2::LEFT_CENTER,
                            display,
                            FontId::proportional(14.),
                            color,
                        );
                        painter.hline(
                            r.x_range(),
                            r.bottom() - 0.5,
                            Stroke::new(1., Color32::from_rgb(230, 236, 244)),
                        );
                        if val.on_hover_text("查看单元格").clicked() {
                            shown = Some(j);
                        }
                        let mut actions = ui.new_child(
                            UiBuilder::new()
                                .max_rect(copy)
                                .id_salt(("copy", j))
                                .layout(Layout::centered_and_justified(Direction::TopDown)),
                        );
                        if actions.button("复制").clicked() {
                            ui.ctx()
                                .copy_text(c.value.clone().unwrap_or_else(|| "NULL".into()));
                        }
                    }
                });
        });
        popup::divider(ui);
        let mut answer = Choice::None;
        ui.horizontal(|ui| {
            popup::label(ui, "点击字段值查看单元格");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if popup::button(ui, "关闭详情", Some(BLUE), true) {
                    answer = Choice::Cancel;
                }
                for (title, header) in [("复制整行", false), ("含列名复制", true)] {
                    if popup::button(ui, title, None, true) {
                        ui.ctx().copy_text(Block::row(*index, row.len()).text(
                            &grid,
                            &self.matches,
                            header,
                        ));
                    }
                }
            });
        });
        if let Some(j) = shown {
            self.pick((i, j), false);
            self.view.reveal = true;
            self.open_cell(i, j);
            return Choice::Cancel;
        }
        answer
    }
}
