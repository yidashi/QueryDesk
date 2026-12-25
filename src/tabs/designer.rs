use super::*;
use crate::model::design::{DefaultValue, Design, Field, Index, Kind};
use crate::ui::{name_matches, name_search};

impl Tabs {
    pub(crate) fn structure_target(&self, id: u64) -> Option<(&Profile, &Table)> {
        let tab = self.tabs.iter().find(|tab| tab.waiting == Some(id))?;
        Some((&tab.p, &tab.design.as_ref()?.target))
    }

    pub fn design(&mut self, p: Profile, table: Option<Table>, worker: &mut Worker, ctx: &Context) {
        if let Some(t) = &table
            && let Some(i) = self.tabs.iter().position(|tab| {
                tab.p == p
                    && tab
                        .design
                        .as_ref()
                        .is_some_and(|d| d.alter && d.target == *t)
            })
        {
            self.activate(i);
            return;
        }
        let design = Design::new(&p, table.clone());
        self.push(Tab {
            p,
            design: Some(design),
            ..Default::default()
        });
        if let Some(t) = table {
            self.tabs[self.current].send(worker, ctx, Job::Structure(t));
        }
    }
}
impl Tab {
    pub(super) fn design_ui(&mut self, ui: &mut Ui, w: &mut Worker, keys: bool) -> Option<String> {
        if self.updating {
            ui.disable();
        }
        let engine = self.p.engine;
        let target = self.target();
        let design = self.design.as_mut().unwrap();
        let existing = design.alter;
        let mut open = false;
        let mut retry = false;
        let mut copy = false;
        let mut apply = false;
        let before = design.clone();
        let focus = command(ui, keys, Key::F);
        if focus {
            self.index_page = false;
        }
        let mut reset_scroll = false;
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(BLUE, target);
            ui.separator();
            if engine.has_schemas() {
                ui.label("架构");
                ui.add_enabled(
                    !existing,
                    TextEdit::singleline(&mut design.target.schema).desired_width(86.),
                );
            }
            ui.label("表名");
            ui.add_enabled(
                !existing,
                TextEdit::singleline(&mut design.target.name)
                    .desired_width(185.)
                    .hint_text("输入表名"),
            );
            if let Some(storage) = design
                .original
                .first()
                .and_then(|d| d.mysql_engine.as_ref())
            {
                ui.weak(storage).on_hover_text("当前表的存储引擎");
            }
            if existing && self.columns.is_empty() {
                if self.waiting.is_some() {
                    ui.spinner();
                } else {
                    retry = ui.button("重新读取").clicked();
                }
            } else if !self.index_page {
                let width = 225.;
                ui.add_space((ui.available_size_before_wrap().x - width - 10.).max(0.));
                reset_scroll = name_search(ui, &mut self.field_search, "搜索字段名", width, focus);
            }
        });
        if !self.error.is_empty() {
            ui.colored_label(Color32::DARK_RED, &self.error);
        }
        if retry {
            let t = design.target.clone();
            self.send(w, ui.ctx(), Job::Structure(t));
            return None;
        }
        if existing && self.columns.is_empty() {
            return None;
        }
        let available = ui.available_height();
        let total = design.fields.len() + self.columns.len();
        let mut needle = self.field_search.trim().to_lowercase();
        let count = if needle.is_empty() || self.index_page {
            total.to_string()
        } else {
            let hits = self
                .columns
                .iter()
                .enumerate()
                .filter(|(i, c)| {
                    name_matches(&c.name, &needle) || name_matches(design.name_at(*i, c), &needle)
                })
                .count()
                + design
                    .fields
                    .iter()
                    .filter(|f| name_matches(&f.name, &needle))
                    .count();
            format!("{hits}/{total}")
        };
        let mut added = false;
        Frame::new()
            .fill(Color32::from_rgb(242, 246, 251))
            .inner_margin(6)
            .corner_radius(4.)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(&mut self.index_page, false, format!("字段  {count}"));
                    ui.selectable_value(
                        &mut self.index_page,
                        true,
                        format!(
                            "索引  {}",
                            design.original_indexes.len() + design.indexes.len()
                        ),
                    );
                    ui.separator();
                    if self.index_page {
                        if ui.button("＋ 添加索引").clicked() {
                            design.indexes.push(Index::default());
                            added = true;
                        }
                        ui.weak("按选择顺序组合，可调整列顺序");
                    } else {
                        if ui.button("＋ 添加字段").clicked() {
                            self.field_search.clear();
                            needle.clear();
                            design.fields.push(Field::default());
                            added = true;
                        }
                        if !design.order.is_empty() && ui.button("恢复原顺序").clicked() {
                            design.order.clear();
                        }
                        if existing {
                            if !design.removed.is_empty() {
                                ui.colored_label(
                                    Color32::DARK_RED,
                                    format!("待删除 {} 个字段", design.removed.len()),
                                );
                            } else if design.edits.is_empty() {
                                ui.weak("勾选多列组成联合主键");
                            } else {
                                ui.colored_label(
                                    BLUE,
                                    format!("已修改 {} 个字段", design.edits.len()),
                                );
                            }
                        } else {
                            ui.weak("按字段顺序生成主键");
                        }
                    }
                });
            });
        let mut scroll = ScrollArea::both().id_salt(("structure", self.index_page));
        if reset_scroll {
            scroll = scroll.scroll_offset(Vec2::ZERO);
        }
        scroll
            .auto_shrink([false, false])
            .max_height(((available - 105.) * 0.59).max(98.))
            .show(ui, |ui| {
                if self.index_page {
                    indexes(ui, engine, design, &self.columns);
                } else {
                    fields(ui, engine, design, &self.columns, &needle);
                }
                if added {
                    ui.scroll_to_cursor(Some(Align::BOTTOM));
                }
            });
        if *design != before {
            self.status.clear();
            self.error.clear();
            self.dirty = !existing || design.has_changes();
        }
        let sql = design.sql(engine, &self.columns);
        let save = command(ui, keys && sql.is_ok() && self.waiting.is_none(), Key::S);
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.strong("SQL 预览");
            if existing {
                if self.status.starts_with("表结构已更新") {
                    ui.colored_label(crate::ui::GREEN, &self.status);
                }
                apply = ui
                    .add_enabled(
                        sql.is_ok() && self.waiting.is_none(),
                        Button::new(RichText::new("应用修改…").color(Color32::WHITE)).fill(BLUE),
                    )
                    .on_hover_text("Ctrl+S    核对 SQL 后再修改数据库")
                    .clicked()
                    || save;
            } else {
                ui.weak("生成后在查询页手动执行");
            }
            if design.rebuild(engine) {
                ui.colored_label(Color32::DARK_RED, "需重建表，仅可从设计器事务提交");
                return;
            }
            copy = ui
                .add_enabled(sql.is_ok(), Button::new("复制 SQL"))
                .clicked();
            open = ui
                .add_enabled(sql.is_ok(), Button::new("在查询中打开"))
                .on_hover_text("在新标签中核对和保存 SQL")
                .clicked()
                || (!existing && save);
        });
        match sql {
            Ok(sql) => {
                if apply {
                    self.error.clear();
                    self.dialog = Some(Dialog::ApplyDesign(sql.clone(), false));
                }
                Frame::new()
                    .fill(Color32::from_rgb(248, 250, 253))
                    .stroke(Stroke::new(1., Color32::from_rgb(218, 226, 235)))
                    .inner_margin(9)
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ScrollArea::vertical()
                            .id_salt("ddl-preview")
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                let galley =
                                    crate::sql::layout(ui, &sql, ui.available_width(), engine);
                                ui.add(Label::new(galley).selectable(true));
                            });
                    });
                if copy {
                    ui.ctx().copy_text(sql.clone());
                }
                open.then_some(sql)
            }
            Err(e) => {
                ui.colored_label(Color32::from_rgb(158, 93, 17), format!("{e:#}"));
                None
            }
        }
    }
}
fn default_cell(
    ui: &mut Ui,
    id: impl std::hash::Hash,
    value: &mut DefaultValue,
    old: Option<&design::Definition>,
    nullable: bool,
    temporal: bool,
) {
    use DefaultValue::*;
    let current = old.and_then(|o| o.default.as_deref());
    let label = match value {
        Keep => match current {
            Some("") => "空字符串",
            Some(v) => v,
            None => "未设置",
        },
        Absent => "无默认值",
        Null => "NULL",
        Literal(_) => "常量",
        CurrentTimestamp => "当前时间",
    };
    let label = label.to_owned();
    let literal = matches!(value, Literal(_));
    ui.horizontal(|ui| {
        ComboBox::from_id_salt(("default", &id))
            .width(if literal { 67. } else { 136. })
            .selected_text(&label)
            .truncate()
            .show_ui(ui, |ui| {
                if old.is_some() {
                    ui.selectable_value(value, Keep, "保留原值");
                }
                ui.selectable_value(value, Absent, "无默认值");
                if nullable {
                    ui.selectable_value(value, Null, "NULL");
                }
                if ui.selectable_label(literal, "常量（文本或数字）").clicked() && !literal
                {
                    *value = Literal(
                        if old.is_some_and(|o| o.constraint.is_none() && o.extra.is_empty()) {
                            current.unwrap_or_default().into()
                        } else {
                            String::new()
                        },
                    );
                }
                if temporal {
                    ui.selectable_value(value, CurrentTimestamp, "当前时间");
                }
            })
            .response
            .on_hover_text(format!(
                "原默认值    {}\n常量直接填写，不需要加引号。",
                current.unwrap_or("未设置")
            ));
        if let Literal(text) = value {
            ui.add(
                TextEdit::singleline(text)
                    .id_salt(("value", id))
                    .desired_width(118.)
                    .hint_text("空字符串"),
            )
            .on_hover_text("直接输入，不加引号。留空表示空字符串。");
        }
    });
}
fn key_cells(
    ui: &mut Ui,
    enabled: bool,
    pk: &mut bool,
    auto: &mut bool,
    can_auto: bool,
    auto_pk: bool,
) {
    ui.add_enabled(enabled, Checkbox::without_text(pk))
        .on_hover_text("主键支持多选，勾选后不允许 NULL");
    if ui
        .add_enabled(can_auto, Checkbox::without_text(auto))
        .on_hover_text("一张表只允许一个自增整数列。启用后会移除默认值并设为非空。")
        .changed()
        && *auto
        && auto_pk
    {
        *pk = true;
    }
}

fn existing_keys(
    ui: &mut Ui,
    e: Engine,
    d: &Design,
    old: &design::Definition,
    f: &mut design::Revision,
) {
    let auto_pk = (e.mysql() || e == Engine::Sqlite) && !d.has_primary();
    let was_auto = f.auto;
    let was_key = f.pk || f.auto;
    key_cells(
        ui,
        design::key_type(&f.kind, &f.size)
            || (matches!(e, Engine::Sqlite | Engine::PostgreSql) && f.kind == "text"),
        &mut f.pk,
        &mut f.auto,
        design::integer_type(&f.kind),
        auto_pk,
    );
    if f.pk || f.auto {
        f.nullable = false;
    } else if was_key {
        f.nullable = old.column.nullable;
    }
    if f.auto && !was_auto && (old.default.is_some() || f.default != DefaultValue::Keep) {
        f.default = DefaultValue::Absent;
    }
    if !f.auto && was_auto && !old.auto() && f.default == DefaultValue::Absent {
        f.default = DefaultValue::Keep;
    }
}

fn save_revision(d: &mut Design, i: usize, f: design::Revision) {
    if f == d.original[i].draft() {
        d.edits.remove(&i);
    } else {
        d.edits.insert(i, f);
    }
}

fn existing_row(ui: &mut Ui, e: Engine, d: &mut Design, i: usize, c: &crate::model::Column) {
    let def = d.original.get(i);
    let locked = def.map_or(Some("尚未读取完整属性"), |def| def.locked(e));
    let changed = d.edits.contains_key(&i);

    let removed = d.removed.contains(&i);
    if removed || locked.is_some() {
        if removed {
            ui.label(
                RichText::new(&c.name)
                    .strikethrough()
                    .color(Color32::DARK_RED),
            );
        } else {
            ui.label(&c.name);
        }
        ui.label(c.kind.to_ascii_uppercase());
        ui.weak(def.map_or("", |x| x.size.as_str()));
        ui.label(if c.nullable { "是" } else { "否" });
        let mut editable = def
            .filter(|old| !removed && old.supports_layout(e))
            .map(|old| {
                let mut f = d.edits.get(&i).cloned().unwrap_or_else(|| old.draft());
                existing_keys(ui, e, d, old, &mut f);
                f
            });
        if editable.is_none() {
            ui.colored_label(BLUE, if c.pk { "PK" } else { "—" });
            ui.weak(if c.managed { "托管" } else { "—" });
        }
        let default = def.and_then(|x| x.default.as_deref()).unwrap_or("—");
        if editable.as_ref().is_some_and(|f| f.auto) {
            ui.weak("—");
        } else {
            ui.add(Label::new(default).truncate())
                .on_hover_text(default);
        }
        if removed {
            if ui.button("撤销删除").clicked() {
                d.removed.remove(&i);
            }
        } else if editable.is_some() {
            if !changed {
                ui.weak("可改键属性");
            } else if ui.button("还原").clicked() {
                editable = def.map(design::Definition::draft);
            }
        } else {
            ui.weak(locked.unwrap_or("只读"))
                .on_hover_text("无法完整保留该列的定义，暂不允许直接修改");
        }
        if e.mysql() || e == Engine::PostgreSql {
            ui.add(Label::new(def.map_or("", |x| x.comment.as_str())).truncate());
        }
        if let Some(f) = editable {
            save_revision(d, i, f);
        }
        return;
    }
    let old = def.unwrap();
    let mut f = d.edits.get(&i).cloned().unwrap_or_else(|| old.draft());
    let previous = f.name.clone();
    ui.add(
        TextEdit::singleline(&mut f.name)
            .id_salt(("alter-name", i))
            .desired_width(166.)
            .min_size(vec2(166., 26.)),
    )
    .on_hover_text(format!("原字段名  {}", c.name));
    let label = if old.modifier.is_empty() {
        f.kind.to_ascii_uppercase()
    } else {
        format!("{} {}", f.kind.to_ascii_uppercase(), old.modifier)
    };
    ComboBox::from_id_salt(("alter-type", i))
        .selected_text(label)
        .width(128.)
        .show_ui(ui, |ui| {
            for &kind in design::types(e) {
                if ui
                    .selectable_label(f.kind == kind, kind.to_ascii_uppercase())
                    .clicked()
                    && f.kind != kind
                {
                    f.kind = kind.into();
                    f.size = if kind == c.kind {
                        old.size.clone()
                    } else {
                        design::initial_size(kind, e).into()
                    };
                }
            }
        });
    if design::has_size(&f.kind, e) {
        ui.add(
            TextEdit::singleline(&mut f.size)
                .id_salt(("alter-size", i))
                .desired_width(83.)
                .min_size(vec2(83., 26.)),
        )
        .on_hover_text("长度或精度和小数位，例如 100 或 18,2");
    } else {
        ui.weak("—");
    }
    ui.add_enabled(!f.pk && !f.auto, Checkbox::without_text(&mut f.nullable));
    existing_keys(ui, e, d, old, &mut f);
    if f.auto {
        ui.weak("—");
    } else {
        default_cell(
            ui,
            ("edit", i),
            &mut f.default,
            Some(old),
            f.nullable,
            matches!(
                f.kind.as_str(),
                "datetime"
                    | "timestamp"
                    | "timestamptz"
                    | "datetime2"
                    | "datetimeoffset"
                    | "smalldatetime"
            ) || e == Engine::SqlServer && f.kind == "date",
        );
    }
    ui.horizontal(|ui| {
        let protected = c.pk || old.auto();
        if protected && !changed {
            ui.weak("—")
                .on_hover_text("如需删除，请先取消主键和自增并保存");
        } else if ui.add_enabled(changed, Button::new("还原")).clicked() {
            f = old.draft();
        }
        if !protected
            && ui
                .button(RichText::new("删除").color(Color32::DARK_RED))
                .on_hover_text("标记删除，确认执行前可撤销")
                .clicked()
        {
            f = old.draft();
            d.removed.insert(i);
        }
    });
    if e.mysql() || e == Engine::PostgreSql {
        ui.add(
            TextEdit::singleline(&mut f.comment)
                .id_salt(("alter-comment", i))
                .desired_width(140.)
                .min_size(vec2(140., 26.)),
        );
    }
    if f.name != previous {
        for idx in d
            .indexes
            .iter_mut()
            .chain(d.index_edits.values_mut().flatten())
        {
            for col in &mut idx.columns {
                if col == &previous {
                    col.clone_from(&f.name);
                }
            }
        }
    }
    save_revision(d, i, f);
}
fn fields(ui: &mut Ui, e: Engine, d: &mut Design, existing: &[crate::model::Column], needle: &str) {
    let mut found = false;
    let mut remove = None;
    let mut swap = None;
    let n = existing.len();
    let ids = d.rows(n);
    egui::Grid::new("design-fields")
        .striped(true)
        .min_col_width(25.)
        .spacing([11., 6.])
        .show(ui, |ui| {
            for title in [
                "#",
                "顺序",
                "字段名",
                "类型",
                "长度 / 精度",
                "允许 NULL",
                "主键",
                "自增",
                "默认值",
                "操作",
            ] {
                ui.colored_label(MUTED, title);
            }
            if d.alter && (e.mysql() || e == Engine::PostgreSql) {
                ui.colored_label(MUTED, "注释");
            }
            ui.end_row();
            for (pos, &row) in ids.iter().enumerate() {
                let id = ui.make_persistent_id(("field-name", row));
                if let Some(c) = existing.get(row) {
                    if !name_matches(&c.name, needle) && !name_matches(d.name_at(row, c), needle) {
                        continue;
                    }
                } else if !name_matches(&d.fields[row - n].name, needle)
                    && !ui.memory(|m| m.has_focus(id))
                {
                    continue;
                }
                found = true;
                ui.colored_label(
                    if d.edits.contains_key(&row) || pos != row {
                        BLUE
                    } else {
                        MUTED
                    },
                    (pos + 1).to_string(),
                );
                ui.horizontal(|ui| {
                    let can_move = needle.is_empty()
                        && !d.removed.contains(&row)
                        && !(d.alter && e == Engine::PostgreSql);
                    for (label, tip, to) in [
                        ("↑", "上移", pos.checked_sub(1)),
                        ("↓", "下移", (pos + 1 < ids.len()).then_some(pos + 1)),
                    ] {
                        let response = ui.add_enabled(
                            can_move && to.is_some(),
                            Button::new(label).small().min_size(vec2(22., 22.)),
                        );
                        if response
                            .on_hover_text(if e == Engine::PostgreSql && d.alter {
                                "PostgreSQL 不支持直接调整已有字段的物理顺序"
                            } else if needle.is_empty() {
                                tip
                            } else {
                                "先清空字段搜索再调整顺序"
                            })
                            .clicked()
                            && let Some(to) = to
                        {
                            swap = Some((pos, to));
                        }
                    }
                });
                if let Some(c) = existing.get(row) {
                    existing_row(ui, e, d, row, c);
                    ui.end_row();
                    continue;
                }
                let i = row - n;
                let auto_pk = (e.mysql() || e == Engine::Sqlite) && !d.has_primary();
                let f = &mut d.fields[i];
                ui.add(
                    TextEdit::singleline(&mut f.name)
                        .id(id)
                        .hint_text("字段名")
                        .desired_width(182.)
                        .min_size(vec2(182., 28.)),
                );
                ComboBox::from_id_salt(("data-type", i))
                    .width(136.)
                    .selected_text(f.kind.label(e))
                    .show_ui(ui, |ui| {
                        for kind in Kind::ALL {
                            ui.selectable_value(&mut f.kind, kind, kind.label(e));
                        }
                    });
                match f.kind {
                    Kind::Text => {
                        ui.add(DragValue::new(&mut f.length).range(1..=4000));
                    }
                    Kind::Decimal => {
                        ui.horizontal(|ui| {
                            ui.add(DragValue::new(&mut f.precision).range(1..=38));
                            ui.add(DragValue::new(&mut f.scale).range(0..=f.precision.min(30)));
                        });
                    }
                    _ => {
                        ui.weak("—");
                    }
                }
                ui.add_enabled(!f.pk && !f.auto, Checkbox::without_text(&mut f.nullable));
                if !f.kind.indexable(e) {
                    f.pk = false;
                }
                let integer = matches!(f.kind, Kind::Int | Kind::BigInt);
                if !integer {
                    f.auto = false;
                }
                key_cells(
                    ui,
                    f.kind.indexable(e),
                    &mut f.pk,
                    &mut f.auto,
                    integer,
                    auto_pk,
                );
                if f.pk || f.auto {
                    f.nullable = false;
                }
                if f.auto {
                    f.default = DefaultValue::Absent;
                    ui.weak("—");
                } else {
                    default_cell(
                        ui,
                        ("add", i),
                        &mut f.default,
                        None,
                        f.nullable,
                        f.kind == Kind::DateTime || e == Engine::SqlServer && f.kind == Kind::Date,
                    );
                }
                if ui.button("移除草稿").clicked() {
                    remove = Some(i);
                }
                ui.end_row();
            }
        });
    if !found && !needle.is_empty() {
        ui.weak("没有匹配的字段");
    }
    if let Some(i) = remove {
        d.remove_field(n, i);
    }
    if let Some((a, b)) = swap {
        d.move_row(n, a, b);
    }
}
fn index_editor(
    ui: &mut Ui,
    idx: &mut Index,
    names: &[String],
    state: &str,
    locked: bool,
) -> (bool, bool) {
    let mut drop_key = false;
    let mut reset = false;
    ui.horizontal_wrapped(|ui| {
        ui.add_sized(
            [60., 25.],
            Label::new(RichText::new(state).color(if state == "待删除" {
                Color32::DARK_RED
            } else {
                BLUE
            })),
        );
        ui.add_enabled(
            !locked,
            TextEdit::singleline(&mut idx.name)
                .desired_width(196.)
                .hint_text("索引名"),
        );
        ui.add_enabled(!locked, Checkbox::new(&mut idx.unique, "唯一"));
        if state == "只读" {
            ui.weak("主键或特殊索引");
        } else {
            if !locked {
                ComboBox::from_id_salt("pick")
                    .selected_text("＋ 添加字段")
                    .show_ui(ui, |ui| {
                        for name in names {
                            if !name.is_empty()
                                && !idx.columns.contains(name)
                                && ui.button(name).clicked()
                            {
                                idx.columns.push(name.clone());
                                ui.close_menu();
                            }
                        }
                    });
            }
            if state == "待删除" || state == "已修改" {
                reset = ui
                    .button(if locked { "撤销删除" } else { "还原" })
                    .clicked();
            }
            if !locked {
                drop_key = ui
                    .button(
                        RichText::new(if state == "新增" {
                            "移除草稿"
                        } else {
                            "删除索引"
                        })
                        .color(Color32::DARK_RED),
                    )
                    .clicked();
            }
        }
    });
    let mut remove = None;
    let mut swap = None;
    ui.horizontal_wrapped(|ui| {
        ui.add_sized([60., 23.], Label::new(RichText::new("索引列").color(MUTED)));
        if idx.columns.is_empty() {
            ui.weak("请选择至少一个字段");
        }
        for (j, col) in idx.columns.iter().enumerate() {
            Frame::new()
                .fill(Color32::from_rgb(237, 244, 252))
                .corner_radius(4.)
                .inner_margin(4)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(format!("{}   {col}", j + 1));
                        if !locked {
                            if j > 0 && ui.small_button("←").on_hover_text("前移").clicked() {
                                swap = Some(j - 1);
                            }
                            if j + 1 < idx.columns.len()
                                && ui.small_button("→").on_hover_text("后移").clicked()
                            {
                                swap = Some(j);
                            }
                            if ui.small_button("×").on_hover_text("从索引移除").clicked() {
                                remove = Some(j);
                            }
                        }
                    });
                });
        }
    });
    if let Some(j) = remove {
        idx.columns.remove(j);
    }
    if let Some(j) = swap {
        idx.columns.swap(j, j + 1);
    }
    ui.separator();
    (drop_key, reset)
}

fn indexes(ui: &mut Ui, e: Engine, d: &mut Design, existing: &[crate::model::Column]) {
    if d.indexes.is_empty() && d.original_indexes.is_empty() {
        ui.weak("添加索引后，可以选择一个或多个字段。");
    }
    let names = existing
        .iter()
        .enumerate()
        .filter(|(i, _)| !d.removed.contains(i))
        .map(|(i, c)| d.name_at(i, c).to_owned())
        .chain(
            d.fields
                .iter()
                .filter(|f| f.kind.indexable(e))
                .map(|f| f.name.clone()),
        )
        .collect::<Vec<_>>();
    for (i, stored) in d.original_indexes.iter().enumerate() {
        let mut baseline = stored.key.clone();
        for name in &mut baseline.columns {
            if let Some((j, c)) = existing.iter().enumerate().find(|(_, c)| &c.name == name) {
                *name = d.name_at(j, c).to_owned();
            }
        }
        let (state, mut idx) = match d.index_edits.get(&i) {
            Some(None) => ("待删除", baseline.clone()),
            Some(Some(idx)) => ("已修改", idx.clone()),
            None => (
                if stored.locked { "只读" } else { "已有" },
                baseline.clone(),
            ),
        };
        let locked = stored.locked || state == "待删除";
        let (drop_key, reset) = ui
            .push_id(("stored", i), |ui| {
                index_editor(ui, &mut idx, &names, state, locked)
            })
            .inner;
        if drop_key {
            d.index_edits.insert(i, None);
        } else if reset || (!locked && idx == baseline) {
            d.index_edits.remove(&i);
        } else if !locked {
            d.index_edits.insert(i, Some(idx));
        }
    }
    let mut remove = None;
    for (i, idx) in d.indexes.iter_mut().enumerate() {
        if ui
            .push_id(("new", i), |ui| {
                index_editor(ui, idx, &names, "新增", false)
            })
            .inner
            .0
        {
            remove = Some(i);
        }
    }
    if let Some(i) = remove {
        d.indexes.remove(i);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn field_search_is_local_and_preserves_sql_and_original_positions() {
        let ctx = Context::default();
        let mut worker = Worker::default();
        let mut tab = Tab::default();
        let mut d = Design::new(
            &tab.p,
            Some(Table {
                schema: "sales".into(),
                name: "orders".into(),
                view: false,
            }),
        );
        for name in ["order_id", "customer_id", "status"] {
            tab.columns.push(crate::model::Column {
                comment: None,
                name: name.into(),
                kind: "INT".into(),
                nullable: false,
                base: true,
                editable: true,
                pk: false,
                managed: false,
            });
        }
        d.fields.push(Field {
            name: "customer_name".into(),
            ..Default::default()
        });
        d.fields.push(Field {
            name: "created_at".into(),
            ..Default::default()
        });
        let sql = d.sql(tab.p.engine, &tab.columns).unwrap();
        tab.design = Some(d);
        let mut frame = |events| {
            let out = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1100., 700.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        tab.design_ui(ui, &mut worker, true);
                    });
                },
            );
            out.shapes
                .into_iter()
                .filter_map(|s| match s.shape {
                    epaint::Shape::Text(t) if t.pos.y < 340. => Some(t.galley.text().to_owned()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        frame(vec![]);
        frame(vec![Event::Key {
            key: Key::F,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::COMMAND,
        }]);
        frame(vec![Event::Text("CuStOmEr".into())]);
        let shown = frame(vec![]);
        for label in ["customer_id", "customer_name", "2", "4"] {
            assert!(shown.iter().any(|s| s == label), "{shown:?}");
        }
        assert!(
            !shown
                .iter()
                .any(|s| matches!(s.as_str(), "order_id" | "status" | "created_at")),
            "{shown:?}"
        );
        frame(vec![Event::Text("_missing".into())]);
        assert!(frame(vec![]).iter().any(|s| s == "没有匹配的字段"));
        frame(vec![Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }]);
        assert!(frame(vec![]).iter().any(|s| s == "order_id"));
        assert!(!tab.dirty);
        assert_eq!(
            sql,
            tab.design.unwrap().sql(tab.p.engine, &tab.columns).unwrap()
        );
        assert_eq!(worker.pending, 0);
    }
}

#[cfg(test)]
mod editing_tests {
    use super::*;
    #[test]
    fn edit_existing_length_review_cancel_and_revert_without_sending_sql() {
        check_designer("InnoDB");
    }
    #[test]
    fn mysql_nontransactional_table_keeps_designer_controls() {
        check_designer("MyISAM");
    }
    fn check_designer(storage: &str) {
        let p = Profile {
            name: "dev".into(),
            database: "shop".into(),
            ..Default::default()
        };
        let t = Table {
            schema: "shop".into(),
            name: "orders".into(),
            view: false,
        };
        let c = crate::model::Column {
            comment: None,
            name: "label".into(),
            kind: "varchar".into(),
            pk: false,
            nullable: true,
            managed: false,
            editable: false,
            base: storage == "InnoDB",
        };
        let mut original = design::Definition::new(c.clone());
        original.mysql_engine = Some(storage.into());
        original.size = "128".into();
        let mut d = Design::new(&p, Some(t));
        let primary = crate::model::Column {
            comment: None,
            name: "id".into(),
            kind: "int".into(),
            pk: true,
            nullable: false,
            ..c.clone()
        };
        let mut key_def = design::Definition::new(primary.clone());
        key_def.mysql_engine = Some(storage.into());
        d.original = vec![original, key_def].into();
        d.original_indexes = vec![design::StoredIndex {
            primary: None,
            key: Index {
                name: "ix_id".into(),
                unique: false,
                columns: vec!["id".into()],
            },
            locked: false,
        }]
        .into();
        let ctx = Context::default();
        let mut worker = Worker::default();
        let mut tab = Tab {
            p,
            design: Some(d),
            columns: vec![c, primary],
            ..Default::default()
        };
        let mut frame = |tab: &mut Tab, events: Vec<Event>| {
            let output = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1050., 700.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        tab.design_ui(ui, &mut worker, tab.dialog.is_none());
                    });
                    tab.dialog_ui(ctx, &mut worker);
                },
            );
            output
                .shapes
                .into_iter()
                .filter_map(|s| match s.shape {
                    epaint::Shape::Text(t) => {
                        Some((t.galley.text().to_owned(), t.pos + t.galley.size() * 0.5))
                    }
                    _ => None,
                })
                .collect::<std::collections::HashMap<_, _>>()
        };
        let mut click = |tab: &mut Tab, label: &str| {
            frame(tab, vec![]);
            let labels = frame(tab, vec![]);
            let pos = if let Some((heading, row)) = label.split_once('@') {
                pos2(labels[heading].x - 5., labels[row].y)
            } else {
                labels[label]
            };
            frame(tab, vec![Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                frame(
                    tab,
                    vec![Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    }],
                );
            }
        };
        click(&mut tab, "主键@label");
        assert!(tab.design.as_ref().unwrap().edits[&0].pk);
        assert!(!tab.design.as_ref().unwrap().edits[&0].nullable);
        click(&mut tab, "主键@label");
        assert!(!tab.dirty, "临时勾选主键不应永久改变可空性");
        click(&mut tab, "自增@id");
        assert!(tab.design.as_ref().unwrap().edits[&1].auto);
        click(&mut tab, "自增@id");
        assert!(!tab.dirty);
        click(&mut tab, "主键@id");
        assert!(!tab.design.as_ref().unwrap().edits[&1].pk);
        click(&mut tab, "主键@id");
        assert!(!tab.dirty);
        click(&mut tab, "↑");
        assert_eq!(tab.design.as_ref().unwrap().order, vec![1, 0]);
        click(&mut tab, "恢复原顺序");
        assert!(!tab.dirty);
        click(&mut tab, "删除");
        assert!(tab.design.as_ref().unwrap().removed.contains(&0) && tab.dirty);
        click(&mut tab, "应用修改…");
        assert!(
            matches!(&tab.dialog,Some(Dialog::ApplyDesign(s,false)) if s.contains("DROP COLUMN"))
        );
        click(&mut tab, "确认执行");
        assert!(!tab.updating);
        click(&mut tab, "我确认永久删除以上 1 个字段及其数据");
        assert!(matches!(&tab.dialog, Some(Dialog::ApplyDesign(_, true))));
        click(&mut tab, "取消");
        assert!(tab.dialog.is_none());
        click(&mut tab, "撤销删除");
        assert!(!tab.dirty);
        click(&mut tab, "索引  1");
        click(&mut tab, "删除索引");
        assert!(tab.design.as_ref().unwrap().index_edits.get(&0) == Some(&None) && tab.dirty);
        click(&mut tab, "撤销删除");
        assert!(!tab.dirty);
        click(&mut tab, "字段  2");
        click(&mut tab, "128");
        let key = |key, modifiers| Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        frame(
            &mut tab,
            vec![key(Key::A, Modifiers::COMMAND), Event::Text("256".into())],
        );
        assert!(tab.dirty);
        frame(&mut tab, vec![key(Key::S, Modifiers::COMMAND)]);
        assert!(matches!(&tab.dialog,Some(Dialog::ApplyDesign(s,_)) if s.contains("VARCHAR(256)")));
        frame(&mut tab, vec![]);
        frame(&mut tab, vec![key(Key::Escape, Modifiers::NONE)]);
        assert!(tab.dialog.is_none() && tab.dirty);
        let pos = frame(&mut tab, vec![])["还原"];
        frame(&mut tab, vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            frame(
                &mut tab,
                vec![Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                }],
            );
        }
        assert!(!tab.dirty && tab.design.unwrap().edits.is_empty());
        assert_eq!(worker.pending, 0);
    }
}
