use super::icons::{Icon, draw, tool};
use super::*;
const BORDER: Color32 = Color32::from_rgb(218, 226, 236);
const CHROME: Color32 = Color32::from_rgb(244, 247, 251);
const HIGHLIGHT: Color32 = Color32::from_rgb(224, 239, 255);

fn engines(ui: &mut Ui, a: &mut Option<Action>) {
    ui.set_min_width(155.);
    for e in Engine::ALL {
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(19.), Sense::hover());
            draw(ui.painter(), r.center(), 17., Icon::Database(e));
            if ui.button(engine(e)).clicked() {
                *a = Some(Action::New(e));
                ui.close_menu();
            }
        });
    }
}
impl App {
    fn show_data(&mut self, view: bool) {
        self.objects = true;
        self.browser.view = view;
    }
    pub(super) fn toolbar(&mut self, ctx: &Context, a: &mut Option<Action>) {
        TopBottomPanel::top("menu")
            .frame(
                Frame::new()
                    .fill(Color32::WHITE)
                    .inner_margin(Margin::symmetric(12, 3)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    logo(ui, 21., BLUE);
                    ui.label(RichText::new("QueryDesk").size(16.).strong().color(INK));
                    ui.add_space(6.);
                    ui.separator();
                    menu::bar(ui, |ui| {
                        ui.menu_button("文件", |ui| {
                            ui.menu_button("新建连接", |ui| engines(ui, a));
                            if ui.button("新建查询       Ctrl+Q").clicked() {
                                *a = Some(Action::Query(None));
                                ui.close_menu();
                            }
                            ui.separator();
                            if ui.button("退出").clicked() {
                                ctx.send_viewport_cmd(ViewportCommand::Close);
                                ui.close_menu();
                            }
                        });
                        ui.menu_button("连接", |ui| {
                            if ui.button("新建分组").clicked() {
                                *a = Some(Action::Group(None, false));
                                ui.close_menu();
                            }
                            if let Some(Node::Server(s)) = &self.browser.selected
                                && let Some(i) = self.items.iter().position(|p| p.name == *s)
                            {
                                if ui.button("编辑连接").clicked() {
                                    *a = Some(Action::Edit(i));
                                    ui.close_menu();
                                }
                                if self.browser.sessions.contains_key(s)
                                    && ui.button("关闭连接").clicked()
                                {
                                    *a = Some(Action::Disconnect(s.clone()));
                                    ui.close_menu();
                                }
                            }
                        });
                        ui.menu_button("查看", |ui| {
                            if ui.button("对象 / 上次标签      F8").clicked() {
                                self.objects = !self.objects;
                                ui.close_menu();
                            }
                            ui.checkbox(&mut self.details, "显示详情栏");
                        });
                        ui.menu_button("帮助", |ui| {
                            ui.strong(concat!("QueryDesk  ", env!("CARGO_PKG_VERSION")));
                            for text in [
                                "Ctrl+Q    新建查询",
                                "Ctrl+R    运行所选或全部",
                                "Ctrl+Shift+R    运行当前语句",
                                "Ctrl+Space    SQL 补全",
                                "Ctrl+Tab    切换标签",
                                "Ctrl+W    关闭标签",
                                "F5    刷新",
                                "F8    对象与上次标签",
                            ] {
                                ui.label(text);
                            }
                        });
                    });
                });
            });
        let home = self.objects || self.tabs.is_empty();
        let connected = self.browser.connected();
        let db = self.browser.has_object_list();
        TopBottomPanel::top("toolbar")
            .frame(
                Frame::new()
                    .fill(CHROME)
                    .inner_margin(Margin::symmetric(9, 4)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.;
                    let new = tool(ui, Icon::Connect, "新建连接", false, true);
                    let id = new.id.with("engines");
                    if new.clicked() {
                        ui.memory_mut(|m| m.toggle_popup(id));
                    }
                    popup_below_widget(ui, id, &new, PopupCloseBehavior::CloseOnClick, |ui| {
                        engines(ui, a)
                    });
                    if tool(ui, Icon::Query, "新建查询", false, true)
                        .on_hover_text("Ctrl+Q")
                        .clicked()
                    {
                        *a = Some(Action::Query(None));
                    }
                    ui.separator();
                    if tool(ui, Icon::Table, "表", home && db && !self.browser.view, db).clicked()
                    {
                        self.show_data(false);
                    }
                    if tool(ui, Icon::View, "视图", home && db && self.browser.view, db).clicked()
                    {
                        self.show_data(true);
                    }
                    ui.separator();
                    if tool(ui, Icon::Group, "新建分组", false, true).clicked() {
                        *a = Some(Action::Group(None, false));
                    }
                    if tool(ui, Icon::Refresh, "刷新对象", false, connected).clicked() {
                        *a = Some(Action::Refresh);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if tool(
                            ui,
                            Icon::Details,
                            "详情",
                            self.details && home && db,
                            home && db,
                        )
                        .clicked()
                        {
                            self.details = !self.details;
                        }
                        if self.w.pending > 0 {
                            ui.spinner();
                            ui.weak(format!("{} 项任务", self.w.pending));
                        }
                    });
                });
            });
    }
}

fn row(
    ui: &mut Ui,
    key: Id,
    icon: Option<Icon>,
    fields: [&str; 5],
    selected: bool,
    odd: bool,
) -> egui::Response {
    let header = icon.is_none();
    let w = ui.available_width();
    let (_, rect) = ui.allocate_space(vec2(w, 31.));
    let r = ui.interact(
        rect,
        key,
        if header {
            Sense::hover()
        } else {
            Sense::click()
        },
    );
    let p = ui.painter();
    let color = if header {
        Color32::from_rgb(235, 240, 246)
    } else if selected {
        HIGHLIGHT
    } else if r.hovered() {
        PALE
    } else if odd {
        Color32::from_rgb(248, 250, 253)
    } else {
        Color32::WHITE
    };
    p.rect_filled(rect, 0., color);
    if selected {
        p.rect_filled(
            Rect::from_min_size(rect.min, vec2(3., rect.height())),
            0.,
            BLUE,
        );
    }
    if let Some(icon) = icon {
        draw(p, rect.left_center() + vec2(17., 0.), 17., icon);
    }
    // On narrow lists preserve the two most useful columns.
    let offsets = if w >= 560. {
        [0., 0.32, 0.48, 0.58, 0.70, 1.]
    } else if w >= 400. {
        [0., 0.42, 0.63, 0.63, 0.63, 1.]
    } else {
        [0., 0.53, 0.53, 0.53, 0.53, 1.]
    };
    let mut tooltip = None;
    for (i, field) in fields.into_iter().enumerate() {
        let start = rect.left() + offsets[i] * w;
        let end = rect.left() + offsets[i + 1] * w;
        if end - start < 12. {
            continue;
        }
        let clip = Rect::from_min_max(pos2(start, rect.top()), pos2(end - 5., rect.bottom()));
        let x = start + if i == 0 && !header { 32. } else { 10. };
        let fg = if header {
            MUTED
        } else if i == 0 {
            if selected { BLUE } else { INK }
        } else {
            MUTED
        };
        let font = FontId::proportional(if header { 13. } else { 14. });
        let mut job =
            text::LayoutJob::simple_singleline(field.replace(['\n', '\r'], " "), font, fg);
        job.wrap = text::TextWrapping::truncate_at_width((clip.right() - x).max(0.));
        let galley = p.layout_job(job);
        if !header
            && (galley.elided || field.contains(['\n', '\r']))
            && ui.rect_contains_pointer(clip)
        {
            tooltip = Some(field);
        }
        let pos = pos2(x, rect.center().y - galley.size().y * 0.5);
        p.with_clip_rect(clip).galley(pos, galley, fg);
        if header && i > 0 {
            p.vline(start, rect.y_range().shrink(7.), Stroke::new(1., BORDER));
        }
    }
    p.hline(rect.x_range(), rect.bottom(), Stroke::new(0.6, BORDER));
    if let Some(text) = tooltip {
        r.on_hover_text(text)
    } else {
        r
    }
}
fn info(ui: &mut Ui, name: &str, value: &str) {
    ui.label(RichText::new(name).size(12.5).color(MUTED));
    ui.add(
        Label::new(if value.is_empty() { "—" } else { value })
            .wrap()
            .selectable(true),
    );
    ui.add_space(3.);
}
impl App {
    fn inspector(&self, ui: &mut Ui, a: &mut Option<Action>) {
        let b = &self.browser;
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(17.), Sense::hover());
            draw(ui.painter(), r.center(), 17., Icon::Details);
            ui.strong("对象详情");
        });
        ui.separator();
        ScrollArea::vertical()
            .id_salt(("properties", &b.selected))
            .show(ui, |ui| {
                if let Some(Node::Table(name, db, t)) = &b.selected
                    && name == &b.p.name
                    && db == &b.p.database
                    && t.view == b.view
                {
                    let count = b.selection.count(name, db);
                    if count > 1 {
                        ui.label(
                            RichText::new(format!("已选 {count} 张表"))
                                .size(17.)
                                .color(BLUE)
                                .strong(),
                        );
                        info(ui, "数据库", db);
                        if b.p.engine.supports_design_and_copy()
                            && primary(ui, "复制所选表").clicked()
                        {
                            *a = Some(Action::CopyTable(Node::Table(
                                name.clone(),
                                db.clone(),
                                t.clone(),
                            )));
                        }
                        ui.separator();
                        ui.weak("Ctrl 加选或取消，Shift 连选，Ctrl+A 全选筛选结果。");
                        return;
                    }
                    ui.label(RichText::new(&t.name).strong().size(16.));
                    ui.weak(if t.schema.is_empty() || &t.schema == db {
                        db.clone()
                    } else {
                        format!("{db} / {}", t.schema)
                    });
                    ui.add_space(3.);
                    ui.horizontal_wrapped(|ui| {
                        if b.p.engine.supports_design_and_copy()
                            && !t.view
                            && ui.button("设计表…").clicked()
                        {
                            *a = Some(Action::Design(Some(t.clone())));
                        }
                        if ui.button("打开数据").clicked() {
                            *a = Some(Action::Open(t.clone()));
                        }
                        if ui.button("新建查询").clicked() {
                            *a = Some(Action::Query(Some(t.clone())));
                        }
                    });
                    ui.separator();
                    if let Some(cols) = b
                        .sessions
                        .get(name)
                        .and_then(|s| s.columns.get(&(db.clone(), t.clone())))
                    {
                        ui.strong(format!("字段  ({})", cols.len()));
                        let id = ui.make_persistent_id(("inspector-filter", name, db, t));
                        let mut query = ui
                            .data_mut(|d| d.get_temp::<String>(id))
                            .unwrap_or_default();
                        if name_search(ui, &mut query, "搜索字段名", ui.available_width(), false)
                        {
                            ui.data_mut(|d| d.insert_temp(id, query.clone()));
                        }
                        let needle = query.trim().to_lowercase();
                        let mut found = false;
                        for col in cols.iter().filter(|c| name_matches(&c.name, &needle)) {
                            if found {
                                ui.separator();
                            }
                            found = true;
                            ui.label(format!(
                                "{}{}   {}",
                                if col.pk { "◆ " } else { "" },
                                col.name,
                                col.kind
                            ));
                            if let Some(comment) = col
                                .comment
                                .as_deref()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                            {
                                ui.add(
                                    Label::new(RichText::new(comment).size(12.5).color(MUTED))
                                        .wrap()
                                        .selectable(true),
                                );
                            }
                        }
                        if !found && !needle.is_empty() {
                            ui.weak("没有匹配的字段");
                        }
                    } else if b.inspection_loading() {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.weak("正在读取字段…");
                        });
                    } else if ui.button("重新加载").clicked() {
                        *a = Some(Action::Tree(
                            Node::Table(name.clone(), db.clone(), t.clone()),
                            Intent::Refresh,
                        ));
                    }
                    return;
                }
                let p = &b.p;
                ui.label(RichText::new(&p.name).strong().size(16.));
                info(ui, "数据库类型", engine(p.engine));
                if p.engine == Engine::Sqlite {
                    info(ui, "数据库文件", &p.host);
                } else {
                    info(ui, "主机与端口", &p.address());
                    info(ui, "用户名", &p.user);
                }
                info(ui, "数据库", &p.database);
                let group = self.groups.group(&p.name);
                info(ui, "连接分组", Groups::label(&group));
            });
    }
    pub(super) fn home(&mut self, ui: &mut Ui, a: &mut Option<Action>, keys: bool) {
        let has_list = self.browser.has_object_list();
        let show_details = has_list && self.details && ui.available_width() >= 695.;
        self.browser
            .prepare_inspection(show_details, &mut self.w, ui.ctx());
        if !has_list {
            return;
        }
        if show_details {
            SidePanel::right("inspector")
                .default_width(260.)
                .width_range(190.0..=400.0)
                .frame(Frame::new().fill(CHROME).inner_margin(12))
                .show_inside(ui, |ui| self.inspector(ui, a));
        }
        ui.add_space(4.);
        let b = &mut self.browser;
        ui.horizontal(|ui| {
            ui.strong(&b.p.name);
            ui.weak(" / ");
            ui.colored_label(BLUE, &b.p.database);
            if b.busy() {
                ui.spinner();
            }
        });
        let mut matches = Vec::new();
        ui.horizontal_wrapped(|ui| {
            let focus = keys && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::F));
            if name_search(ui, &mut b.filter, "搜索表名或视图", 218., focus) {
                b.table_filter_changed();
            }
            let needle = b.filter.trim().to_lowercase();
            let mut totals = [0usize; 2];
            let mut hits = [0usize; 2];
            for (i, t) in b.tables().iter().enumerate() {
                let kind = usize::from(t.view);
                totals[kind] += 1;
                if needle.is_empty() || name_matches(&tree::table_label(b.p.engine, t), &needle) {
                    hits[kind] += 1;
                    matches.push(i);
                }
            }
            for (v, label) in [(false, "表"), (true, "视图")] {
                let k = usize::from(v);
                let count = if needle.is_empty() {
                    totals[k].to_string()
                } else {
                    format!("{}/{}", hits[k], totals[k])
                };
                if ui
                    .selectable_value(&mut b.view, v, format!("{label}  {count}"))
                    .changed()
                {
                    b.clear_tables();
                }
            }
            ui.separator();
            if b.p.engine.supports_design_and_copy() && primary(ui, "＋ 新建表").clicked() {
                *a = Some(Action::Design(None));
            }
            if b.p.engine.supports_design_and_copy()
                && !b.view
                && b.copied.is_some()
                && ui.button("粘贴表…").clicked()
            {
                *a = Some(Action::PasteTable(Node::Database(
                    b.p.name.clone(),
                    b.p.database.clone(),
                )));
            }
            if let Some(Node::Table(name, db, t)) = &b.selected
                && name == &b.p.name
                && db == &b.p.database
                && b.p.engine.supports_design_and_copy()
                && !t.view
                && !b.view
            {
                let count = b.selection.count(name, db).max(1);
                if ui
                    .button(format!("复制 {count} 张表"))
                    .on_hover_text("Ctrl+C 复制所选表")
                    .clicked()
                {
                    *a = Some(Action::CopyTable(Node::Table(
                        name.clone(),
                        db.clone(),
                        t.clone(),
                    )));
                }
                if count == 1 && ui.button("设计表").clicked() {
                    *a = Some(Action::Design(Some(t.clone())));
                }
            } else {
                ui.weak("双击打开数据");
            }
        });
        let mut scroll = ScrollArea::vertical().id_salt((&b.p.name, &b.p.database, b.view));
        if std::mem::take(&mut b.reset_list_scroll) {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        ui.spacing_mut().item_spacing.y = 0.;
        row(
            ui,
            ui.id().with("table-head"),
            None,
            ["对象名称", "架构", "类型", "字段数", "注释"],
            false,
            false,
        );
        let list = &b.sessions[&b.p.name].tables[&b.p.database];
        let tables = list.as_slice();
        matches.retain(|&i| tables[i].view == b.view);
        if matches.is_empty() {
            ui.weak("没有匹配的对象");
        }
        scroll.show_rows(ui, 31., matches.len(), |ui, range| {
            for i in range {
                let t = &tables[matches[i]];
                let n = Node::Table(b.p.name.clone(), b.p.database.clone(), t.clone());
                let count = b.sessions[&b.p.name]
                    .columns
                    .get(&(b.p.database.clone(), t.clone()))
                    .map_or("—".into(), |v| v.len().to_string());
                let r = row(
                    ui,
                    ui.id().with(&n),
                    Some(if t.view { Icon::View } else { Icon::Table }),
                    [
                        &t.name,
                        &t.schema,
                        if t.view { "视图" } else { "表" },
                        &count,
                        list.comment(matches[i]),
                    ],
                    b.highlighted(&n),
                    i % 2 == 1,
                );
                if r.clicked() {
                    *a = Some(Action::Tree(n, Intent::Select));
                }
                b.table_row(ui, t, r, a);
            }
        });
    }
}
