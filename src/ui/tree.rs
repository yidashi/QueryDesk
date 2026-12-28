//! Expansion, selection, and the target of an open editor are independent.
use super::*;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub(super) enum Node {
    Group(String),
    Server(String),
    Database(String, String),
    Folder(String, String, bool),
    Table(String, String, Table),
}
impl Node {
    fn server(&self) -> Option<&str> {
        match self {
            Self::Group(_) => None,
            Self::Server(s) | Self::Database(s, ..) | Self::Folder(s, ..) | Self::Table(s, ..) => {
                Some(s)
            }
        }
    }
    fn db(&self) -> Option<&str> {
        match self {
            Self::Database(_, db) | Self::Folder(_, db, _) | Self::Table(_, db, _) => Some(db),
            _ => None,
        }
    }
    fn default_open(&self) -> bool {
        matches!(self, Self::Group(_) | Self::Folder(_, _, false))
    }
}
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Intent {
    Select,
    Arrow,
    Activate,
    Open,
    Query,
    Design,
    Refresh,
}
#[derive(Default)]
pub(super) struct Server {
    pub profile: Profile,
    pub databases: Option<Vec<String>>,
    pub tables: HashMap<String, TableList>,
    pub columns: HashMap<(String, Table), Vec<Column>>,
}
struct Inspection {
    key: Node,
    // None once sent. A failed request waits for a manual retry.
    due: Option<f64>,
}
#[derive(Default)]
pub(super) struct Browser {
    pub p: Profile,
    pub sessions: HashMap<String, Server>,
    pub selected: Option<Node>,
    pub copied: Option<table_selection::TableCopy>,
    pub selection: table_selection::TableSelection,
    pub object_focus: bool,
    pub toggled: HashSet<Node>,
    pub pending: HashMap<Node, u64>,
    inspection: Option<Inspection>,
    pub error: Option<(String, String)>,
    pub filter: String,
    pub reset_list_scroll: bool,
    search: String,
    pub view: bool,
    search_collapsed: HashSet<Node>,
    last_click: std::cell::Cell<Option<(Id, f64)>>,
}
impl Browser {
    // egui counts clicks across widgets. Only pair adjacent clicks on the same
    // object, including when a fast sequence is reported as a triple-click.
    pub fn double_click(&self, r: &egui::Response, id: Id) -> bool {
        if !r.clicked() {
            return false;
        }
        let now = r.ctx.input(|i| i.time);
        let delay = r.ctx.options(|o| o.input_options.max_double_click_delay);
        if self
            .last_click
            .take()
            .is_some_and(|(last, time)| last == id && now - time < delay)
        {
            return true;
        }
        self.last_click.set(Some((id, now)));
        false
    }
    pub fn finish_click(&self, ctx: &Context) {
        if ctx.input(|i| {
            i.pointer.any_click()
                && self
                    .last_click
                    .get()
                    .is_some_and(|(_, time)| time != i.time)
        }) {
            self.last_click.set(None);
        }
    }
    pub fn connected(&self) -> bool {
        self.sessions
            .get(&self.p.name)
            .is_some_and(|s| s.databases.is_some())
    }
    pub fn has_object_list(&self) -> bool {
        // A cleared table selection (e.g. after filtering) keeps the active database.
        self.connected()
            && !self.p.database.is_empty()
            && self.loaded()
            && self.selected.as_ref().is_none_or(|n| {
                n.server() == Some(self.p.name.as_str()) && n.db() == Some(self.p.database.as_str())
            })
    }
    pub fn catalog(&self, p: &Profile) -> crate::sql::Catalog<'_> {
        let Some(server) = self
            .sessions
            .get(&p.name)
            .filter(|s| s.profile.same_server(p))
        else {
            return Default::default();
        };
        crate::sql::Catalog {
            database: server
                .tables
                .get_key_value(&p.database)
                .map_or("", |(k, _)| k.as_str()),
            tables: server
                .tables
                .get(&p.database)
                .map_or(&[], TableList::as_slice),
            columns: Some(&server.columns),
        }
    }
    pub fn tables(&self) -> &[Table] {
        self.sessions
            .get(&self.p.name)
            .and_then(|s| s.tables.get(&self.p.database))
            .map(TableList::as_slice)
            .unwrap_or_default()
    }
    pub fn loaded(&self) -> bool {
        self.sessions
            .get(&self.p.name)
            .is_some_and(|s| s.tables.contains_key(&self.p.database))
    }
    pub fn busy(&self) -> bool {
        self.pending
            .keys()
            .any(|n| n.server() == Some(&self.p.name))
    }
    pub fn expects(&self, id: u64) -> bool {
        self.pending.values().any(|v| *v == id)
    }
    fn filtering(&self, node: &Node) -> bool {
        match node {
            Node::Group(_) => !self.search.trim().is_empty(),
            Node::Folder(..) => !self.filter.trim().is_empty(),
            _ => false,
        }
    }
    pub fn expanded(&self, node: &Node) -> bool {
        if self.filtering(node) {
            return !self.search_collapsed.contains(node);
        }
        node.default_open() != self.toggled.contains(node)
    }
    pub fn set_open(&mut self, node: &Node, open: bool) {
        if self.filtering(node) {
            if open {
                self.search_collapsed.remove(node);
            } else {
                self.search_collapsed.insert(node.clone());
            }
        } else if node.default_open() == open {
            self.toggled.remove(node);
        } else {
            self.toggled.insert(node.clone());
        }
    }
    pub fn disconnect(&mut self, name: &str) {
        self.sessions.remove(name);
        if self
            .inspection
            .as_ref()
            .is_some_and(|i| i.key.server() == Some(name))
        {
            self.inspection = None;
        }
        self.selection.clear_server(name);
        if self.copied.as_ref().is_some_and(|c| c.server == name) {
            self.copied = None;
        }
        self.pending.retain(|n, _| n.server() != Some(name));
        self.toggled.retain(|n| n.server() != Some(name));
        self.search_collapsed.retain(|n| n.server() != Some(name));
        if self.selected.as_ref().and_then(Node::server) == Some(name) {
            self.selected = None
        }
        if self.p.name == name {
            self.p = Profile::default();
        }
        if self.error.as_ref().is_some_and(|(s, _)| s == name) {
            self.error = None;
        }
    }
    pub fn connect(&mut self, p: Profile, w: &mut Worker, ctx: &Context) {
        let name = p.name.clone();
        self.disconnect(&name);
        self.p = p.clone();
        self.sessions.insert(
            name.clone(),
            Server {
                profile: p,
                ..Default::default()
            },
        );
        let key = Node::Server(name);
        self.clear_tables();
        self.selected = Some(key.clone());
        self.set_open(&key, true);
        self.fetch(key, false, w, ctx);
    }
    pub(super) fn prepare_inspection(&mut self, visible: bool, w: &mut Worker, ctx: &Context) {
        let Some(key @ Node::Table(name, db, t)) = &self.selected else {
            self.inspection = None;
            return;
        };
        if !visible
            || t.view != self.view
            || self.selection.count(name, db) > 1
            || self.sessions[name]
                .columns
                .contains_key(&(db.clone(), t.clone()))
        {
            self.inspection = None;
            return;
        }

        // Let a double click, quick navigation or a multi-selection settle.
        let now = ctx.input(|i| i.time);
        if self.inspection.as_ref().is_none_or(|i| &i.key != key) {
            self.inspection = Some(Inspection {
                key: key.clone(),
                due: Some(now + 0.2),
            });
        }
        let request = self.inspection.as_mut().unwrap();
        if self.pending.contains_key(key) {
            request.due = None;
        }
        if let Some(due) = request.due {
            if now < due {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(due - now));
            } else if w.has_capacity() {
                request.due = None;
                if self.tables().contains(t) {
                    self.fetch(key.clone(), false, w, ctx);
                }
            }
        }
    }
    pub(super) fn inspection_loading(&self) -> bool {
        self.inspection
            .as_ref()
            .is_some_and(|i| i.due.is_some() || self.pending.contains_key(&i.key))
    }
    pub(super) fn fetch(&mut self, key: Node, force: bool, w: &mut Worker, ctx: &Context) {
        if self.pending.contains_key(&key) {
            return;
        }
        let Some(server) = key.server().and_then(|s| self.sessions.get(s)) else {
            return;
        };
        let mut p = server.profile.clone();
        let (job, cached) = match &key {
            Node::Server(_) => (Job::Databases, server.databases.is_some()),
            Node::Database(_, db) => {
                p.database = db.clone();
                (Job::Tables, server.tables.contains_key(db))
            }
            Node::Table(_, db, t) => {
                p.database = db.clone();
                (
                    Job::Columns(t.clone()),
                    server.columns.contains_key(&(db.clone(), t.clone())),
                )
            }
            _ => return,
        };
        if cached && !force {
            return;
        }
        if self.error.as_ref().is_some_and(|(s, _)| s == &p.name) {
            self.error = None;
        }
        let name = p.name.clone();
        match w.send(ctx, p, job) {
            Ok(id) => {
                self.pending.insert(key, id);
            }
            Err(e) => {
                if !cached {
                    self.set_open(&key, false)
                }
                self.error = Some((name, e));
            }
        }
    }
    pub fn refresh(&mut self, w: &mut Worker, ctx: &Context) {
        let key = if self.p.database.is_empty() || !self.connected() {
            Node::Server(self.p.name.clone())
        } else {
            Node::Database(self.p.name.clone(), self.p.database.clone())
        };
        self.fetch(key, true, w, ctx)
    }
    pub fn receive(&mut self, r: Response, w: &mut Worker, ctx: &Context) {
        let Some(key) = self
            .pending
            .iter()
            .find_map(|(k, id)| (*id == r.id).then(|| k.clone()))
        else {
            return;
        };
        self.pending.remove(&key);
        let Some(name) = key.server() else { return };
        let Some(server) = self.sessions.get_mut(name) else {
            return;
        };
        match (&key, r.result) {
            (Node::Server(_), Ok(Reply::Databases(mut dbs))) => {
                let initial = server.profile.database.clone();
                let first = server.databases.is_none();
                if !initial.is_empty() && !dbs.contains(&initial) {
                    dbs.insert(0, initial.clone())
                }
                let live: HashSet<&str> = dbs.iter().map(String::as_str).collect();
                server.tables.retain(|db, _| live.contains(db.as_str()));
                server
                    .columns
                    .retain(|(db, _), _| live.contains(db.as_str()));
                let valid = |k: &Node| {
                    k.server() != Some(name) || k.db().is_none_or(|db| live.contains(db))
                };
                self.pending.retain(|n, _| valid(n));
                self.toggled.retain(valid);
                if self.p.name == name && !live.contains(self.p.database.as_str()) {
                    self.p.database.clear()
                }
                server.databases = Some(dbs);
                if first && !initial.is_empty() {
                    let db = Node::Database(name.into(), initial);
                    if server.profile.engine == Engine::Sqlite
                        && self.selected.as_ref() == Some(&key)
                    {
                        self.selected = Some(db.clone());
                        self.view = false;
                    }
                    self.set_open(&db, true);
                    self.fetch(db, false, w, ctx)
                }
            }
            (Node::Database(_, db), Ok(Reply::Tables(tables))) => {
                if server.tables.contains_key(db) {
                    // A refreshed list may have dropped or replaced a table. Never
                    // attach an older field response to a new object of the same name.
                    server.columns.retain(|(d, _), _| d != db);
                    let keep = |k: &Node| !matches!(k,Node::Table(s,d,_) if s==name&&d==db);
                    self.pending.retain(|n, _| keep(n));
                    if self.inspection.as_ref().is_some_and(|i| !keep(&i.key)) {
                        self.inspection = None;
                    }
                    self.toggled.retain(keep);
                }
                if self.selection.count(name, db) > 0 {
                    self.selection = Default::default();
                }
                server.tables.insert(db.clone(), tables);
            }
            (Node::Table(_, db, t), Ok(Reply::Columns(cols))) => {
                server.columns.insert((db.clone(), t.clone()), cols);
            }
            (_, Err(e)) => {
                let empty = match &key {
                    Node::Server(_) => server.databases.is_none(),
                    Node::Database(_, d) => !server.tables.contains_key(d),
                    Node::Table(_, d, t) => !server.columns.contains_key(&(d.clone(), t.clone())),
                    _ => true,
                };
                if empty {
                    self.set_open(&key, false)
                }
                self.error = Some((name.into(), e));
            }
            _ => {}
        }
    }
    fn select_target(&mut self, n: &Node) {
        if let Some(server) = n.server().and_then(|s| self.sessions.get(s)) {
            self.p = server.profile.clone();
            if let Some(db) = n.db() {
                self.p.database = db.into()
            }
            self.view = match n {
                Node::Folder(_, _, view) => *view,
                Node::Table(_, _, t) => t.view,
                _ => false,
            };
        } else {
            self.p = Profile::default();
        }
    }
    pub fn interact(
        &mut self,
        n: Node,
        intent: Intent,
        items: &[Profile],
        w: &mut Worker,
        ctx: &Context,
        objects: &mut bool,
    ) -> Option<Action> {
        let open = self.expanded(&n);
        if intent != Intent::Arrow {
            if intent == Intent::Select && matches!(&n,Node::Table(_,_,t) if !t.view) {
                self.pick_table(&n, ctx.input(|i| i.modifiers));
            } else {
                self.clear_tables();
                self.selected = Some(n.clone());
            }
            self.select_target(&n);
        }
        if intent == Intent::Select {
            return None;
        }
        if let Node::Server(s) = &n
            && self
                .sessions
                .get(s)
                .is_none_or(|server| server.databases.is_none() && !self.pending.contains_key(&n))
        {
            return items
                .iter()
                .position(|p| p.name == *s)
                .map(Action::OpenSaved);
        }
        if intent == Intent::Design {
            return match n {
                Node::Table(_, _, t) => Some(Action::Design(Some(t))),
                Node::Database(..) | Node::Folder(_, _, false) => Some(Action::Design(None)),
                _ => None,
            };
        }
        if intent == Intent::Refresh {
            self.fetch(n, true, w, ctx);
            return None;
        }
        if let Node::Table(_, _, t) = &n
            && intent != Intent::Arrow
        {
            return Some(if intent == Intent::Query {
                Action::Query(Some(t.clone()))
            } else {
                Action::Open(t.clone())
            });
        }
        let expand = intent == Intent::Open || !open;
        self.set_open(&n, expand);
        if expand {
            if matches!(intent, Intent::Activate | Intent::Open) && !matches!(n, Node::Group(_)) {
                *objects = true;
            }
            self.fetch(n, false, w, ctx);
        }
        None
    }
    pub fn table_filter_changed(&mut self) {
        self.clear_tables();
        self.last_click.set(None);
        self.reset_list_scroll = true;
        self.search_collapsed
            .retain(|n| !matches!(n, Node::Folder(..)));
    }
}
pub(super) fn table_label(engine: Engine, t: &Table) -> String {
    if matches!(engine, Engine::SqlServer | Engine::PostgreSql) {
        format!("{}.{}", t.schema, t.name)
    } else {
        t.name.clone()
    }
}

// Assign pointer targets by object path, never by visible row index. Expanding an
// earlier sibling must not transfer focus or a context menu to another object.
impl Browser {
    fn row(
        &self,
        ui: &mut Ui,
        n: &Node,
        depth: usize,
        label: &str,
        driver: Option<Engine>,
        action: &mut Option<Action>,
    ) -> Option<egui::Response> {
        let x = depth as f32 * 16.;
        let font = FontId::proportional(14.);
        let space = ui.available_width().max(170.);
        let visible = ui.is_rect_visible(Rect::from_min_size(
            ui.next_widget_position(),
            vec2(space, 25.),
        ));
        if !visible {
            ui.allocate_space(vec2(space, 25.));
            return None;
        }
        let galley = ui.painter().layout_no_wrap(label.to_owned(), font, INK);
        let size = vec2((x + galley.size().x + 58.).max(space), 25.);
        let (_, rect) = ui.allocate_space(size);
        let id = ui.id().with(("nav-row", n));
        let arrow_rect = Rect::from_min_size(rect.min + vec2(x, 0.), vec2(18., rect.height()));
        let body = Rect::from_min_max(pos2(arrow_rect.right(), rect.top()), rect.max);
        let arrow = ui.interact(arrow_rect, id.with("arrow"), Sense::click());
        let r = ui.interact(body, id, Sense::click());
        let open = self.expanded(n);
        let selected = self.highlighted(n);
        let paint = ui.painter();
        if selected || r.hovered() || arrow.hovered() {
            paint.rect_filled(
                rect,
                3.,
                if selected {
                    Color32::from_rgb(218, 235, 252)
                } else {
                    PALE
                },
            );
        }
        let c = arrow_rect.center();
        let triangle = if open {
            [(-4., -2.), (4., -2.), (0., 3.)]
        } else {
            [(-2., -4.), (3., 0.), (-2., 4.)]
        };
        paint.add(Shape::convex_polygon(
            triangle.into_iter().map(|(x, y)| c + vec2(x, y)).collect(),
            if arrow.hovered() { BLUE } else { MUTED },
            Stroke::NONE,
        ));
        let icon = c + vec2(18., 0.);
        match n {
            Node::Group(_) | Node::Folder(..) => {
                let color = if matches!(n, Node::Group(_)) {
                    Color32::from_rgb(210, 149, 47)
                } else {
                    Color32::from_rgb(86, 146, 201)
                };
                paint.rect_filled(
                    Rect::from_min_size(icon - vec2(7., 6.), vec2(7., 4.)),
                    1.,
                    color,
                );
                paint.rect_filled(
                    Rect::from_min_size(icon - vec2(7., 4.), vec2(15., 10.)),
                    1.5,
                    color,
                );
                if open {
                    paint.line_segment(
                        [icon + vec2(-6., -2.), icon + vec2(7., -2.)],
                        Stroke::new(1., Color32::WHITE),
                    );
                }
            }
            Node::Table(_, _, t) => {
                let stroke = Stroke::new(
                    1.,
                    if t.view {
                        Color32::from_rgb(114, 93, 172)
                    } else {
                        BLUE
                    },
                );
                paint.rect_stroke(
                    Rect::from_center_size(icon, vec2(14., 12.)),
                    1.,
                    stroke,
                    StrokeKind::Inside,
                );
                for dy in [-2., 2.] {
                    paint.line_segment([icon + vec2(-6., dy), icon + vec2(6., dy)], stroke);
                }
                paint.line_segment([icon + vec2(-2., -2.), icon + vec2(-2., 5.)], stroke);
            }
            Node::Server(s) => {
                let color = if self.sessions.get(s).is_some_and(|v| v.databases.is_some()) {
                    GREEN
                } else {
                    MUTED
                };
                let engine = driver.unwrap_or_default();
                icons::draw(paint, icon, 16., icons::Icon::Database(engine));
                paint.circle(
                    icon + vec2(5., 5.),
                    3.,
                    color,
                    Stroke::new(1., Color32::WHITE),
                );
            }
            _ => {
                let color = BLUE;
                for dy in [4., 0., -4.] {
                    let middle = icon + vec2(0., dy);
                    paint.rect_filled(Rect::from_center_size(middle, vec2(13., 3.)), 0., color);
                    paint.add(Shape::ellipse_filled(
                        middle + vec2(0., 1.5),
                        vec2(6.5, 2.),
                        color,
                    ));
                    paint.add(Shape::ellipse_filled(
                        middle - vec2(0., 1.5),
                        vec2(6.5, 2.),
                        Color32::WHITE,
                    ));
                    paint.add(Shape::ellipse_filled(
                        middle - vec2(0., 1.5),
                        vec2(6.3, 1.35),
                        color,
                    ));
                }
            }
        }
        let start = icon + vec2(12., -galley.size().y * 0.5);
        if self.pending.contains_key(n) {
            paint.text(
                pos2(start.x + galley.size().x + 5., icon.y),
                Align2::LEFT_CENTER,
                "…",
                FontId::proportional(14.),
                BLUE,
            );
        }
        paint.galley(start, galley, INK);
        if r.clicked()
            && matches!(n,Node::Table(_,_,t) if !t.view)
            && ui.input(|i| i.modifiers.command || i.modifiers.shift)
        {
            self.last_click.set(None);
            *action = Some(Action::Tree(n.clone(), Intent::Select))
        } else if arrow.clicked() {
            *action = Some(Action::Tree(n.clone(), Intent::Arrow))
        } else if self.double_click(&r, id) {
            *action = Some(Action::Tree(n.clone(), Intent::Activate))
        } else if r.clicked() {
            *action = Some(Action::Tree(n.clone(), Intent::Select))
        }
        Some(r)
    }

    pub fn tree(
        &mut self,
        ui: &mut Ui,
        items: &[Profile],
        groups: &Groups,
        action: &mut Option<Action>,
    ) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("导航窗格").strong().size(15.));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .button("全部收起")
                    .on_hover_text("收起所有分组，保留下级展开状态")
                    .clicked()
                {
                    for group in groups.0.keys().map(String::as_str).chain([""]) {
                        self.set_open(&Node::Group(group.into()), false);
                    }
                }
                ui.menu_button("＋", |ui| workspace::engines(ui, action, ""))
                    .response
                    .on_hover_text("新建连接");
            });
        });
        ui.separator();
        if ui
            .add(
                TextEdit::singleline(&mut self.search)
                    .hint_text(
                        RichText::new("搜索分组或连接").color(Color32::from_rgb(123, 139, 156)),
                    )
                    .margin(Margin::symmetric(8, 5))
                    .desired_width(f32::INFINITY),
            )
            .changed()
        {
            self.search_collapsed
                .retain(|n| !matches!(n, Node::Group(_)));
        }
        if ui
            .add(
                TextEdit::singleline(&mut self.filter)
                    .hint_text(
                        RichText::new("筛选表或视图").color(Color32::from_rgb(123, 139, 156)),
                    )
                    .margin(Margin::symmetric(8, 5))
                    .desired_width(f32::INFINITY),
            )
            .changed()
        {
            self.table_filter_changed();
        }
        let search = self.search.trim().to_lowercase();
        let filter = self.filter.trim().to_lowercase();
        ScrollArea::both()
            .id_salt("object-tree")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.;
                let mut found = false;
                for group in groups.0.keys().map(String::as_str).chain([""]) {
                    let match_group = Groups::label(group).to_lowercase().contains(&search);
                    let members = items
                        .iter()
                        .enumerate()
                        .filter(|(_, p)| {
                            groups.group(&p.name) == group
                                && (match_group
                                    || p.name.to_lowercase().contains(&search)
                                    || p.host.to_lowercase().contains(&search)
                                    || (p.ssh.enabled
                                        && p.ssh.host.to_lowercase().contains(&search)))
                        })
                        .collect::<Vec<_>>();
                    if members.is_empty() && (group.is_empty() || !match_group) {
                        continue;
                    }
                    found = true;
                    let n = Node::Group(group.into());
                    if let Some(r) = self.row(
                        ui,
                        &n,
                        0,
                        &format!("{}  ({})", Groups::label(group), members.len()),
                        None,
                        action,
                    ) {
                        r.context_menu(|ui| {
                            ui.menu_button("新建连接", |ui| {
                                workspace::engines(ui, action, group)
                            });
                            if !group.is_empty() {
                                if ui.button("重命名分组").clicked() {
                                    *action = Some(Action::Group(Some(group.into()), false));
                                    ui.close_menu()
                                }
                                if ui.button("删除分组…").clicked() {
                                    *action = Some(Action::Group(Some(group.into()), true));
                                    ui.close_menu()
                                }
                            }
                        });
                    }
                    if !self.expanded(&n) {
                        continue;
                    }
                    for (i, p) in members {
                        let n = Node::Server(p.name.clone());
                        let session = self.sessions.get(&p.name);
                        if let Some(r) = self.row(ui, &n, 1, &p.name, Some(p.engine), action) {
                            r.on_hover_text(format!(
                                "{}   {}:{}",
                                engine(p.engine),
                                p.host,
                                p.port
                            ))
                            .context_menu(|ui| {
                                if ui.button("打开连接").clicked() {
                                    *action = Some(Action::Tree(n.clone(), Intent::Open));
                                    ui.close_menu()
                                }
                                if session.is_some() {
                                    if ui.button("刷新数据库列表").clicked() {
                                        *action = Some(Action::Tree(n.clone(), Intent::Refresh));
                                        ui.close_menu()
                                    }
                                    if ui
                                        .button("关闭连接")
                                        .on_hover_text("关闭导航树中的连接，保留已打开的标签")
                                        .clicked()
                                    {
                                        *action = Some(Action::Disconnect(p.name.clone()));
                                        ui.close_menu()
                                    }
                                }
                                ui.menu_button("移动到分组", |ui| {
                                    for dest in groups.0.keys().map(String::as_str).chain([""]) {
                                        if ui
                                            .selectable_label(dest == group, Groups::label(dest))
                                            .clicked()
                                        {
                                            *action = Some(Action::Move(i, dest.into()));
                                            ui.close_menu()
                                        }
                                    }
                                });
                                if cfg!(windows) && ui.button("忘记密码…").clicked() {
                                    *action = Some(Action::Forget(i));
                                    ui.close_menu()
                                }
                                if ui.button("编辑连接").clicked() {
                                    *action = Some(Action::Edit(i));
                                    ui.close_menu()
                                }
                                if ui.button("复制连接").clicked() {
                                    *action = Some(Action::DuplicateConnection(i));
                                    ui.close_menu()
                                }
                                if ui.button("删除连接…").clicked() {
                                    *action = Some(Action::Delete(i));
                                    ui.close_menu()
                                }
                            });
                        }
                        if self.expanded(&n)
                            && let Some(server) = session
                        {
                            self.show_dbs(ui, server, &filter, action);
                        }
                    }
                }
                if items.is_empty() {
                    ui.weak("当前没有加载连接");
                    if ui.button("重新加载连接").clicked() {
                        self.search.clear();
                        *action = Some(Action::ReloadConnections);
                    }
                } else if !found {
                    ui.weak("无匹配连接");
                }
            });
    }
    fn show_dbs(&self, ui: &mut Ui, server: &Server, filter: &str, action: &mut Option<Action>) {
        let p = &server.profile;
        let Some(dbs) = &server.databases else { return };
        for db in dbs {
            let n = Node::Database(p.name.clone(), db.clone());
            if let Some(r) = self.row(ui, &n, 2, db, None, action) {
                r.context_menu(|ui| {
                    if ui.button("新建表…").clicked() {
                        *action = Some(Action::Tree(n.clone(), Intent::Design));
                        ui.close_menu();
                    }
                    self.copy_menu(ui, &n, action);
                    if ui.button("打开数据库").clicked() {
                        *action = Some(Action::Tree(n.clone(), Intent::Open));
                        ui.close_menu()
                    }
                    if ui.button("刷新").clicked() {
                        *action = Some(Action::Tree(n.clone(), Intent::Refresh));
                        ui.close_menu()
                    }
                });
            }
            if !self.expanded(&n) {
                continue;
            }
            let Some(tables) = server.tables.get(db).map(TableList::as_slice) else {
                continue;
            };
            for view in [false, true] {
                let folder = Node::Folder(p.name.clone(), db.clone(), view);
                let folder_row = self.row(
                    ui,
                    &folder,
                    3,
                    if view { "视图" } else { "表" },
                    None,
                    action,
                );
                if !view && let Some(r) = folder_row {
                    r.context_menu(|ui| {
                        if ui.button("新建表…").clicked() {
                            *action = Some(Action::Tree(folder.clone(), Intent::Design));
                            ui.close_menu();
                        }
                        self.copy_menu(ui, &folder, action);
                    });
                }
                if !self.expanded(&folder) {
                    continue;
                }
                for t in tables.iter().filter(|t| t.view == view) {
                    let label = table_label(p.engine, t);
                    if !name_matches(&label, filter) {
                        continue;
                    }
                    let key = Node::Table(p.name.clone(), db.clone(), t.clone());
                    if let Some(r) = self.row(ui, &key, 4, &label, None, action) {
                        r.context_menu(|ui| {
                            if ui
                                .button(if view { "打开视图" } else { "打开表" })
                                .clicked()
                            {
                                *action = Some(Action::Tree(key.clone(), Intent::Open));
                                ui.close_menu()
                            }
                            if !view && ui.button("设计表…").clicked() {
                                *action = Some(Action::Tree(key.clone(), Intent::Design));
                                ui.close_menu();
                            }
                            if ui.button("新建查询    Ctrl+Q").clicked() {
                                *action = Some(Action::Tree(key.clone(), Intent::Query));
                                ui.close_menu()
                            }
                            if !view {
                                self.copy_menu(ui, &key, action);
                            }
                            if ui.button("复制对象名").clicked() {
                                ui.ctx().copy_text(t.sql(p.engine));
                                ui.close_menu()
                            }
                        });
                    }
                    if self.expanded(&key)
                        && let Some(cols) = server.columns.get(&(db.clone(), t.clone()))
                    {
                        for c in cols {
                            let id = ui.id().with((&key, &c.name));
                            let desc =
                                format!("{}{}   {}", if c.pk { "◆ " } else { "" }, c.name, c.kind);
                            let font = FontId::proportional(13.);
                            let galley = ui.painter().layout_no_wrap(
                                desc,
                                font,
                                if c.pk { BLUE } else { MUTED },
                            );
                            let (_, rect) = ui.allocate_space(vec2(102. + galley.size().x, 22.));
                            if ui.is_rect_visible(rect) {
                                ui.painter().galley(
                                    rect.left_center() + vec2(102., -galley.size().y / 2.),
                                    galley,
                                    MUTED,
                                );
                                let row = ui
                                    .interact(rect, id, Sense::click())
                                    .on_hover_text("双击复制字段名");
                                if self.double_click(&row, id) {
                                    ui.ctx().copy_text(c.name.clone());
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
