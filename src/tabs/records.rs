use super::*;
use crate::ui::popup::{self, Choice};

impl Tab {
    pub(super) fn records(&mut self, ui: &mut Ui, ready: bool) {
        let valid = ready
            && self.table.as_ref().is_some_and(|t| !t.view)
            && !self.columns.is_empty()
            && self.columns.iter().all(|c| c.base)
            && self
                .grid
                .as_ref()
                .is_some_and(|g| g.headers.iter().eq(self.columns.iter().map(|c| &c.name)));
        if ui
            .add_enabled(
                valid,
                Button::new(RichText::new("＋ 新增").color(if valid { BLUE } else { MUTED })),
            )
            .on_disabled_hover_text("打开可写基表后可新增记录")
            .clicked()
        {
            self.error.clear();
            self.dialog = Some(Dialog::Record(
                Change::Insert(vec![Input::Default; self.columns.len()]),
                false,
            ));
        }
        let can_delete = valid && self.single_row().is_some() && self.columns.iter().any(|c| c.pk);
        if ui
            .add_enabled(can_delete, Button::new("删除"))
            .on_disabled_hover_text("请在有主键的基表中仅选择一行")
            .clicked()
            && let Some(i) = self.single_row()
        {
            self.delete_row(i);
        }
        ui.separator();
        let count = self.browse.rules.len();
        let label = if count == 0 {
            "筛选".to_string()
        } else {
            format!("筛选 ({count})")
        };
        if ui
            .add_enabled(
                ready && !self.columns.is_empty(),
                Button::new(label).selected(self.draft.is_some() || count > 0),
            )
            .on_hover_text("数据库筛选，应用到所有页")
            .clicked()
        {
            if self.draft.is_some() {
                self.draft = None;
            } else {
                let mut draft = self.browse.rules.clone();
                if draft.is_empty() {
                    draft.push(self.default_rule());
                }
                self.draft = Some(draft);
            }
        }
    }
    fn default_rule(&self) -> Rule {
        let index = self.selected.map_or(0, |(_, j)| j);
        Rule {
            column: self.columns[index].name.clone(),
            op: Op::Eq,
            value: String::new(),
        }
    }
    pub(super) fn delete_row(&mut self, i: usize) {
        let Some(t) = &self.table else { return };
        let Some(row) = self.grid.as_ref().and_then(|g| g.rows.get(i)) else {
            return;
        };
        let change = Change::Delete(row.clone());
        match change.prepare(self.p.engine, t, &self.columns) {
            Ok(_) => {
                self.error.clear();
                self.dialog = Some(Dialog::Record(change, true));
            }
            Err(e) => self.error = e.to_string(),
        }
    }
    pub(super) fn apply_browse(&mut self, next: Browse, w: &mut Worker, ctx: &Context) {
        if self.waiting.is_some() {
            return;
        }
        let t = self.table.as_ref().unwrap();
        if let Err(e) = next.select(self.p.engine, t, &self.columns, Some(0)) {
            self.error = e.to_string();
            return;
        }
        self.send(
            w,
            ctx,
            Job::Browse(t.clone(), self.columns.clone(), next.clone(), 0),
        );
        if self.waiting.is_some() {
            self.page = 0;
            self.browse = next;
        }
    }
    pub(super) fn criteria(&mut self, ui: &mut Ui, w: &mut Worker) {
        if self.draft.is_none() && self.browse.rules.is_empty() && self.browse.sort.is_none() {
            return;
        }
        let mut apply = None;
        let mut close = false;
        let mut clear = false;
        let mut reset_order = false;
        let blank = self.columns.first().map(|_| self.default_rule());
        Frame::new()
            .fill(Color32::from_rgb(242, 247, 253))
            .inner_margin(6)
            .corner_radius(4.)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.add_enabled_ui(self.waiting.is_none(), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if let Some((field, desc)) = &self.browse.sort {
                            reset_order = ui
                                .small_button(format!(
                                    "{} {}  ×",
                                    short(field, 22),
                                    if *desc { "降序" } else { "升序" }
                                ))
                                .on_hover_text("取消排序")
                                .clicked();
                        }
                        if !self.browse.rules.is_empty() {
                            ui.colored_label(
                                BLUE,
                                format!("已应用 {} 个条件", self.browse.rules.len()),
                            );
                            if self.draft.is_none() {
                                for rule in &self.browse.rules {
                                    ui.label(format!(
                                        "{} {} {}",
                                        short(&rule.column, 18),
                                        rule.op.label(),
                                        if rule.op.takes_value() {
                                            short(&rule.value, 22)
                                        } else {
                                            String::new()
                                        }
                                    ));
                                }
                            }
                            clear = ui.small_button("清除筛选").clicked();
                        } else if self.draft.is_some() {
                            ui.strong("筛选条件");
                            ui.weak("所有条件同时满足");
                        }
                    });
                    if let Some(rules) = &mut self.draft {
                        let mut remove = None;
                        ScrollArea::vertical()
                            .id_salt("rules")
                            .max_height(114.)
                            .show(ui, |ui| {
                                for (i, r) in rules.iter_mut().enumerate() {
                                    ui.push_id(i, |ui| {
                                        ui.horizontal_wrapped(|ui| {
                                            ui.weak(if i == 0 { "当" } else { "且" });
                                            ComboBox::from_id_salt("column")
                                                .width(145.)
                                                .selected_text(short(&r.column, 20))
                                                .show_ui(ui, |ui| {
                                                    for c in &self.columns {
                                                        ui.selectable_value(
                                                            &mut r.column,
                                                            c.name.clone(),
                                                            &c.name,
                                                        );
                                                    }
                                                });
                                            ComboBox::from_id_salt("op")
                                                .width(103.)
                                                .selected_text(r.op.label())
                                                .show_ui(ui, |ui| {
                                                    for op in Op::ALL {
                                                        ui.selectable_value(
                                                            &mut r.op,
                                                            op,
                                                            op.label(),
                                                        );
                                                    }
                                                });
                                            if r.op.takes_value() {
                                                ui.add(
                                                    TextEdit::singleline(&mut r.value)
                                                        .desired_width(182.)
                                                        .hint_text("输入条件值"),
                                                );
                                            }
                                            if ui
                                                .small_button("×")
                                                .on_hover_text("移除条件")
                                                .clicked()
                                            {
                                                remove = Some(i);
                                            }
                                        })
                                    });
                                }
                            });
                        if let Some(i) = remove {
                            rules.remove(i);
                        }
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(
                                    rules.len() < 12 && blank.is_some(),
                                    Button::new("＋ 条件"),
                                )
                                .clicked()
                            {
                                rules.push(blank.unwrap());
                            }
                            if ui
                                .add(
                                    Button::new(RichText::new("应用筛选").color(Color32::WHITE))
                                        .fill(BLUE),
                                )
                                .clicked()
                            {
                                apply = Some(rules.clone());
                            }
                            close = ui.button("取消").clicked();
                        });
                    }
                });
            });
        if close {
            self.draft = None;
        }
        if clear {
            apply = Some(vec![]);
        }
        if let Some(rules) = apply {
            self.apply_browse(
                Browse {
                    rules,
                    sort: self.browse.sort.clone(),
                },
                w,
                ui.ctx(),
            );
            if self.waiting.is_some() {
                self.draft = None;
            }
        } else if reset_order {
            self.apply_browse(
                Browse {
                    rules: self.browse.rules.clone(),
                    sort: None,
                },
                w,
                ui.ctx(),
            );
        }
    }
    pub(super) fn record_dialog(
        &mut self,
        ui: &mut Ui,
        w: &mut Worker,
        change: &mut Change,
        confirm: &mut bool,
    ) -> Choice {
        let t = self.table.as_ref().unwrap();
        let engine = self.p.engine;
        let deleting = matches!(change, Change::Delete(_));
        if deleting {
            popup::note(
                ui,
                "将按完整主键删除这条记录。请核对数据，注意外键级联。",
                true,
            );
        } else if !*confirm {
            popup::note(
                ui,
                "默认值由数据库决定。选择「填写」并留空会写入空字符串。",
                false,
            );
        } else {
            popup::note(
                ui,
                "请核对各字段的值，确认后将向目标表新增一条记录。",
                false,
            );
        }
        ScrollArea::vertical()
            .id_salt(("record", *confirm))
            .max_height((ui.ctx().screen_rect().height() - 305.).clamp(125., 305.))
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 5.;
                for (j, c) in self.columns.iter().enumerate() {
                    ui.push_id(j, |ui| {
                        ui.horizontal(|ui| {
                            ui.allocate_ui_with_layout(
                                vec2(156., 33.),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.set_width(156.);
                                    let name = if c.pk {
                                        format!("◆  {}", c.name)
                                    } else {
                                        c.name.clone()
                                    };
                                    ui.add(
                                        Label::new(RichText::new(name).color(if c.pk {
                                            BLUE
                                        } else {
                                            MUTED
                                        }))
                                        .truncate(),
                                    )
                                    .on_hover_text(format!("{}  {}", c.name, c.kind));
                                },
                            );
                            let shown = match change {
                                Change::Delete(row) => Some(
                                    row[j]
                                        .value
                                        .as_ref()
                                        .map_or("NULL".into(), |v| format!("{v:?}")),
                                ),
                                Change::Insert(inputs) => {
                                    let v = &mut inputs[j];
                                    if *confirm {
                                        Some(match v {
                                            Input::Value(s) => format!("{s:?}"),
                                            Input::Null => "NULL".into(),
                                            Input::Default => "数据库默认值".into(),
                                        })
                                    } else if !c.can_insert(engine) {
                                        Some(if c.managed {
                                            "自动生成".into()
                                        } else {
                                            format!("{} · 使用默认值", c.kind)
                                        })
                                    } else {
                                        ComboBox::from_id_salt("mode")
                                            .width(90.)
                                            .selected_text(match v {
                                                Input::Default => "默认",
                                                Input::Null => "NULL",
                                                Input::Value(_) => "填写",
                                            })
                                            .show_ui(ui, |ui| {
                                                if ui
                                                    .selectable_label(
                                                        matches!(v, Input::Value(_)),
                                                        "填写",
                                                    )
                                                    .clicked()
                                                    && !matches!(v, Input::Value(_))
                                                {
                                                    *v = Input::Value(String::new());
                                                }
                                                ui.selectable_value(v, Input::Default, "默认");
                                                if c.nullable {
                                                    ui.selectable_value(v, Input::Null, "NULL");
                                                }
                                            });
                                        if let Input::Value(s) = v {
                                            ui.add(popup::input(s, &c.kind));
                                        } else {
                                            ui.weak(&c.kind);
                                        }
                                        None
                                    }
                                }
                            };
                            if let Some(s) = shown {
                                ui.add(Label::new(s).wrap().selectable(true));
                            }
                        })
                    });
                    ui.separator();
                }
            });
        popup::feedback(ui, &self.error, false);
        if self.updating {
            ui.spinner();
            return Choice::None;
        }
        let action = if deleting {
            "确认删除 1 行"
        } else if *confirm {
            "确认新增 1 行"
        } else {
            "核对新增记录…"
        };
        let answer = popup::footer(ui, action, deleting, true, *confirm && !deleting);
        match answer {
            Choice::Ok if *confirm => self.send(
                w,
                ui.ctx(),
                Job::Change(t.clone(), self.columns.clone(), change.clone()),
            ),
            Choice::Back => *confirm = false,
            Choice::Ok => match change.prepare(engine, t, &self.columns) {
                Ok(_) => {
                    *confirm = true;
                    self.error.clear();
                }
                Err(e) => self.error = e.to_string(),
            },
            _ => {}
        }
        answer
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_field_names_keep_insert_controls_aligned_and_footer_visible() {
        let ctx = Context::default();
        let mut worker = Worker::default();
        let columns = (0..25)
            .map(|j| Column {
                comment: None,
                name: if j == 0 {
                    "id".into()
                } else {
                    format!("very_long_field_name_that_would_push_out_the_input_{j}")
                },
                kind: "varchar".into(),
                pk: j == 0,
                base: true,
                editable: true,
                nullable: false,
                managed: false,
            })
            .collect::<Vec<_>>();
        let mut tab = Tab {
            table: Some(Table {
                schema: "sales".into(),
                name: "orders".into(),
                view: false,
            }),
            dialog: Some(Dialog::Record(
                Change::Insert(vec![Input::Default; columns.len()]),
                false,
            )),
            columns,
            ..Default::default()
        };
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(890., 540.));
        let mut positions = vec![];
        let mut cancel = None;
        for _ in 0..4 {
            let frame = ctx.run(
                RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    tab.dialog_ui(ctx, &mut worker);
                },
            );
            positions.clear();
            for shape in frame.shapes {
                if let epaint::Shape::Text(t) = shape.shape {
                    match t.galley.text() {
                        "默认" => positions.push(t.pos.x),
                        "取消" => cancel = Some(t.pos),
                        _ => {}
                    }
                }
            }
        }
        assert!(positions.len() >= 2);
        assert!(
            positions.iter().all(|x| (positions[0] - x).abs() < 1.),
            "{positions:?}"
        );
        assert!(screen.shrink(10.).contains(cancel.unwrap()));
        assert_eq!(worker.pending, 0);
    }
}
