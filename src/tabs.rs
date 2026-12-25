mod bar;
mod history;
use crate::model::*;
use crate::runtime::{Response, Worker};
use eframe::egui::*;
use std::{ops::Range, path::PathBuf};

mod designer;
mod dialogs;
mod records;
mod sheet;
use dialogs::{Dialog, FileAction};

const BLUE: Color32 = Color32::from_rgb(26, 105, 189);
const MUTED: Color32 = Color32::from_rgb(90, 108, 130);

#[derive(Default)]
pub struct Tabs {
    tabs: Vec<Tab>,
    current: usize,
    serial: u64,
    reveal: bool,
    history: history::History,
}

#[derive(Default)]
struct Tab {
    id: u64,
    p: Profile,
    table: Option<Table>,
    design: Option<design::Design>,
    index_page: bool,
    field_search: String,
    sql: String,
    editor_ratio: Option<f32>,
    selection: Range<usize>,
    dirty: bool,
    file: Option<PathBuf>,
    focus: bool,
    completion: Option<crate::sql::Completion>,
    columns: Vec<crate::model::Column>,
    page: usize,
    browse: Browse,
    draft: Option<Vec<Rule>>,
    grid: Option<std::sync::Arc<crate::model::Grid>>,
    results: Vec<std::sync::Arc<crate::model::Grid>>,
    result_index: usize,
    selected: Option<(usize, usize)>,
    view: sheet::View,
    filter: Option<String>,
    matches: Vec<usize>,
    reset_scroll: bool,
    waiting: Option<u64>,
    loaded: u64,
    updating: bool,
    update_notice: Option<String>,
    status: String,
    error: String,
    dialog: Option<Dialog>,
}

fn command(ui: &Ui, enabled: bool, key: Key) -> bool {
    enabled && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, key))
}
impl Tabs {
    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }
    pub fn modal(&self) -> bool {
        self.history.open
            || self
                .tabs
                .get(self.current)
                .is_some_and(|t| t.dialog.is_some())
    }
    pub fn active(&self) -> Option<(&Profile, Option<&Table>)> {
        self.tabs
            .get(self.current)
            .map(|t| (&t.p, t.table.as_ref()))
    }
    fn activate(&mut self, index: usize) {
        self.current = index;
        self.reveal = true;
    }
    fn push(&mut self, mut tab: Tab) {
        self.serial += 1;
        tab.id = self.serial;
        self.tabs.push(tab);
        self.activate(self.tabs.len() - 1)
    }
    pub fn open_query(&mut self, p: Profile, sql: String) {
        self.push(Tab {
            p,
            sql,
            focus: true,
            ..Default::default()
        });
    }
    pub fn open_table(&mut self, p: Profile, t: Table, worker: &mut Worker, ctx: &Context) {
        if let Some(i) = self
            .tabs
            .iter()
            .position(|tab| tab.p == p && tab.table.as_ref() == Some(&t))
        {
            self.activate(i);
            if self.tabs[i].grid.is_none() {
                self.tabs[i].refresh(worker, ctx)
            }
            return;
        }
        self.push(Tab {
            p,
            table: Some(t),
            ..Default::default()
        });
        self.tabs[self.current].refresh(worker, ctx);
    }
    pub fn receive(&mut self, r: Response, worker: &mut Worker, ctx: &Context) {
        self.history.finish(r.id, r.result.is_ok(), r.ms);
        let Some(tab) = self.tabs.iter_mut().find(|t| t.waiting == Some(r.id)) else {
            return;
        };
        tab.waiting = None;
        let updated = std::mem::take(&mut tab.updating);
        tab.status = format!("{} ms", r.ms);
        if r.result.is_err()
            && let Some(notice) = tab.update_notice.take()
        {
            tab.status = notice;
        }
        match r.result {
            Ok(Reply::Structure(defs, indexes)) => {
                if let Some(d) = &mut tab.design {
                    tab.columns = defs.iter().map(|d| d.column.clone()).collect();
                    d.original = defs.into();
                    d.original_indexes = indexes.into();
                    d.index_edits.clear();
                    d.removed.clear();
                    d.edits.clear();
                    d.order.clear();
                    d.fields.clear();
                    d.indexes.clear();
                    tab.dirty = false;
                    if updated {
                        tab.dialog = None;
                        tab.status = format!("表结构已更新    {} ms", r.ms);
                        tab.field_search.clear();
                        tab.index_page = false;
                    }
                }
            }
            Ok(Reply::Columns(cols)) => {
                tab.columns = cols;
                if tab.design.is_none() {
                    tab.load_page(tab.page, worker, ctx);
                }
            }
            Ok(Reply::Results(sets)) => {
                tab.results = sets.into_iter().map(Into::into).collect();
                tab.loaded = r.id;
                tab.switch_result(0);
                self.evict();
            }
            Ok(Reply::Grid(grid)) => {
                tab.status = if grid.headers.is_empty() {
                    format!("影响 {} 行    {} ms", grid.affected, r.ms)
                } else {
                    let more = if grid.more && tab.table.is_none() {
                        "   预览已截断"
                    } else {
                        ""
                    };
                    format!("{} 行    {} ms{more}", grid.rows.len(), r.ms)
                };
                if let Some(notice) = tab.update_notice.take() {
                    tab.status = format!("{notice}   {}", tab.status);
                }
                tab.grid = Some(grid.into());
                tab.loaded = r.id;
                tab.filter_rows();
                self.evict();
            }
            Ok(Reply::Message(msg)) => {
                if updated {
                    if matches!(tab.dialog, Some(Dialog::Record(Change::Delete(_), _)))
                        && tab
                            .grid
                            .as_ref()
                            .is_some_and(|g| g.rows.len() == 1 && !g.more)
                    {
                        tab.page = tab.page.saturating_sub(1);
                    }
                    tab.clear_grid();
                    tab.dialog = None;
                    tab.update_notice = Some(msg.clone());
                    tab.load_page(tab.page, worker, ctx);
                }
                tab.status = format!("{msg}    {} ms", r.ms);
            }
            Err(e) => tab.error = e,
            _ => {}
        }
    }
    fn evict(&mut self) {
        while self.tabs.iter().filter(|t| t.grid.is_some()).count() > 4 {
            let victim = self
                .tabs
                .iter_mut()
                .enumerate()
                .filter(|(i, t)| *i != self.current && t.grid.is_some() && t.dialog.is_none())
                .min_by_key(|(_, t)| t.loaded);
            let Some((_, tab)) = victim else { break };
            tab.clear_grid();
            tab.status = if tab.table.is_some() {
                "缓存已释放，请按 F5 刷新"
            } else {
                "缓存已释放，查询不会自动执行"
            }
            .into();
        }
    }
    fn close(&mut self, i: usize) {
        self.tabs.remove(i);
        if i < self.current || self.current >= self.tabs.len() {
            self.current = self.current.saturating_sub(1)
        }
        self.reveal = true;
    }
    pub fn show<'a>(
        &mut self,
        ui: &mut Ui,
        worker: &mut Worker,
        shortcuts: bool,
        catalog: impl Fn(&Profile) -> crate::sql::Catalog<'a>,
    ) {
        let Some(tab) = self.tabs.get_mut(self.current) else {
            return;
        };
        let sql = ui
            .push_id(tab.id, |ui| {
                if tab.design.is_some() {
                    return tab.design_ui(ui, worker, shortcuts && tab.dialog.is_none());
                }
                tab.content(
                    ui,
                    worker,
                    shortcuts && tab.dialog.is_none(),
                    catalog(&tab.p),
                    &mut self.history,
                );
                None
            })
            .inner;
        if let Some(sql) = sql {
            let p = tab.p.clone();
            self.open_query(p, sql);
            self.tabs[self.current].dirty = true;
            return;
        }
        if self.history.open {
            if let Some(sql) = self.history.show(ui.ctx(), tab) {
                let p = tab.p.clone();
                self.open_query(p, sql);
                self.tabs[self.current].dirty = true;
            }
            return;
        }
        match tab.dialog_ui(ui.ctx(), worker) {
            Some(dialogs::Outcome::Close) => self.close(self.current),
            Some(dialogs::Outcome::Open(file, sql)) => {
                let p = tab.p.clone();
                self.open_query(p, sql);
                self.tabs[self.current].file = Some(file);
            }
            None => {}
        }
    }
}
fn short(value: &str, limit: usize) -> String {
    let s: String = value
        .chars()
        .take(limit)
        .take_while(|c| !matches!(c, '\r' | '\n'))
        .collect();
    if s.len() < value.len() { s + "…" } else { s }
}

impl Tab {
    fn title(&self) -> String {
        if let Some(d) = &self.design {
            return if d.target.name.is_empty() {
                format!("新建表 {}", self.id)
            } else {
                format!("设计 · {}", d.target.name)
            };
        }
        if let Some(t) = &self.table {
            return t.name.clone();
        }
        if let Some(f) = self.file.as_ref().and_then(|p| p.file_name()) {
            return f.to_string_lossy().into_owned();
        }
        format!("查询 {}", self.id)
    }
    fn target(&self) -> String {
        format!(
            "{}   /   {}",
            self.p.name,
            if self.p.database.is_empty() {
                "默认数据库"
            } else {
                &self.p.database
            }
        )
    }
    fn switch_result(&mut self, index: usize) {
        self.grid = self.results.get(index).cloned();
        self.result_index = index;
        self.filter_rows();
    }
    fn clear_grid(&mut self) {
        self.results.clear();
        self.result_index = 0;
        self.selected = None;
        self.view.anchor = None;
        self.view.drag_rows = None;
        self.view.reveal = false;
        if self.table.is_none() {
            self.view.widths.clear();
        }
        self.grid = None;
        self.matches.clear();
    }
    fn send(&mut self, w: &mut Worker, c: &Context, job: Job) {
        if self.waiting.is_some() {
            return;
        }
        let update = matches!(job, Job::ApplyDesign(_) | Job::Update(_) | Job::Change(..));
        let clear = matches!(
            job,
            Job::Columns(_) | Job::Page(..) | Job::Browse(..) | Job::Sql(_)
        );
        self.error.clear();
        match w.send(c, self.p.clone(), job) {
            Ok(id) => {
                self.waiting = Some(id);
                self.updating = update;
                if clear {
                    self.clear_grid();
                }
                self.status = "正在执行…".into();
            }
            Err(e) => self.error = e,
        }
    }
    fn refresh(&mut self, w: &mut Worker, c: &Context) {
        if let Some(t) = self.table.clone() {
            self.send(w, c, Job::Columns(t));
        }
    }
    fn load_page(&mut self, n: usize, w: &mut Worker, c: &Context) {
        if let Some(t) = self.table.clone() {
            self.send(
                w,
                c,
                Job::Browse(t, self.columns.clone(), self.browse.clone(), n),
            );
            if self.waiting.is_some() {
                self.page = n
            }
        }
    }
    fn statement(&self) -> String {
        if let Some(t) = &self.table {
            return format!("SELECT * FROM {}", t.sql(self.p.engine));
        }
        if self.selection.is_empty() {
            self.sql.clone()
        } else {
            self.sql.char_range(self.selection.clone()).into()
        }
    }
    fn editor_divider(&mut self, ui: &mut Ui, height: f32, available: f32) {
        let (bar, grip) =
            ui.allocate_exact_size(vec2(ui.available_width(), 9.), Sense::click_and_drag());
        let grip = grip
            .on_hover_cursor(CursorIcon::ResizeVertical)
            .on_hover_text("拖动调整编辑器和结果区高度，双击恢复默认");
        if grip.double_clicked() {
            self.editor_ratio = None;
        } else if grip.dragged() {
            let next = (height + grip.drag_delta().y).clamp(78., (available - 166.).max(78.));
            self.editor_ratio = Some(next / available);
        }
        let active = grip.dragged() || grip.hovered();
        if active {
            ui.painter()
                .rect_filled(bar, 4., Color32::from_rgb(234, 244, 255));
        }
        ui.painter().rect_filled(
            Rect::from_center_size(bar.center(), vec2(58., 3.)),
            2.,
            if active {
                BLUE
            } else {
                Color32::from_rgb(181, 198, 216)
            },
        );
    }
    fn content(
        &mut self,
        ui: &mut Ui,
        w: &mut Worker,
        keys: bool,
        catalog: crate::sql::Catalog<'_>,
        history: &mut history::History,
    ) {
        let ready = self.waiting.is_none();
        let query = self.table.is_none();
        let current = keys
            && query
            && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::R));
        let mut run = command(ui, keys && query, Key::R);
        let mut open = command(ui, keys && query, Key::O);
        let mut save = command(ui, keys && query, Key::S);
        let mut find = command(ui, keys, Key::F);
        let mut refresh =
            keys && !query && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F5));
        let mut complete = command(ui, keys && query, Key::Space);
        let mut export = false;
        ui.horizontal_wrapped(|ui| {
            if query {
                let caption = if self.selection.is_empty() {
                    "▶  运行"
                } else {
                    "▶  运行已选择"
                };
                run |= ui
                    .add_enabled(
                        ready,
                        Button::new(RichText::new(caption).color(Color32::WHITE)).fill(BLUE),
                    )
                    .on_hover_text("Ctrl+R 运行所选或全部，Ctrl+Shift+R 运行当前语句")
                    .clicked();
                open |= ui.button("打开").on_hover_text("Ctrl+O").clicked();
                save |= ui.button("保存").on_hover_text("Ctrl+S").clicked();
                complete |= ui
                    .button("补全")
                    .on_hover_text("Ctrl+Space   使用已加载的表和字段")
                    .clicked();
                if ui.button("历史").clicked() {
                    history.open = true;
                }
            } else {
                refresh |= ui
                    .add_enabled(ready, Button::new("刷新"))
                    .on_hover_text("F5")
                    .clicked();
                self.records(ui, ready);
            }
            find |= ui
                .button("查找")
                .on_hover_text("在当前页查找    Ctrl+F")
                .clicked();
            ui.add_enabled_ui(ready, |ui| {
                ui.menu_button("导出 CSV ▼", |ui| {
                    let has_grid = self.grid.as_ref().is_some_and(|g| !g.headers.is_empty());
                    if ui
                        .add_enabled(has_grid, Button::new("导出当前结果…"))
                        .on_hover_text("只导出当前页匹配行，不执行 SQL")
                        .clicked()
                    {
                        self.dialog = Some(Dialog::Snapshot);
                        ui.close_menu();
                    }
                    if ui
                        .button(if query {
                            "重新执行并导出全部…"
                        } else {
                            "导出整张表…"
                        })
                        .clicked()
                    {
                        export = true;
                        ui.close_menu();
                    }
                });
            });
            ui.separator();
            ui.colored_label(BLUE, self.target());
            if query {
                ui.weak("SQL 可写入数据库");
            } else if self.table.as_ref().unwrap().view {
                ui.weak("视图只读");
            } else if !self.columns.is_empty() && !self.columns.iter().any(|c| c.pk) {
                ui.weak("无主键 · 不可改删，翻页顺序可能变化");
            } else {
                ui.weak("单击列名排序，双击单元格编辑");
            }
        });
        if query {
            let editor_id = ui.id().with("editor");
            if !keys
                || run
                || current
                || history.open
                || self.completion.is_some()
                    && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
            {
                self.completion = None;
            }
            let accept = ui.memory(|m| m.has_focus(editor_id))
                && self.completion.as_mut().is_some_and(|m| m.key(ui));
            let available = ui.available_height().max(1.);
            let h = self
                .editor_ratio
                .map_or((available * 0.39).min(360.), |ratio| available * ratio)
                .clamp(78., (available - 166.).max(78.));
            Frame::new()
                .stroke(Stroke::new(1., Color32::from_gray(218)))
                .inner_margin(6)
                .show(ui, |ui| {
                    ScrollArea::vertical()
                        .id_salt("sql")
                        .auto_shrink([false, false])
                        .max_height(h)
                        .show(ui, |ui| {
                            let start = ui.next_widget_position();
                            let width = ui.available_width();
                            let gutter = 38.;
                            let editor_rect = Rect::from_min_size(
                                start + vec2(gutter, 0.),
                                vec2((width - gutter).max(100.), h),
                            );
                            let mut out = ui
                                .scope_builder(UiBuilder::new().max_rect(editor_rect), |ui| {
                                    TextEdit::multiline(&mut self.sql)
                                        .id(editor_id)
                                        .code_editor()
                                        .layouter(&mut |ui, sql, width| {
                                            crate::sql::layout(ui, sql, width, self.p.engine)
                                        })
                                        .frame(false)
                                        .hint_text("在此输入 SQL，按 Ctrl+R 运行")
                                        .desired_width(f32::INFINITY)
                                        .min_size(vec2(0., h))
                                        .show(ui)
                                })
                                .inner;
                            let paint = ui.painter();
                            let margin = Rect::from_min_size(
                                start,
                                vec2(gutter - 6., h.max(out.galley.size().y)),
                            );
                            paint.rect_filled(margin, 0., Color32::from_rgb(244, 247, 251));
                            let mut number = 1;
                            let mut first = true;
                            for row in &out.galley.rows {
                                let y = out.galley_pos.y + row.rect.center().y;
                                if y > ui.clip_rect().bottom() + 12. {
                                    break;
                                }
                                if first && y > ui.clip_rect().top() - 12. {
                                    paint.text(
                                        pos2(margin.right() - 6., y),
                                        Align2::RIGHT_CENTER,
                                        number.to_string(),
                                        FontId::monospace(13.),
                                        MUTED,
                                    );
                                }
                                first = row.ends_with_newline;
                                if first {
                                    number += 1;
                                }
                            }
                            if std::mem::take(&mut self.focus) || complete {
                                out.response.request_focus();
                            }
                            if out.response.changed() {
                                self.dirty = true;
                            }
                            if let Some(c) = out.cursor_range {
                                self.selection = c.as_sorted_char_range();
                            }
                            if complete || out.response.changed() {
                                self.completion = if self.selection.is_empty() {
                                    catalog.suggest(
                                        &self.sql,
                                        self.selection.start,
                                        self.p.engine,
                                        complete,
                                    )
                                } else {
                                    None
                                };
                            }
                            if let Some(mut menu) = self.completion.take() {
                                match menu.popup(ui.ctx(), &out, accept) {
                                    Some(true) => {
                                        let caret = menu.apply(&mut self.sql);
                                        self.selection = caret..caret;
                                        self.dirty = true;
                                        out.state.cursor.set_char_range(Some(
                                            text::CCursorRange::one(text::CCursor::new(caret)),
                                        ));
                                        out.state.store(ui.ctx(), editor_id);
                                        out.response.request_focus();
                                        ui.ctx().request_repaint();
                                    }
                                    Some(false) => self.completion = Some(menu),
                                    None => {}
                                }
                            }
                        });
                });
            self.editor_divider(ui, h, available);
            if open {
                self.file_action(FileAction::Open);
            } else if save {
                self.save();
            } else if (run || current) && ready {
                let sql = if current {
                    crate::sql::current(&self.sql, self.selection.start, self.p.engine)
                } else {
                    self.statement()
                };
                if sql.trim().is_empty() {
                    self.error = "请输入或选择 SQL".into();
                } else {
                    self.send(w, ui.ctx(), Job::Sql(sql.clone()));
                    if let Some(id) = self.waiting {
                        history.record(id, &self.p, &sql);
                    }
                }
            }
        } else if refresh && ready {
            self.refresh(w, ui.ctx());
        }
        if export {
            let sql = self.statement();
            if sql.trim().is_empty() {
                self.error = "请输入或选择要导出的 SQL".into();
            } else {
                self.dialog = Some(Dialog::Export(sql));
            }
        }
        if !self.error.is_empty() {
            ScrollArea::vertical()
                .id_salt("error")
                .max_height(74.)
                .show(ui, |ui| {
                    ui.colored_label(Color32::DARK_RED, &self.error);
                });
        }
        if !query {
            self.criteria(ui, w);
        }
        self.sheet(ui, w, keys, find);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Grid;
    fn fixture() -> Grid {
        Grid {
            headers: vec!["name".into()],
            rows: vec![
                vec![Cell::default()],
                vec![Cell {
                    value: Some("中文 Test".into()),
                    truncated: false,
                }],
            ],
            ..Default::default()
        }
    }
    #[test]
    fn switching_results_rebuilds_filter_and_clears_selection() {
        let mut tab = Tab {
            filter: Some("中文".into()),
            ..Default::default()
        };
        let second = Grid {
            headers: vec!["b".into()],
            ..Default::default()
        };
        tab.results = vec![fixture().into(), second.into()];
        tab.switch_result(0);
        assert_eq!(tab.matches, [1]);
        tab.selected = Some((1, 0));
        tab.switch_result(1);
        assert!(tab.matches.is_empty() && tab.selected.is_none());
        assert_eq!(tab.grid.as_ref().unwrap().headers, ["b"]);
        tab.clear_grid();
        assert!(tab.results.is_empty());
    }
    #[test]
    fn scope_is_selection_or_query_or_full_table() {
        let mut tab = Tab {
            sql: "-- 中\nSELECT 1;".into(),
            selection: 5..13,
            ..Default::default()
        };
        assert_eq!(tab.statement(), "SELECT 1");
        tab.selection = 3..3;
        assert_eq!(tab.statement(), tab.sql);
        tab.table = Some(Table {
            schema: "db".into(),
            name: "t".into(),
            view: false,
        });
        tab.page = 5;
        assert_eq!(tab.statement(), "SELECT * FROM `db`.`t`");
    }
    #[test]
    fn eviction_preserves_sql_and_active_results() {
        let mut tabs = Tabs::default();
        for i in 0..6 {
            tabs.push(Tab {
                sql: i.to_string(),
                dirty: true,
                grid: Some(fixture().into()),
                loaded: i,
                ..Default::default()
            });
        }
        tabs.activate(0);
        tabs.evict();
        assert_eq!(tabs.tabs.iter().filter(|t| t.grid.is_some()).count(), 4);
        assert!(tabs.tabs[0].grid.is_some());
        assert!(tabs.tabs[1].grid.is_none());
        assert!(tabs.tabs[1].dirty);
        assert_eq!(tabs.tabs[1].sql, "1");
    }
    #[test]
    fn responses_match_request_and_preserve_failed_edits() {
        let ctx = Context::default();
        let mut worker = Worker::default();
        let mut tabs = Tabs::default();
        tabs.push(Tab {
            waiting: Some(42),
            filter: Some("中文 test".into()),
            ..Default::default()
        });
        let response = |id| Response {
            id,
            result: Ok(Reply::Grid(fixture())),
            ms: 1,
        };
        tabs.receive(response(41), &mut worker, &ctx);
        assert!(tabs.tabs[0].grid.is_none());
        tabs.receive(response(42), &mut worker, &ctx);
        let t = &mut tabs.tabs[0];
        assert_eq!(t.matches, vec![1]);
        t.waiting = Some(43);
        t.updating = true;
        t.dialog = Some(Dialog::Cell {
            i: 1,
            j: 0,
            text: "草稿".into(),
            null: false,
            confirm: true,
        });
        tabs.receive(
            Response {
                id: 43,
                result: Err("冲突".into()),
                ms: 2,
            },
            &mut worker,
            &ctx,
        );
        assert!(!tabs.tabs[0].updating);
        assert!(matches!(&tabs.tabs[0].dialog,Some(Dialog::Cell{text,..}) if text=="草稿"));
    }
    #[test]
    fn render_query_and_table() {
        let ctx = Context::default();
        let mut worker = Worker::default();
        let mut tabs = Tabs::default();
        tabs.open_query(Profile::default(), "SELECT 1".into());
        tabs.push(Tab {
            table: Some(Table {
                name: "t".into(),
                schema: "db".into(),
                view: false,
            }),
            ..Default::default()
        });
        for i in 0..2 {
            tabs.activate(i);
            tabs.tabs[i].grid = Some(fixture().into());
            tabs.tabs[i].filter_rows();
            for _ in 0..2 {
                let _ = ctx.run(
                    RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(920., 620.))),
                        ..Default::default()
                    },
                    |ctx| {
                        CentralPanel::default().show(ctx, |ui| {
                            tabs.show(ui, &mut worker, true, |_| Default::default())
                        });
                    },
                );
            }
        }
    }
}

#[cfg(test)]
mod editor_tests {
    use super::*;
    #[test]
    fn typing_prefix_then_tab_completes_in_editor_without_execution() {
        let ctx = Context::default();
        let mut worker = Worker::default();
        let mut tabs = Tabs::default();
        tabs.open_query(Profile::default(), String::new());
        for events in [
            vec![],
            vec![],
            vec![Event::Text("sel".into())],
            vec![],
            vec![Event::Key {
                key: Key::Tab,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        ] {
            let _ = ctx.run(
                RawInput {
                    events,
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(940., 630.))),
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        tabs.show(ui, &mut worker, true, |_| Default::default())
                    });
                },
            );
        }
        assert_eq!(tabs.tabs[0].sql, "SELECT");
        assert_eq!(worker.pending, 0);
    }
}

#[cfg(test)]
mod grid_controls_tests {
    use super::*;
    fn tab() -> Tab {
        let mut tab = Tab {
            table: Some(Table {
                schema: "db".into(),
                name: "orders".into(),
                view: false,
            }),
            page: 1,
            columns: vec![crate::model::Column {
                comment: None,
                name: "id".into(),
                kind: "int".into(),
                editable: false,
                nullable: false,
                base: true,
                managed: false,
                pk: true,
            }],
            grid: Some(
                crate::model::Grid {
                    headers: vec!["id".into()],
                    rows: vec![vec![Cell {
                        value: Some("5".into()),
                        truncated: false,
                    }]],
                    ..Default::default()
                }
                .into(),
            ),
            ..Default::default()
        };
        tab.filter_rows();
        tab
    }
    #[test]
    fn insert_and_delete_open_review_without_sending_sql() {
        let ctx = Context::default();
        let mut worker = Worker::default();
        worker.pending = 4;
        let mut t = tab();
        for button in ["新增", "删除"] {
            t.selected = Some((0, 0));
            let mut frame = |events| {
                ctx.run(
                    RawInput {
                        events,
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(960., 650.))),
                        ..Default::default()
                    },
                    |ctx| {
                        CentralPanel::default().show(ctx, |ui| {
                            t.content(
                                ui,
                                &mut worker,
                                true,
                                Default::default(),
                                &mut history::History::default(),
                            )
                        });
                    },
                )
            };
            let shapes = frame(vec![]).shapes;
            let pos = shapes
                .iter()
                .find_map(|s| match &s.shape {
                    epaint::Shape::Text(g) if g.galley.text().contains(button) => {
                        Some(g.pos + g.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .expect("missing row action");
            frame(vec![Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                frame(vec![Event::PointerButton {
                    pos,
                    pressed,
                    button: PointerButton::Primary,
                    modifiers: Modifiers::NONE,
                }]);
            }
            assert!(t.dialog.take().is_some());
            assert!(t.waiting.is_none() && t.error.is_empty());
        }
    }
}
