use super::*;
const ROW: f32 = 38.;
fn cell(ui: &mut Ui, width: f32, label: &str, color: Color32) {
    ui.allocate_ui_with_layout(
        vec2(width, ROW),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.set_width(width);
            ui.add(Label::new(RichText::new(label).color(color).size(14.)).truncate())
                .on_hover_text(label);
        },
    );
}
fn input(ui: &mut Ui, value: &mut String, w: f32) -> bool {
    ui.add_sized(
        [w, 30.],
        TextEdit::singleline(value).margin(Margin::symmetric(7, 5)),
    )
    .changed()
}
impl CopyDialog {
    fn list(&mut self, ui: &mut Ui, edit: bool, height: f32) {
        let ms = self.target.engine == Engine::SqlServer;
        let schema = if ms { 103. } else { 0. };
        let width = ui.available_width();
        let src = width * 0.30;
        let status = 104.;
        let dest = width - src - status - schema - if ms { 93. } else { 84. };
        let mut changed = false;
        let mut all = self.items.iter().all(|x| x.include);
        let mut select_all = None;
        ui.spacing_mut().item_spacing = vec2(9., 0.);
        let head = Rect::from_min_size(ui.next_widget_position(), vec2(width, ROW));
        ui.painter()
            .rect_filled(head, 5., Color32::from_rgb(238, 243, 250));
        ui.horizontal(|ui| {
            ui.set_height(ROW);
            ui.add_space(5.);
            if ui
                .add_enabled(edit, Checkbox::without_text(&mut all))
                .on_hover_text("全选 / 全不选")
                .changed()
            {
                select_all = Some(all);
            }
            cell(ui, src, "来源表", MUTED);
            if ms {
                cell(ui, schema, "目标架构", MUTED);
            }
            cell(ui, dest, "目标表名", MUTED);
            cell(ui, status, "状态", MUTED);
        });
        if let Some(value) = select_all {
            for item in &mut self.items {
                if item.rows.is_none() {
                    item.include = value;
                }
            }
            changed = true;
        }
        let mut scroll = ScrollArea::vertical()
            .id_salt("transfer-rows")
            .max_height(height)
            .auto_shrink([false, true]);
        if let Some(index) = self.reveal.take() {
            scroll = scroll.vertical_scroll_offset((index as f32 * ROW - height / 2.).max(0.));
        }
        scroll.show_rows(ui, ROW, self.items.len(), |ui, range| {
            for i in range {
                let item = &mut self.items[i];
                let rect = Rect::from_min_size(ui.next_widget_position(), vec2(width, ROW));
                let running = self.phase == Phase::Running(i);
                if item.issue.is_some() {
                    ui.painter()
                        .rect_filled(rect, 3., Color32::from_rgb(255, 243, 241));
                } else if running {
                    ui.painter()
                        .rect_filled(rect, 3., Color32::from_rgb(238, 247, 255));
                }
                ui.painter().hline(
                    rect.x_range(),
                    rect.bottom() - 0.5,
                    Stroke::new(1., Color32::from_rgb(231, 237, 244)),
                );
                ui.push_id(i, |ui| {
                    ui.horizontal(|ui| {
                        ui.set_height(ROW);
                        ui.add_space(5.);
                        let editable = edit && item.rows.is_none();
                        changed |= ui
                            .add_enabled(editable, Checkbox::without_text(&mut item.include))
                            .changed();
                        let name = tree::table_label(self.source.engine, &item.from);
                        let fg = if item.include { INK } else { MUTED };
                        cell(ui, src, &name, fg);
                        if editable && item.include {
                            if ms {
                                changed |= input(ui, &mut item.to.schema, schema);
                            }
                            changed |= input(ui, &mut item.to.name, dest);
                        } else {
                            if ms {
                                cell(ui, schema, &item.to.schema, fg);
                            }
                            cell(ui, dest, &item.to.name, fg);
                        }
                        let (summary, color) = if let Some(n) = item.rows {
                            (
                                if self.data {
                                    format!("完成 · {n} 行")
                                } else {
                                    "已建表".into()
                                },
                                GREEN,
                            )
                        } else if let Some(issue) = &item.issue {
                            (issue.clone(), popup::RED)
                        } else if !item.include {
                            ("已跳过".into(), MUTED)
                        } else if running {
                            (
                                if self.data {
                                    format!("{} 行", self.progress.rows())
                                } else {
                                    "建表中".into()
                                },
                                BLUE,
                            )
                        } else if self.phase == Phase::Finished {
                            ("未执行".into(), MUTED)
                        } else if edit && item.from.name != item.to.name {
                            ("已改名".into(), BLUE)
                        } else {
                            ("待复制".into(), MUTED)
                        };
                        cell(ui, status, &summary, color);
                    })
                });
            }
        });
        if changed {
            self.error.clear();
            self.check();
        }
    }
    pub fn show(&mut self, ctx: &Context, worker: &mut Worker) -> bool {
        let busy = self.waiting.is_some();
        let edit = self.phase == Phase::Edit;
        let small = ctx.screen_rect().height() < 650.;
        let mut close = false;
        let total = self.items.iter().filter(|x| x.include).count();
        let completed = self.items.iter().filter(|x| x.rows.is_some()).count();
        let pending = total - completed;
        let subtitle = format!(
            "{}    /    逐表复制，不覆盖已有对象",
            engine(self.source.engine)
        );
        let mut panel = Popup::new("跨连接复制", &subtitle, icons::Icon::Table, 706.);
        panel.busy = busy;
        let dismiss = panel.show(ctx, Id::new("table-transfer"), |ui| {
            if small {
                for (label, p, color) in
                    [("来源", &self.source, BLUE), ("目标", &self.target, GREEN)]
                {
                    let path = format!(
                        "{label}    {}   /   {}     ·     {}:{}",
                        p.name, p.database, p.host, p.port
                    );
                    ui.add(Label::new(RichText::new(&path).color(color)).truncate())
                        .on_hover_text(path);
                }
            } else {
                ui.columns(2, |cols| {
                    endpoint(&mut cols[0], "来源", &self.source, self.items.len(), false);
                    endpoint(&mut cols[1], "目标", &self.target, total, true);
                });
            }
            if edit {
                ui.horizontal(|ui| {
                    ui.add_enabled_ui(completed == 0, |ui| {
                        ui.radio_value(&mut self.data, true, "结构和数据");
                        ui.radio_value(&mut self.data, false, "仅结构");
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.colored_label(
                            BLUE,
                            format!("已选 {pending} / {} 张表", self.items.len() - completed),
                        );
                    });
                });
            } else {
                ui.horizontal(|ui| {
                    if busy {
                        ui.spinner();
                    }
                    let msg = if self.progress.cancelled() && busy {
                        "正在取消…"
                    } else if self.phase == Phase::Checking {
                        "正在检查目标库…"
                    } else if busy {
                        "正在复制"
                    } else if self.error.is_empty() {
                        "复制完成"
                    } else {
                        "复制已停止"
                    };
                    ui.strong(msg);
                    ui.colored_label(BLUE, format!("已完成 {completed} / {total} 张表"));
                    ui.add(
                        ProgressBar::new(completed as f32 / total.max(1) as f32).desired_height(6.),
                    );
                });
                if busy {
                    ctx.request_repaint_after(std::time::Duration::from_millis(180));
                }
            }
            let height =
                (ctx.screen_rect().height() - if small { 373. } else { 445. }).clamp(85., 345.);
            ui.scope(|ui| self.list(ui, edit, height));
            if !self.error.is_empty() {
                popup::feedback(ui, &self.error, false);
            } else if let Some(issue) = self.items.iter().find_map(|x| x.issue.as_ref()) {
                popup::feedback(ui, issue, false);
            } else if edit {
                let note = if self.data {
                    "整表复制，忽略筛选与分页。"
                } else {
                    "只建空表，保留常规索引。"
                };
                popup::label(
                    ui,
                    &format!("{note}不复制外键、检查约束、触发器、权限和分区。遇错停止。"),
                );
            } else {
                popup::label(ui, "逐表提交，已完成的表会保留。");
            }
            if edit {
                match popup::footer(ui, "开始复制", false, self.valid(), false) {
                    Choice::Ok => self.start(worker, ctx),
                    Choice::Cancel => close = true,
                    _ => {}
                }
            } else {
                popup::divider(ui);
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if busy {
                            if popup::button(ui, "取消复制", None, !self.progress.cancelled()) {
                                self.progress.cancel();
                            }
                        } else {
                            close = popup::button(ui, "完成", Some(BLUE), true);
                            if pending > 0 && popup::button(ui, "调整未完成项", None, true) {
                                self.edit_remaining();
                            }
                        }
                    });
                });
            }
        });
        close || dismiss
    }
}
fn endpoint(ui: &mut Ui, title: &str, p: &Profile, count: usize, target: bool) {
    let color = if target { GREEN } else { BLUE };
    Frame::new()
        .fill(if target {
            Color32::from_rgb(238, 249, 245)
        } else {
            Color32::from_rgb(241, 246, 253)
        })
        .corner_radius(7.)
        .inner_margin(11)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(18., 20.), Sense::hover());
                icons::draw(
                    ui.painter(),
                    r.center(),
                    17.,
                    icons::Icon::Database(p.engine),
                );
                ui.colored_label(color, title);
                ui.add(Label::new(RichText::new(&p.name).strong()).truncate())
                    .on_hover_text(&p.name);
            });
            let addr = p.address();
            ui.add(Label::new(RichText::new(&addr).size(13.).color(MUTED)).truncate())
                .on_hover_text(addr);
            let path = format!("{}   /   {count} 张表", p.database);
            ui.add(Label::new(RichText::new(&path).color(color)).truncate())
                .on_hover_text(path);
        });
}
