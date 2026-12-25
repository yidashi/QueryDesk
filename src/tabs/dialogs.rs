use super::*;
use crate::ui::{
    icons::Icon,
    popup::{self, Choice, Popup},
};
use std::{fs, io::Write};

pub(super) enum Dialog {
    ApplyDesign(String, bool),
    Details {
        index: usize,
        search: String,
    },
    Record(Change, bool),
    Close,
    Export(String),
    Snapshot,
    Path(FileAction, String),
    Overwrite(PathBuf),
    Cell {
        i: usize,
        j: usize,
        text: String,
        null: bool,
        confirm: bool,
    },
}
pub(super) enum FileAction {
    Open,
    Save,
    Export(String),
    Snapshot,
}
pub(super) enum Outcome {
    Close,
    Open(PathBuf, String),
}

impl Tab {
    pub(super) fn save(&mut self) {
        if let Some(path) = self.file.clone() {
            if let Err(e) = self.write(path) {
                self.error = e.to_string();
            }
        } else {
            self.file_action(FileAction::Save);
        }
    }
    fn write(&mut self, path: PathBuf) -> std::io::Result<()> {
        let mut tmp =
            tempfile::NamedTempFile::new_in(path.parent().unwrap_or(std::path::Path::new(".")))?;
        tmp.write_all(self.sql.as_bytes())?;
        tmp.as_file().sync_all()?;
        tmp.persist(&path)?;
        self.file = Some(path);
        self.dirty = false;
        self.error.clear();
        self.status = "SQL 已保存".into();
        Ok(())
    }
    pub(super) fn file_action(&mut self, action: FileAction) {
        #[cfg(windows)]
        {
            use rfd::FileDialog;
            let file = match &action {
                FileAction::Snapshot | FileAction::Export(_) => FileDialog::new()
                    .add_filter("CSV", &["csv"])
                    .set_file_name("data.csv")
                    .save_file(),
                FileAction::Save => FileDialog::new()
                    .add_filter("SQL", &["sql"])
                    .set_file_name("query.sql")
                    .save_file(),
                FileAction::Open => FileDialog::new().add_filter("SQL", &["sql"]).pick_file(),
            };
            if let Some(f) = file {
                self.dialog = Some(Dialog::Path(action, f.to_string_lossy().into_owned()));
            }
        }
        #[cfg(not(windows))]
        {
            self.dialog = Some(Dialog::Path(action, String::new()));
        }
    }
    fn review_design(
        &mut self,
        ui: &mut Ui,
        w: &mut Worker,
        sql: &str,
        confirmed: &mut bool,
    ) -> Choice {
        let Some(design) = self.design.as_ref() else {
            return Choice::Cancel;
        };
        let deleted = design
            .removed
            .iter()
            .map(|i| design.original[*i].column.name.as_str())
            .collect::<Vec<_>>();
        let mut warnings = Vec::new();
        let rebuild = design.rebuild(self.p.engine);
        let keys = design.primary_changed() || design.auto_changed();
        if rebuild {
            warnings.push("需要独占表并在事务中复制数据、替换原表。对象 ID 会变化，可能阻塞其他连接并占用额外磁盘空间。".into());
        }
        if design.primary_changed() {
            warnings.push("主键将发生变更，请检查外键依赖和重复值。".into());
        }
        if design.auto_changed() {
            warnings.push("自增属性将发生变更，请核对已有编号与默认值。".into());
        }
        if !design.order.is_empty() {
            warnings.push("字段顺序将改变，请检查按位置读写数据的程序。".into());
        }
        if !deleted.is_empty() {
            warnings.push(format!(
                "永久删除字段及其全部数据    {}",
                deleted.join("、")
            ));
        }
        for (&i, replacement) in &design.index_edits {
            let original = &design.original_indexes[i].key;
            let op = match replacement {
                None => "删除",
                Some(next) if original.renamed_to(next) => "重命名",
                Some(_) => "重建",
            };
            let unique = if original.unique
                && !replacement
                    .as_ref()
                    .is_some_and(|k| k.unique && k.columns == original.columns)
            {
                "，原唯一性限制可能失效"
            } else {
                ""
            };
            warnings.push(format!("{op}索引    {}{unique}", original.name));
        }
        popup::note(
            ui,
            "修改类型或缩短长度可能造成数据损失，改名可能影响依赖对象。请核对目标和 SQL，确认已备份。",
            true,
        );
        ui.label(format!("服务器    {}", self.p.address()));
        ScrollArea::vertical()
            .max_height((ui.ctx().screen_rect().height() - 390.).clamp(90., 290.))
            .show(ui, |ui| {
                for message in warnings {
                    ui.colored_label(Color32::DARK_RED, message);
                }
                ui.monospace(sql);
            });
        popup::feedback(ui, &self.error, false);
        if self.updating {
            ui.spinner();
            return Choice::None;
        }
        if rebuild {
            ui.checkbox(confirmed, "我已备份，确认重建并替换原表");
        } else if !deleted.is_empty() {
            ui.checkbox(
                confirmed,
                format!("我确认永久删除以上 {} 个字段及其数据", deleted.len()),
            );
        } else if keys {
            ui.checkbox(confirmed, "我已核对主键和自增属性变更");
        }
        let answer = popup::footer(
            ui,
            "确认执行",
            true,
            (deleted.is_empty() && !keys && !rebuild) || *confirmed,
            false,
        );
        if answer == Choice::Ok
            && let Some(d) = &self.design
        {
            if d.sql(self.p.engine, &self.columns).as_deref().ok() == Some(sql) {
                self.send(w, ui.ctx(), Job::ApplyDesign(Box::new(d.clone())));
            } else {
                self.error = "草稿已变化，请重新核对".into();
            }
        }
        answer
    }
    pub(super) fn dialog_ui(&mut self, ctx: &Context, w: &mut Worker) -> Option<Outcome> {
        let mut d = self.dialog.take()?;
        let mut outcome = None;
        let mut done = false;
        let mut path = None;
        let mut export = false;
        let mut snapshot = false;
        let cell_id = match &d {
            Dialog::Cell { i, j, .. } => Some((self.loaded, *i, *j)),
            _ => None,
        };
        let title = match &d {
            Dialog::Details { .. } => "记录详情",
            Dialog::Record(Change::Delete(_), _) => "删除记录",
            Dialog::Record(_, true) => "确认新增记录",
            Dialog::Record(_, false) => "新增记录",
            Dialog::ApplyDesign(..) => "确认修改表结构",
            Dialog::Close => "关闭标签页",
            Dialog::Snapshot | Dialog::Path(FileAction::Snapshot, _) => "导出当前结果",
            Dialog::Export(_) => {
                if self.table.is_some() {
                    "导出整张表"
                } else {
                    "执行 SQL 并导出 CSV"
                }
            }
            Dialog::Path(FileAction::Open, _) => "打开 SQL 文件",
            Dialog::Path(FileAction::Save, _) => "保存 SQL 文件",
            Dialog::Path(FileAction::Export(_), _) => "导出 CSV",
            Dialog::Overwrite(_) => "替换已有文件？",
            Dialog::Cell { confirm: true, .. } => "确认更新 1 行",
            Dialog::Cell { .. } => "单元格详情",
        };
        let subject = self.table.as_ref().map_or_else(
            || self.title(),
            |t| {
                if t.schema.is_empty()
                    || (self.p.engine == Engine::MySql && t.schema == self.p.database)
                {
                    t.name.clone()
                } else {
                    format!("{}.{}", t.schema, t.name)
                }
            },
        );
        let subtitle = format!("{}   /   {}", self.target(), subject);
        let icon = if matches!(
            d,
            Dialog::ApplyDesign(..)
                | Dialog::Record(..)
                | Dialog::Cell { .. }
                | Dialog::Details { .. }
        ) {
            Icon::Table
        } else {
            Icon::Query
        };
        let mut panel = Popup::new(
            title,
            &subtitle,
            icon,
            if matches!(d, Dialog::Details { .. } | Dialog::ApplyDesign(..)) {
                620.
            } else if matches!(d, Dialog::Record(..)) {
                560.
            } else {
                500.
            },
        );
        panel.danger = matches!(
            d,
            Dialog::Record(Change::Delete(_), _) | Dialog::Overwrite(_) | Dialog::Close
        );
        panel.busy = self.updating;
        let dismiss = panel.show(
            ctx,
            Id::new(("tab-dialog", self.id, cell_id, title)),
            |ui| {
                let answer = match &mut d {
                    Dialog::Details { index, search } => self.details(ui, index, search),
                    Dialog::Record(change, confirm) => self.record_dialog(ui, w, change, confirm),
                    Dialog::ApplyDesign(sql, confirmed) => {
                        self.review_design(ui, w, sql, confirmed)
                    }
                    Dialog::Close => {
                        if self.dirty {
                            ui.label(if self.design.is_some() {
                                "表设计尚未保存。要保留修改，请返回设计器生成并保存 SQL。"
                            } else {
                                "当前 SQL 尚未保存，关闭后将丢失修改。"
                            });
                        }
                        if self.waiting.is_some() {
                            popup::note(ui, "后台任务可能继续执行，关闭后无法查看执行结果。", true);
                        }
                        let answer = popup::footer(ui, "仍然关闭", true, true, false);
                        if answer == Choice::Ok {
                            outcome = Some(Outcome::Close);
                            done = true;
                        }
                        answer
                    }
                    Dialog::Snapshot => {
                        let g = self.grid.as_ref().unwrap();
                        ui.strong(format!(
                            "结果 {}    ·    {} 行    ·    CSV",
                            self.result_index + 1,
                            self.matches.len()
                        ));
                        ui.label("仅导出当前显示的行，保留查找条件，不重新执行 SQL。");
                        if g.more || self.page > 0 || g.rows.iter().flatten().any(|c| c.truncated) {
                            popup::note(ui, "当前为分页或截断的预览，仅导出已加载的内容。", true);
                        }
                        popup::label(ui, "NULL 和空字符串均写为空字段。");
                        let answer = popup::footer(ui, "选择 CSV 文件", false, true, false);
                        snapshot = answer == Choice::Ok;
                        answer
                    }
                    Dialog::Export(sql) => {
                        if self.table.is_none() {
                            popup::note(
                                ui,
                                "将重新执行下方 SQL，可能修改数据库。请核对执行内容。",
                                true,
                            );
                        } else {
                            popup::note(ui, "将忽略筛选与查找，导出整张表。", false);
                        }
                        preview(ui, sql);
                        popup::label(ui, "导出全部结果行，NULL 和空字符串均写为空字段。");
                        let answer = popup::footer(ui, "选择文件并执行", false, true, false);
                        export = answer == Choice::Ok;
                        answer
                    }
                    Dialog::Path(_, s) => {
                        let answer = if cfg!(windows) {
                            Choice::Ok
                        } else {
                            popup::label(ui, "文件路径");
                            ui.add(popup::input(s, "输入绝对文件路径"));
                            popup::footer(
                                ui,
                                "确定",
                                false,
                                std::path::Path::new(s).is_absolute(),
                                false,
                            )
                        };
                        if answer == Choice::Ok {
                            path = Some(PathBuf::from(&*s));
                        }
                        answer
                    }
                    Dialog::Overwrite(p) => {
                        ui.label("替换后将覆盖文件的原有内容。");
                        preview(ui, &p.display().to_string());
                        let answer = popup::footer(ui, "替换文件", true, true, false);
                        if answer == Choice::Ok {
                            if let Err(e) = self.write(p.clone()) {
                                self.error = e.to_string();
                            }
                            done = true;
                        }
                        answer
                    }
                    Dialog::Cell {
                        i,
                        j,
                        text,
                        null,
                        confirm,
                    } => {
                        let grid = self.grid.as_ref().unwrap();
                        let row = &grid.rows[*i];
                        let old = &row[*j];
                        let edit = self.table.clone().map(|table| Edit {
                            table,
                            columns: self.columns.clone(),
                            row: row.clone(),
                            index: *j,
                            new: None,
                        });
                        let reason = edit.as_ref().map_or(Some("查询结果只读".into()), |e| {
                            e.check_eligibility(self.p.engine)
                                .err()
                                .map(|e| e.to_string())
                        });
                        ui.horizontal(|ui| {
                            popup::label(ui, &format!("第 {} 行", self.page * PAGE_SIZE + *i + 1));
                            ui.add(
                                Label::new(RichText::new(&grid.headers[*j]).strong()).truncate(),
                            )
                            .on_hover_text(&grid.headers[*j]);
                        });
                        if old.truncated {
                            popup::note(ui, "此值已截断，仅显示部分内容。", true);
                        }
                        if let Some(reason) = reason {
                            preview(ui, old.value.as_deref().unwrap_or("NULL"));
                            popup::label(ui, &reason);
                            let answer = popup::footer(ui, "复制值", false, true, false);
                            if answer == Choice::Ok {
                                ctx.copy_text(old.value.clone().unwrap_or_else(|| "NULL".into()));
                                done = true;
                            }
                            answer
                        } else {
                            let mut edit = edit.unwrap();
                            if !*confirm {
                                if edit.columns[*j].nullable {
                                    ui.checkbox(null, "设置为 NULL");
                                }
                                ScrollArea::vertical().max_height(150.).show(ui, |ui| {
                                    ui.add_enabled(
                                        !*null,
                                        TextEdit::multiline(text)
                                            .margin(Margin::same(9))
                                            .desired_width(f32::INFINITY)
                                            .desired_rows(5),
                                    );
                                });
                            }
                            edit.new = (!*null).then(|| text.clone());
                            if *confirm {
                                let keys = edit
                                    .columns
                                    .iter()
                                    .zip(&edit.row)
                                    .filter(|(c, _)| c.pk)
                                    .map(|(c, k)| {
                                        format!(
                                            "{} = {}",
                                            c.name,
                                            short(k.value.as_deref().unwrap_or_default(), 46)
                                        )
                                    })
                                    .collect::<Vec<_>>()
                                    .join("    ");
                                ui.add(Label::new(&keys).truncate()).on_hover_text(&keys);
                                ui.columns(2, |panes| {
                                    for (ui, (name, value)) in panes
                                        .iter_mut()
                                        .zip([("原值", &old.value), ("新值", &edit.new)])
                                    {
                                        popup::label(ui, name);
                                        preview(ui, &display(value));
                                    }
                                });
                            }
                            popup::feedback(ui, &self.error, false);
                            if self.updating {
                                ui.spinner();
                                Choice::None
                            } else {
                                let answer = popup::footer(
                                    ui,
                                    if *confirm {
                                        "确认提交"
                                    } else {
                                        "核对修改…"
                                    },
                                    false,
                                    edit.new != old.value,
                                    *confirm,
                                );
                                match answer {
                                    Choice::Ok if *confirm => self.send(w, ctx, Job::Update(edit)),
                                    Choice::Ok => match edit.statement(self.p.engine) {
                                        Ok(_) => {
                                            *confirm = true;
                                            self.error.clear();
                                        }
                                        Err(e) => self.error = e.to_string(),
                                    },
                                    Choice::Back => *confirm = false,
                                    _ => {}
                                }
                                answer
                            }
                        }
                    }
                };
                done |= answer == Choice::Cancel;
            },
        );
        if snapshot {
            self.file_action(FileAction::Snapshot);
            return None;
        }
        if export && let Dialog::Export(sql) = d {
            self.file_action(FileAction::Export(sql));
            return None;
        }
        if let Some(file) = path
            && let Dialog::Path(action, _) = d
        {
            match action {
                FileAction::Open => match fs::read_to_string(&file) {
                    Ok(sql) => {
                        outcome = Some(Outcome::Open(
                            file,
                            sql.trim_start_matches('\u{feff}').to_owned(),
                        ))
                    }
                    Err(e) => self.error = e.to_string(),
                },
                FileAction::Save => {
                    if file.exists() {
                        self.dialog = Some(Dialog::Overwrite(file));
                    } else if let Err(e) = self.write(file) {
                        self.error = e.to_string();
                    }
                }
                FileAction::Snapshot => {
                    if let Some(grid) = self.grid.clone() {
                        self.send(w, ctx, Job::Snapshot(grid, self.matches.clone(), file));
                    }
                }
                FileAction::Export(sql) => self.send(w, ctx, Job::Export(sql, file)),
            }
            return outcome;
        }
        if !done && !dismiss {
            self.dialog = Some(d);
        }
        outcome
    }
}
fn display(value: &Option<String>) -> String {
    value
        .as_ref()
        .map_or_else(|| "NULL".into(), |v| format!("{v:?}"))
}
fn preview(ui: &mut Ui, s: &str) {
    Frame::new()
        .fill(Color32::from_rgb(244, 248, 252))
        .inner_margin(10.)
        .corner_radius(6.)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ScrollArea::both()
                .id_salt(ui.next_auto_id())
                .max_height(110.)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.add(
                        Label::new(RichText::new(s).monospace())
                            .extend()
                            .selectable(true),
                    );
                });
        });
}
