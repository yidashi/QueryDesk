mod details;
mod selection;
use super::*;
use selection::Block;
pub(super) use selection::View;
const RH: f32 = 27.;
const CW: f32 = 158.;
const NUM: f32 = 62.;

impl Tab {
    pub(super) fn filter_rows(&mut self) {
        self.clear_selection();
        self.reset_scroll = true;
        let needle = self.filter.as_deref().unwrap_or_default().to_lowercase();
        self.matches.clear();
        if let Some(g) = &self.grid {
            self.matches.extend(
                g.rows
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| {
                        needle.is_empty()
                            || r.iter().any(|c| {
                                c.value
                                    .as_deref()
                                    .unwrap_or("NULL")
                                    .to_lowercase()
                                    .contains(&needle)
                            })
                    })
                    .map(|(i, _)| i),
            );
        }
    }
    pub(super) fn sheet(&mut self, ui: &mut Ui, w: &mut Worker, keys: bool, find: bool) {
        if find {
            self.filter.get_or_insert_default();
        }
        if !self.results.is_empty() {
            let mut index = self.result_index;
            ScrollArea::horizontal()
                .id_salt("result-tabs")
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        for (i, grid) in self.results.iter().enumerate() {
                            ui.selectable_value(
                                &mut index,
                                i,
                                format!(
                                    "结果 {}   {} 行{}",
                                    i + 1,
                                    grid.rows.len(),
                                    if grid.more { " · 已截断" } else { "" }
                                ),
                            );
                        }
                    });
                });
            if index != self.result_index {
                self.switch_result(index);
            }
        }
        let mut changed = false;
        if self.filter.is_some() {
            ui.horizontal(|ui| {
                ui.label("当前页查找");
                let r = ui.text_edit_singleline(self.filter.as_mut().unwrap());
                if find {
                    r.request_focus();
                }
                changed = r.changed();
                ui.weak(format!("匹配 {} 行", self.matches.len()));
                if ui.button("关闭").clicked()
                    || keys
                        && (r.has_focus() || r.lost_focus() || self.selected.is_none())
                        && ui.input(|i| i.key_pressed(Key::Escape))
                {
                    self.filter = None;
                    changed = true;
                }
            });
        }
        if changed {
            self.filter_rows();
        }
        let table = self.table.is_some();
        let busy = self.waiting.is_some();
        let mut details = None;
        let selected = self.selected;
        let caption = self.block().map(|b| b.caption());
        let mut tools = |ui: &mut Ui| {
            let r = ui
                .add_enabled(!busy && selected.is_some(), Button::new("记录详情"))
                .on_hover_text("双击行号可直接打开");
            if r.clicked() {
                details = selected.map(|p| p.0);
            }
            if let Some(caption) = &caption {
                ui.add(Label::new(RichText::new(caption).color(BLUE)).extend());
            }
        };
        if table {
            TopBottomPanel::bottom(ui.id().with("pages")).show_inside(ui, |ui| {
                ui.horizontal(|ui| {
                    let prev = !busy && self.page > 0;
                    let next = !busy && self.grid.as_ref().is_some_and(|g| g.more);
                    if ui.add_enabled(prev, Button::new("首页")).clicked() {
                        self.load_page(0, w, ui.ctx());
                    }
                    if ui.add_enabled(prev, Button::new("上一页")).clicked() {
                        self.load_page(self.page - 1, w, ui.ctx());
                    }
                    ui.label(format!("第 {} 页", self.page + 1));
                    if ui.add_enabled(next, Button::new("下一页")).clicked() {
                        self.load_page(self.page + 1, w, ui.ctx());
                    }
                    if ui.available_width() > 430. {
                        ui.weak(format!("每页 {PAGE_SIZE} 行"));
                    }
                    ui.separator();
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        tools(ui);
                        ui.add(Label::new(&self.status).truncate())
                            .on_hover_text(&self.status);
                    });
                });
            });
        } else {
            ui.horizontal(|ui| {
                ui.strong("结果");
                ui.separator();
                ui.label(&self.status);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    tools(ui);
                    ui.add(
                        Label::new(
                            RichText::new("只读预览    每组最多 1000 行，共 8 MiB").color(MUTED),
                        )
                        .truncate(),
                    );
                });
            });
        }
        let Some(g) = self.grid.clone().filter(|g| !g.headers.is_empty()) else {
            if busy {
                ui.spinner();
            }
            return;
        };
        let count = g.headers.len();
        let mut inspect =
            if keys && !ui.ctx().wants_keyboard_input() && !ui.memory(|m| m.any_popup_open()) {
                self.grid_keys(ui, count, busy)
            } else {
                None
            };
        let mut sort = None;
        let mut delete = None;
        let mut match_value = None;
        let mut edges = Vec::with_capacity(count + 1);
        edges.push(NUM);
        for j in 0..count {
            let width = self
                .view
                .widths
                .get(&(self.result_index, j))
                .copied()
                .unwrap_or(CW);
            edges.push(edges[j] + width);
        }
        let (shift, toggle) = ui.input(|i| (i.modifiers.shift, i.modifiers.command));
        let mut reveal = None;
        let size = vec2(edges[count], RH * (self.matches.len() + 1) as f32);
        // ScrollArea handles the thumb and wheel after its content closure.
        // Measure first, then paint once with the updated offset for this frame.
        let output = self.scroll_sheet(ui, size);
        {
            let viewport = output.inner_rect;
            let ui = &mut ui.new_child(UiBuilder::new().id_salt("cells").max_rect(viewport));
            ui.shrink_clip_rect(viewport);
            let v = Rect::from_min_size(output.state.offset.to_pos2(), viewport.size());
            let origin = viewport.min - output.state.offset;
            let top = viewport.top();
            let left = viewport.left();
            let start = edges
                .partition_point(|x| *x <= v.left() + NUM)
                .saturating_sub(1);
            let end = edges.partition_point(|x| *x < v.right()).min(count);
            let cols = start..end;
            let rows =
                (v.top() / RH) as usize..self.matches.len().min((v.bottom() / RH).ceil() as usize);
            let cell_rect = |c: usize, y: f32| {
                Rect::from_min_size(
                    pos2(origin.x + edges[c], y),
                    vec2(edges[c + 1] - edges[c], RH),
                )
            };
            let number = |y| Rect::from_min_size(pos2(left, y), vec2(NUM, RH));
            let header = Color32::from_rgb(238, 243, 249);
            let tint = Color32::from_rgb(220, 236, 253);
            let mut clip = ui.clip_rect();
            clip.min = clip.min.max(pos2(left + NUM, top + RH));
            let mut gutter = ui.clip_rect();
            gutter.min.y = clip.top();
            let mut heads = ui.clip_rect();
            heads.min.x = clip.left();
            let mut block = self.block();
            let pointer = ui.input(|i| i.pointer.interact_pos());
            if let (Some(entire), Some(p)) = (self.view.drag_rows, pointer)
                && !self.matches.is_empty()
            {
                let n = ((((p.y - origin.y) / RH) as usize).saturating_sub(1))
                    .min(self.matches.len() - 1);
                let j = edges
                    .partition_point(|x| *x <= p.x - origin.x)
                    .saturating_sub(1)
                    .min(count - 1);
                if entire {
                    self.select_rows(self.matches[n], count - 1, true);
                } else {
                    self.pick((self.matches[n], j), true);
                }
                block = self.block();
            }
            if !ui.input(|i| i.pointer.primary_down()) {
                self.view.drag_rows = None;
            }
            // Keep row numbers, cells and headers in separate contiguous batches.
            let numbers = ui.painter().with_clip_rect(gutter);
            let cells = ui.painter().with_clip_rect(clip);
            let headings = ui.painter().with_clip_rect(heads);
            for n in rows.clone() {
                let i = self.matches[n];
                let y = origin.y + (n + 1) as f32 * RH;
                let index = number(y);
                let label = ui
                    .interact(
                        index.intersect(gutter),
                        ui.id().with(("row", i)),
                        Sense::click_and_drag(),
                    )
                    .on_hover_cursor(CursorIcon::PointingHand);
                let drag = label.drag_started_by(PointerButton::Primary);
                let same_row = self.single_row() == Some(i);
                if label.clicked()
                    || drag
                    || label.secondary_clicked()
                        && !block.as_ref().is_some_and(|b| b.contains_row(n))
                {
                    if label.clicked() && toggle && !shift {
                        self.toggle_row(n, count - 1);
                    } else {
                        self.select_rows(i, count - 1, shift && !label.secondary_clicked());
                    }
                    block = self.block();
                    if drag {
                        self.view.drag_rows = Some(true);
                    }
                    label.surrender_focus();
                }
                if label.double_clicked() && same_row && !busy && !shift && !toggle {
                    details = Some(i);
                }
                if table {
                    label.context_menu(|ui| {
                        if ui.button("复制此行").clicked() {
                            ui.ctx()
                                .copy_text(Block::row(n, count).text(&g, &self.matches, false));
                            ui.close_menu();
                        }
                        self.row_sql_menu(ui, block.as_ref(), n);
                    });
                }
                let row_selected = block.as_ref().is_some_and(|b| b.contains_row(n));
                draw(
                    &numbers,
                    index,
                    (self.page * PAGE_SIZE + i + 1).to_string(),
                    if row_selected { tint } else { header },
                    if row_selected { BLUE } else { MUTED },
                );
            }
            for n in rows.clone() {
                let i = self.matches[n];
                let y = origin.y + (n + 1) as f32 * RH;
                for j in cols.clone() {
                    let cell = &g.rows[i][j];
                    let value = cell.value.as_deref().unwrap_or("NULL");
                    let rect = cell_rect(j, y);
                    let r = ui.interact(
                        rect.intersect(clip),
                        ui.id().with(("cell", i, j)),
                        Sense::click_and_drag(),
                    );
                    let drag = r.drag_started_by(PointerButton::Primary);
                    let same_cell = self.selected == Some((i, j));
                    if r.clicked()
                        || drag
                        || r.secondary_clicked()
                            && !block.as_ref().is_some_and(|b| b.contains(n, j))
                    {
                        self.pick((i, j), shift && !r.secondary_clicked());
                        block = self.block();
                        if drag {
                            self.view.drag_rows = Some(false);
                        }
                        r.surrender_focus();
                    }
                    if !busy && !shift && same_cell && r.double_clicked() {
                        inspect = Some((i, j));
                    }
                    r.context_menu(|ui| {
                        if let Some(b) = &block {
                            for (title, with_header) in [
                                ("复制    Ctrl+C", false),
                                ("复制并包含列名    Ctrl+Shift+C", true),
                            ] {
                                if ui.button(title).clicked() {
                                    ui.ctx().copy_text(b.text(&g, &self.matches, with_header));
                                    ui.close_menu();
                                }
                            }
                        }
                        if ui.button("复制此行").clicked() {
                            ui.ctx()
                                .copy_text(Block::row(n, count).text(&g, &self.matches, false));
                            ui.close_menu();
                        }
                        self.row_sql_menu(ui, block.as_ref(), n);
                        if ui.button("复制列名").clicked() {
                            ui.ctx().copy_text(g.headers[j].clone());
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.add_enabled(!busy, Button::new("记录详情…")).clicked() {
                            details = Some(i);
                            ui.close_menu();
                        }
                        if ui
                            .add_enabled(!busy, Button::new("查看 / 编辑单元格…"))
                            .clicked()
                        {
                            inspect = Some((i, j));
                            ui.close_menu();
                        }
                        if table && !busy && !cell.truncated && ui.button("按此值筛选").clicked()
                        {
                            match_value = Some(Rule {
                                column: g.headers[j].clone(),
                                op: if cell.value.is_none() {
                                    Op::Null
                                } else {
                                    Op::Eq
                                },
                                value: cell.value.clone().unwrap_or_default(),
                            });
                            ui.close_menu();
                        }
                        if table && !busy && self.columns.iter().any(|c| c.pk && c.base) {
                            ui.separator();
                            if ui
                                .add_enabled(
                                    self.single_row() == Some(i),
                                    Button::new(
                                        RichText::new("删除此行…").color(crate::ui::popup::RED),
                                    ),
                                )
                                .clicked()
                            {
                                delete = Some(i);
                                ui.close_menu();
                            }
                        }
                    });
                    let selected = block.as_ref().is_some_and(|b| b.contains(n, j));
                    let active = self.selected == Some((i, j));
                    let bg = if active {
                        Color32::from_rgb(198, 225, 255)
                    } else if selected {
                        Color32::from_rgb(228, 241, 255)
                    } else if r.hovered() || n % 2 == 1 {
                        Color32::from_rgb(247, 250, 253)
                    } else {
                        Color32::WHITE
                    };
                    let fg = if cell.value.is_none() {
                        MUTED
                    } else {
                        ui.visuals().text_color()
                    };
                    let mut text = short(value, ((rect.width() / 6.) as usize).max(52));
                    if cell.truncated {
                        text = format!("[截断] {text}");
                    }
                    draw(&cells, rect, text, bg, fg);
                    if active {
                        cells.rect_stroke(rect, 0., Stroke::new(1., BLUE), StrokeKind::Inside);
                    }
                }
            }
            if let Some(b) = &block {
                let stroke = |top: usize, bottom: usize| {
                    let r = Rect::from_min_max(
                        origin + vec2(edges[b.left], (top + 1) as f32 * RH),
                        origin + vec2(edges[b.right + 1], (bottom + 2) as f32 * RH),
                    );
                    cells.rect_stroke(r, 0., Stroke::new(1.4, BLUE), StrokeKind::Inside);
                };
                if b.row_count() == b.bottom - b.top + 1 {
                    stroke(b.top, b.bottom);
                } else {
                    for n in rows.filter(|&n| b.contains_row(n)) {
                        stroke(n, n);
                    }
                }
            }
            for j in cols {
                let pk = self.columns.get(j).is_some_and(|c| c.pk);
                let arrow = match &self.browse.sort {
                    Some((col, desc)) if col == &g.headers[j] => {
                        if *desc {
                            "▼ "
                        } else {
                            "▲ "
                        }
                    }
                    _ => "",
                };
                let rect = cell_rect(j, top);
                let name = short(&g.headers[j], 128);
                let caption = format!("{arrow}{}{name}", if pk { "PK  " } else { "" });
                let highlighted = block
                    .as_ref()
                    .is_some_and(|b| (b.left..=b.right).contains(&j));
                draw(
                    &headings,
                    rect,
                    caption,
                    if highlighted { tint } else { header },
                    if pk || highlighted {
                        BLUE
                    } else {
                        ui.visuals().text_color()
                    },
                );
                let heading = ui.interact(
                    rect.shrink2(vec2(5., 0.)).intersect(heads),
                    ui.id().with(("head", j)),
                    if table && !busy {
                        Sense::click()
                    } else {
                        Sense::hover()
                    },
                );
                if table && !busy && heading.clicked() {
                    sort = Some(g.headers[j].clone());
                }
                heading.on_hover_text(if table {
                    format!("{}    单击切换升序、降序、默认顺序", g.headers[j])
                } else {
                    g.headers[j].clone()
                });
                let handle = Rect::from_center_size(rect.right_center(), vec2(10., RH));
                let grip = ui
                    .interact(
                        handle.intersect(heads),
                        ui.id().with(("resize", j)),
                        Sense::click_and_drag(),
                    )
                    .on_hover_cursor(CursorIcon::ResizeHorizontal)
                    .on_hover_text("拖动调整列宽，双击适应当前页内容");
                let key = (self.result_index, j);
                if grip.double_clicked() {
                    let width = fit_width(ui, &g, &self.matches, j);
                    self.view.widths.insert(key, width);
                } else if grip.dragged()
                    && let Some(p) = pointer
                {
                    self.view
                        .widths
                        .insert(key, (p.x - rect.left()).clamp(64., 960.));
                }
                if grip.hovered() || grip.dragged() {
                    ui.painter()
                        .vline(rect.right(), top..=clip.bottom(), Stroke::new(1.5, BLUE));
                }
            }
            let corner = number(top);
            draw(ui.painter(), corner, "#".into(), header, MUTED);
            let all = ui
                .interact(corner, ui.id().with("select-all"), Sense::click())
                .on_hover_text("选择当前页所有可见数据    Ctrl+A");
            if all.clicked() {
                self.select_all(count);
                all.surrender_focus();
            }
            if std::mem::take(&mut self.view.reveal)
                && let Some((i, j)) = self.selected
                && let Ok(n) = self.matches.binary_search(&i)
            {
                let mut offset = v.min.to_vec2();
                let y = (n + 1) as f32 * RH;
                offset.y = (v.top().min(y - RH)).max(y + RH - v.height());
                offset.x = (v.left().max(edges[j + 1] - v.width())).min(edges[j] - NUM);
                reveal = Some(offset.max(Vec2::ZERO));
            }
        }
        if let Some(offset) = reveal {
            let mut state = output.state;
            state.offset = offset;
            state.store(ui.ctx(), output.id);
            ui.ctx().request_repaint();
        }
        if let Some(i) = details
            && let Ok(index) = self.matches.binary_search(&i)
        {
            self.dialog = Some(Dialog::Details {
                index,
                search: String::new(),
            });
            return;
        }
        if let Some(i) = delete {
            self.delete_row(i);
            return;
        }
        if let Some(rule) = match_value {
            let mut next = self.browse.clone();
            next.rules.retain(|r| r.column != rule.column);
            next.rules.push(rule);
            self.apply_browse(next, w, ui.ctx());
            if self.waiting.is_some() {
                self.draft = None;
            }
            return;
        }
        if let Some(name) = sort {
            let mut next = self.browse.clone();
            next.sort = match &next.sort {
                Some((old, true)) if old == &name => None,
                Some((old, false)) if old == &name => Some((name, true)),
                _ => Some((name, false)),
            };
            self.apply_browse(next, w, ui.ctx());
            return;
        }
        if let Some((i, j)) = inspect {
            self.open_cell(i, j);
        }
    }

    fn row_sql_menu(&mut self, ui: &mut Ui, block: Option<&Block>, n: usize) {
        let Some(block) = block.filter(|b| b.contains_row(n)) else {
            return;
        };
        let (Some(table), Some(grid)) = (&self.table, &self.grid) else {
            return;
        };
        if table.view {
            return;
        }
        for (action, title, hint) in [
            (
                RowSql::Insert,
                "复制为 INSERT",
                "复制整行，跳过数据库管理的自增列、计算列等字段",
            ),
            (
                RowSql::Update,
                "复制为 UPDATE",
                "用全部主键逐行定位，仅设置非主键、非生成字段",
            ),
        ] {
            let disabled = if self.waiting.is_some() {
                Some("请等待数据加载完成")
            } else if action == RowSql::Update && !self.columns.iter().any(|c| c.pk) {
                Some("当前表没有主键，无法定位记录")
            } else {
                None
            };
            let title = if block.row_count() > 1 {
                format!("{title}（{} 行）", block.row_count())
            } else {
                title.to_owned()
            };
            if ui
                .add_enabled(disabled.is_none(), Button::new(&title))
                .on_disabled_hover_text(disabled.unwrap_or_default())
                .on_hover_text(hint)
                .clicked()
            {
                let mut sql = String::new();
                for pos in block.rows() {
                    let index = self.matches[pos];
                    match grid.row_sql(self.p.engine, table, &self.columns, index, action) {
                        Ok(statement) => {
                            if !sql.is_empty() {
                                sql.push_str("\r\n");
                            }
                            sql.push_str(&statement);
                        }
                        Err(err) => {
                            let number = self.page * PAGE_SIZE + index + 1;
                            self.error = format!("第 {number} 行：{err}，未复制");
                            self.status.clear();
                            ui.close_menu();
                            return;
                        }
                    }
                }
                ui.ctx().copy_text(sql);
                self.status = format!("已{title}，未执行");
                self.error.clear();
                ui.close_menu();
            }
        }
    }

    fn scroll_sheet(&mut self, ui: &mut Ui, size: Vec2) -> scroll_area::ScrollAreaOutput<()> {
        let mut area = ScrollArea::both()
            .id_salt("sheet")
            .auto_shrink([false, false])
            .drag_to_scroll(false);
        if std::mem::take(&mut self.reset_scroll) {
            area = area.scroll_offset(Vec2::ZERO);
        }
        ui.scope(|ui| {
            // Give the bars their own hit area outside the cells.
            ui.spacing_mut().scroll = style::ScrollStyle {
                bar_width: 10.,
                bar_inner_margin: 2.,
                ..style::ScrollStyle::solid()
            };
            area.show_viewport(ui, |ui, v| {
                ui.set_min_size(size);
                if let Some(entire) = self.view.drag_rows
                    && ui.input(|i| i.pointer.primary_down())
                    && let Some(p) = ui.input(|i| i.pointer.interact_pos())
                {
                    let mut clip = v.translate(ui.min_rect().min.to_vec2());
                    clip.min += vec2(NUM, RH);
                    let delta = vec2(
                        if entire {
                            0.
                        } else {
                            (clip.left() - p.x).max(0.) - (p.x - clip.right()).max(0.)
                        },
                        (clip.top() - p.y).max(0.) - (p.y - clip.bottom()).max(0.),
                    );
                    if delta != Vec2::ZERO {
                        ui.scroll_with_delta(delta.clamp(Vec2::splat(-28.), Vec2::splat(28.)));
                        ui.ctx().request_repaint();
                    }
                }
            })
        })
        .inner
    }

    fn open_cell(&mut self, i: usize, j: usize) {
        if let Some(g) = &self.grid {
            let cell = &g.rows[i][j];
            self.dialog = Some(Dialog::Cell {
                i,
                j,
                text: cell.value.clone().unwrap_or_default(),
                null: cell.value.is_none(),
                confirm: false,
            });
            self.error.clear();
        }
    }
}
fn fit_width(ui: &Ui, g: &crate::model::Grid, visible: &[usize], col: usize) -> f32 {
    let measure = |s: &str| {
        ui.painter()
            .layout_no_wrap(short(s, 128), FontId::proportional(14.), MUTED)
            .size()
            .x
    };
    let mut width = measure(&g.headers[col]) + 54.;
    for &i in visible {
        let cell = &g.rows[i][col];
        width = width.max(
            measure(cell.value.as_deref().unwrap_or("NULL"))
                + if cell.truncated { 68. } else { 22. },
        );
        if width >= 640. {
            break;
        }
    }
    width.clamp(74., 640.)
}
fn draw(p: &Painter, r: Rect, s: String, bg: Color32, fg: Color32) {
    p.rect_filled(r, 0., bg);
    p.rect_stroke(
        r,
        0.,
        Stroke::new(0.5, Color32::from_rgb(217, 225, 233)),
        StrokeKind::Inside,
    );
    // A per-cell scissor breaks batching and allocates two D3D buffers per mesh.
    // Lay out a single line within the padding, sharing the viewport clip.
    let width = (r.width() - 14.).max(0.);
    let mut job = text::LayoutJob::simple(s, FontId::proportional(14.), fg, width);
    job.wrap = text::TextWrapping::truncate_at_width(width);
    let galley = p.layout_job(job);
    let pos = Align2::LEFT_CENTER
        .anchor_size(r.left_center() + vec2(7., 0.), galley.size())
        .min;
    p.galley(pos, galley, fg);
}

#[cfg(test)]
mod tests;
