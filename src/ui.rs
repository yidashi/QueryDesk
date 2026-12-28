use crate::vault::{self, Store, WindowsVault};
use crate::{
    model::*,
    runtime::{Response, Worker, matches},
    tabs::Tabs,
};
use egui::*;
use std::path::PathBuf;
use zeroize::Zeroize;
mod groups;
mod name_search;
pub(crate) use name_search::{name_matches, name_search};
mod ssh_form;
use groups::{GroupForm, Groups};
pub(crate) mod icons;
pub(crate) mod popup;
mod table_selection;
mod transfer;
mod tree;
mod updates;
mod workspace;
use tree::{Browser, Intent, Node};
const BLUE: Color32 = Color32::from_rgb(26, 105, 189);
const INK: Color32 = Color32::from_rgb(35, 55, 78);
const MUTED: Color32 = Color32::from_rgb(90, 108, 130);
pub(crate) const GREEN: Color32 = Color32::from_rgb(21, 132, 107);
const PALE: Color32 = Color32::from_rgb(244, 247, 251);

#[cfg(test)]
thread_local! {
    static TEST_CONFIG: tempfile::TempDir = tempfile::tempdir().expect("test config dir");
}

#[cfg(test)]
fn config() -> anyhow::Result<PathBuf> {
    Ok(TEST_CONFIG.with(|dir| dir.path().join("connections.json")))
}

#[cfg(not(test))]
fn config() -> anyhow::Result<PathBuf> {
    Ok(dirs::config_dir()
        .ok_or_else(|| anyhow::anyhow!("找不到配置目录"))?
        .join("QueryDesk")
        .join("connections.json"))
}
fn load() -> anyhow::Result<Vec<Profile>> {
    let path = config()?;
    if !path.try_exists()? {
        return Ok(vec![]);
    }
    Ok(serde_json::from_slice(&std::fs::read(path)?)?)
}
// Serialize read/check/write across windows. Use a separate lock file because
// the two JSON files are replaced atomically and their handles change on save.
fn lock_config(items: &[Profile], groups: &Groups) -> anyhow::Result<std::fs::File> {
    let path = config()?.with_file_name("settings.lock");
    std::fs::create_dir_all(path.parent().unwrap())?;
    let lock = std::fs::File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)?;
    lock.try_lock()
        .map_err(|e| anyhow::anyhow!("暂时无法锁定连接配置，请稍后重试。{e}"))?;
    // Compare only persisted fields. In-memory passwords are skipped by serde.
    anyhow::ensure!(
        serde_json::to_vec(items)? == serde_json::to_vec(&load()?)? && groups == &Groups::load()?,
        "连接或分组已在其他窗口修改，未覆盖磁盘配置。请重新加载连接或重启后再试。"
    );
    Ok(lock)
}

fn save(items: &[Profile]) -> anyhow::Result<()> {
    write_json(config()?, items)
}
fn write_json(path: PathBuf, items: &(impl serde::Serialize + ?Sized)) -> anyhow::Result<()> {
    let base = path.parent().unwrap();
    std::fs::create_dir_all(base)?;
    let f = tempfile::NamedTempFile::new_in(base)?;
    serde_json::to_writer_pretty(f.as_file(), items)?;
    f.as_file().sync_all()?;
    f.persist(path)?;
    Ok(())
}
fn engine(e: Engine) -> &'static str {
    match e {
        Engine::MySql => "MySQL",
        Engine::SqlServer => "SQL Server",
        Engine::PostgreSql => "PostgreSQL",
        Engine::Sqlite => "SQLite",
        Engine::MariaDb => "MariaDB",
    }
}
fn primary(ui: &mut Ui, s: &str) -> ResponseWidget {
    ui.add(
        Button::new(RichText::new(s).color(Color32::WHITE))
            .fill(BLUE)
            .min_size(vec2(76., 28.)),
    )
}
type ResponseWidget = egui::Response;
fn logo(ui: &mut Ui, size: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    let p = ui.painter();
    for k in (0..3).rev() {
        let center = rect.left_top() + vec2(0.5, 0.22 + 0.25 * k as f32) * size;
        let r = vec2(0.405, 0.145) * size;
        p.rect_filled(
            Rect::from_min_size(center - vec2(r.x, 0.), vec2(2. * r.x, size * 0.115)),
            0.,
            color,
        );
        p.add(Shape::ellipse_filled(
            center + vec2(0., size * 0.11),
            r,
            color,
        ));
        p.add(Shape::ellipse_filled(center, r, Color32::WHITE));
        p.add(Shape::ellipse_filled(center, r * 0.81, color));
    }
}
fn password_field(ui: &mut Ui, value: &mut String, hint: &str, width: f32) {
    let mut out = TextEdit::singleline(value)
        .password(true)
        .margin(Margin::symmetric(9, 7))
        .hint_text(popup::hint(hint))
        .desired_width(width)
        .show(ui);
    // A later connection must never be able to undo back to this password.
    out.state.clear_undoer();
}
fn same_endpoint(a: &Profile, b: &Profile) -> bool {
    a.same_server(b) && a.database == b.database
}
struct Form {
    ssh_tab: bool,
    probing: bool,
    candidate: Option<String>,
    remember: bool,
    has_saved: bool,
    group: String,
    p: Profile,
    original: Option<usize>,
    waiting: Option<u64>,
    msg: String,
    ok: bool,
}
impl Drop for Form {
    fn drop(&mut self) {
        self.p.clear_secrets();
    }
}
impl Form {
    fn new(p: Profile, original: Option<usize>) -> Self {
        Self {
            p,
            original,
            ssh_tab: false,
            probing: false,
            candidate: None,
            group: String::new(),
            remember: false,
            has_saved: false,
            waiting: None,
            msg: String::new(),
            ok: false,
        }
    }
    fn duplicate(items: &[Profile], i: usize, groups: &Groups) -> Self {
        let source = &items[i];
        let mut p = source.clone();
        p.clear_secrets();
        let base = format!("{} - 副本", source.name);
        p.name.clone_from(&base);
        let mut number = 2;
        while items.iter().any(|item| item.name == p.name) {
            p.name = format!("{base} {number}");
            number += 1;
        }
        let mut f = Self::new(p, None);
        f.group = groups.group(&source.name);
        f
    }
    fn edit(items: &[Profile], i: usize, groups: &Groups) -> Self {
        let mut f = Self::new(items[i].clone(), Some(i));
        f.group = groups.group(&f.p.name);
        match WindowsVault.read(&f.p) {
            Ok(Some(_)) => {
                f.p.clear_secrets();
                f.has_saved = true;
                f.remember = true;
            }
            Ok(None) => {}
            Err(e) => f.msg = e.to_string(),
        }
        f
    }
    fn resolved(&self, items: &[Profile]) -> anyhow::Result<Profile> {
        if let Some(i) = self.original {
            anyhow::ensure!(
                items.get(i).is_some_and(|p| p.engine == self.p.engine),
                "已有连接不能更改数据库类型，请新建连接"
            );
        }
        let mut p = self.p.clone();
        p.host = p.host.trim().into();
        if p.engine == Engine::Sqlite {
            let path = std::path::Path::new(&p.host);
            anyhow::ensure!(
                path.is_absolute() && path.is_file(),
                "请选择已存在的 SQLite 数据库文件"
            );
            if p.name.trim().is_empty() {
                p.name = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
            }
            p.port = 0;
            p.ssh = Default::default();
            p.clear_secrets();
            p.user.clear();
            p.database = "main".into();
            p.insecure = false;
            return Ok(p);
        }
        p.ssh.host = p.ssh.host.trim().into();
        if !p.ssh.enabled {
            p.ssh_secret.zeroize();
        }
        if self.has_saved {
            let original = &items[self.original.unwrap()];
            anyhow::ensure!(same_endpoint(original, &p), "目标已改变，请重新输入密码");
            let secret = WindowsVault
                .read(original)?
                .ok_or_else(|| anyhow::anyhow!("保存的密码已不存在，请重新输入"))?;
            vault::restore(&mut p, &secret)?;
        }
        p.ssh.validate(&p.ssh_secret)?;
        Ok(p)
    }
    fn commit(&self, items: &mut Vec<Profile>, groups: &mut Groups) -> anyhow::Result<Profile> {
        let _lock = lock_config(items, groups)?;
        let mut p = self.resolved(items)?;
        if p.name.trim().is_empty() {
            p.name = format!("{}@{}:{}", p.user, p.host, p.port);
        }
        anyhow::ensure!(
            !items
                .iter()
                .enumerate()
                .any(|(i, s)| Some(i) != self.original && s.name == p.name),
            "连接名已存在，请换一个名称。"
        );
        anyhow::ensure!(
            !self.remember || !p.password.is_empty(),
            "请在「常规」中输入需要保存的数据库密码。"
        );
        let mut copy = items.clone();
        let mut next = groups.clone();
        let mut changes = Vec::new();
        let mut saved = p.clone();
        if self.remember {
            saved.clear_secrets();
        }
        if let Some(i) = self.original {
            let old = &items[i];
            next.remove(&old.name);
            if old.name != p.name || !same_endpoint(old, &p) {
                changes.push((old, None));
            }
            copy[i] = saved
        } else {
            copy.push(saved)
        }
        next.assign(&p.name, &self.group);
        let packed = self.remember.then(|| vault::pack(&p)).transpose()?;
        changes.push((&p, packed.as_ref().map(|s| s.as_str())));
        vault::transaction(&WindowsVault, &changes, || groups.persist(next, &copy))?;
        *items = copy;
        Ok(p)
    }
    fn general_ui(&mut self, ui: &mut Ui, ctx: &Context, groups: &Groups, previous: &Profile) {
        use popup::{input, label};
        let width = ui.available_width();
        ScrollArea::vertical()
            .id_salt("credentials")
            .max_height((ctx.screen_rect().height() - 306.).max(180.))
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = vec2(15., 5.);
                ui.columns(2, |panes| {
                    label(&mut panes[0], "连接名");
                    panes[0].add(input(&mut self.p.name, "例如  本地开发"));
                    label(&mut panes[1], "分组");
                    groups.select(&mut panes[1], &mut self.group);
                });
                ui.add_space(3.);
                if self.p.engine == Engine::Sqlite {
                    label(ui, "SQLite 数据库文件");
                    ui.horizontal(|ui| {
                        let field = input(&mut self.p.host, "已有 .db 或 .sqlite 文件的绝对路径");
                        #[cfg(windows)]
                        let field = field.desired_width(width - 102.);
                        ui.add(field);
                        #[cfg(windows)]
                        if ui.button("浏览…").clicked()
                            && let Some(file) = rfd::FileDialog::new()
                                .set_title("选择 SQLite 数据库")
                                .pick_file()
                        {
                            self.p.host = file.display().to_string();
                        }
                    });
                    ui.weak("直接打开本地数据库，无需服务器或密码。");
                    return;
                }
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(width - 126.);
                        label(ui, "主机 / IP");
                        ui.add(input(&mut self.p.host, "localhost"));
                    });
                    ui.vertical(|ui| {
                        ui.set_width(109.);
                        label(ui, "端口");
                        ui.add_sized(
                            [109., 31.],
                            DragValue::new(&mut self.p.port).range(1..=65535),
                        );
                    });
                });
                ui.add_space(3.);
                ui.columns(2, |panes| {
                    label(&mut panes[0], "用户名");
                    panes[0].add(input(&mut self.p.user, "登录账号"));
                    label(&mut panes[1], "初始数据库");
                    let hint = if self.p.engine == Engine::PostgreSql {
                        "默认 postgres"
                    } else {
                        "可选"
                    };
                    panes[1].add(input(&mut self.p.database, hint));
                });
                ui.add_space(3.);
                label(ui, "密码");
                if !same_endpoint(previous, &self.p) {
                    self.has_saved = false;
                    self.p.password.zeroize();
                }
                password_field(
                    ui,
                    &mut self.p.password,
                    if self.has_saved {
                        "已保存，留空沿用原密码"
                    } else {
                        "请输入密码"
                    },
                    f32::INFINITY,
                );
                ui.horizontal_wrapped(|ui| {
                    self.remember_ui(ui);
                    ui.separator();
                    ui.checkbox(
                        &mut self.p.insecure,
                        if self.p.engine != Engine::SqlServer {
                            "关闭 TLS"
                        } else {
                            "信任服务器证书"
                        },
                    );
                    if self.p.insecure {
                        ui.colored_label(
                            Color32::from_rgb(172, 87, 14),
                            if self.p.engine != Engine::SqlServer {
                                "数据库 TLS 已关闭"
                            } else {
                                "不验证服务器证书"
                            },
                        );
                    } else {
                        ui.colored_label(GREEN, "TLS 证书验证已启用");
                    }
                });
                if previous.insecure != self.p.insecure {
                    self.has_saved = false;
                    self.p.password.zeroize();
                }
            });
    }
    fn show(
        &mut self,
        ctx: &Context,
        worker: &mut Worker,
        items: &mut Vec<Profile>,
        groups: &mut Groups,
        blocked: bool,
    ) -> Option<Action> {
        let mut action = None;
        let mut previous = self.p.clone();
        use popup::{Popup, button};
        let e = self.p.engine;
        let mode = if self.original.is_some() {
            "编辑"
        } else {
            "新建"
        };
        let title = format!("{mode} {} 连接", engine(e));
        let icon = icons::Icon::Database(e);
        let caption = if e == Engine::Sqlite {
            "选择本机数据库文件"
        } else {
            "配置数据库服务器与登录方式"
        };
        let result =
            Popup::new(&title, caption, icon, 508.).show(ctx, Id::new("connection"), |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.ssh_tab, false, "常规");
                    if self.p.engine != Engine::Sqlite {
                        ui.selectable_value(&mut self.ssh_tab, true, "SSH 隧道");
                    }
                    if self.p.ssh.enabled {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.colored_label(GREEN, "●  已启用 SSH");
                        });
                    }
                });
                if self.ssh_tab {
                    self.ssh_ui(ui, ctx, worker);
                } else {
                    self.general_ui(ui, ctx, groups, &previous);
                }
                if previous != self.p {
                    self.settings_changed(&previous);
                    self.msg.clear();
                    self.waiting = None;
                    self.ok = false;
                }
                previous.clear_secrets();
                popup::feedback(ui, &self.msg, self.ok);
                popup::divider(ui);
                let valid = !self.p.host.trim().is_empty()
                    && (self.p.engine == Engine::Sqlite
                        || (!self.p.user.trim().is_empty() && self.p.port > 0));
                ui.horizontal(|ui| {
                    if button(ui, "测试连接", None, valid && self.waiting.is_none()) {
                        self.ok = false;
                        match self
                            .resolved(items)
                            .map_err(|e| e.to_string())
                            .and_then(|p| worker.send(ctx, p, Job::Test))
                        {
                            Ok(id) => {
                                self.waiting = Some(id);
                                self.msg = "正在测试…".into()
                            }
                            Err(e) => self.msg = e,
                        }
                    }
                    if self.waiting.is_some() {
                        ui.spinner();
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let connect = button(ui, "连接", Some(BLUE), valid);
                        let store = button(ui, "保存", None, valid && !blocked);
                        if button(ui, "取消", None, true) {
                            action = Some(Action::Dismiss);
                        }
                        if store || connect {
                            if blocked {
                                self.msg = "配置读取失败，请先恢复配置后再保存或连接".into();
                                self.ok = false;
                            } else {
                                match self.commit(items, groups) {
                                    Ok(p) => {
                                        action = Some(if connect {
                                            Action::Connect(p)
                                        } else {
                                            Action::Dismiss
                                        })
                                    }
                                    Err(e) => {
                                        self.msg = e.to_string();
                                        self.ok = false;
                                    }
                                }
                            }
                        }
                    });
                });
            });
        if result {
            action = Some(Action::Dismiss);
        }
        action
    }
}
enum Action {
    SelectTables(String, String),
    CopyTable(Node),
    PasteTable(Node),
    OpenSaved(usize),
    Forget(usize),
    Move(usize, String),
    Group(Option<String>, bool),
    Tree(Node, Intent),
    Disconnect(String),
    New(Engine, String),
    DuplicateConnection(usize),
    ReloadConnections,
    Edit(usize),
    Delete(usize),
    Connect(Profile),
    Open(Table),
    Design(Option<Table>),
    Query(Option<Table>),
    Refresh,
    Dismiss,
}
impl Browser {
    fn table_row(&self, ui: &mut Ui, t: &Table, resp: egui::Response, action: &mut Option<Action>) {
        if !ui.input(|i| i.modifiers.command || i.modifiers.shift)
            && self.double_click(
                &resp,
                ui.id().with(("object", &self.p.name, &self.p.database, t)),
            )
        {
            *action = Some(Action::Open(t.clone()))
        }
        resp.context_menu(|ui| {
            if ui
                .button(if t.view { "打开视图" } else { "打开表" })
                .clicked()
            {
                *action = Some(Action::Open(t.clone()));
                ui.close_menu()
            }
            if !t.view && ui.button("设计表…").clicked() {
                *action = Some(Action::Design(Some(t.clone())));
                ui.close_menu();
            }
            if ui.button("新建查询    Ctrl+Q").clicked() {
                *action = Some(Action::Query(Some(t.clone())));
                ui.close_menu()
            }
            if !t.view {
                self.copy_menu(
                    ui,
                    &Node::Table(self.p.name.clone(), self.p.database.clone(), t.clone()),
                    action,
                );
            }
            if ui.button("复制对象名").clicked() {
                ui.ctx().copy_text(t.sql(self.p.engine));
                ui.close_menu()
            }
        });
    }
}
pub struct App {
    updates: updates::Updates,
    groups: Groups,
    group_form: Option<GroupForm>,
    transfer: Option<transfer::CopyDialog>,
    forget: Option<usize>,
    notice: String,
    w: Worker,
    items: Vec<Profile>,
    config_error: String,
    browser: Browser,
    tabs: Tabs,
    form: Option<Form>,
    delete: Option<usize>,
    objects: bool,
    details: bool,
    exit: bool,
    allow_close: bool,
}
impl App {
    pub fn new() -> Self {
        let (items, mut config_error) = match load() {
            Ok(items) => (items, String::new()),
            Err(e) => (vec![], format!("配置读取失败，已暂停保存  {e}")),
        };
        let groups = Groups::load().unwrap_or_else(|e| {
            config_error = format!("无法读取分组，已暂停保存  {e}");
            Groups::default()
        });
        Self {
            updates: updates::Updates::new(),
            groups,
            group_form: None,
            transfer: None,
            forget: None,
            notice: String::new(),
            w: Worker::default(),
            items,
            config_error,
            browser: Browser::default(),
            tabs: Tabs::default(),
            form: None,
            delete: None,
            objects: false,
            details: true,
            exit: false,
            allow_close: false,
        }
    }
    fn action(&mut self, a: Action, ctx: &Context) {
        let b = &mut self.browser;
        self.notice.clear();
        match a {
            Action::SelectTables(s, d) => b.select_all_tables(s, d),
            Action::CopyTable(node) => {
                if let Some(copy) = b.table_copy(&node) {
                    let label = if copy.tables.len() == 1 {
                        copy.text.clone()
                    } else {
                        format!("{} 张表", copy.tables.len())
                    };
                    self.notice = format!(
                        "已复制  {} / {} / {label}    请选择目标数据库，按 Ctrl+V 粘贴",
                        copy.server, copy.database
                    );
                    ctx.copy_text(copy.text.clone());
                    b.copied = Some(copy);
                }
            }
            Action::PasteTable(node) => {
                self.transfer = b.paste(&node);
                if self.transfer.is_none() {
                    b.error = Some((String::new(), "请重新连接并复制源表".into()));
                }
            }
            Action::OpenSaved(i) => {
                let mut p = self.items[i].clone();
                if p.engine != Engine::Sqlite && p.password.is_empty() {
                    match WindowsVault.read(&p) {
                        Ok(Some(password)) => {
                            if let Err(e) = vault::restore(&mut p, &password) {
                                b.error = Some((p.name.clone(), e.to_string()));
                                return;
                            }
                        }
                        Ok(None) => {
                            self.form = Some(Form::edit(&self.items, i, &self.groups));
                            return;
                        }
                        Err(e) => {
                            b.error = Some((p.name.clone(), e.to_string()));
                            return;
                        }
                    }
                }
                self.action(Action::Connect(p), ctx);
            }
            Action::Forget(i) => self.forget = Some(i),
            Action::Group(old, remove) => {
                if self.config_error.is_empty() {
                    self.group_form = Some(GroupForm::new(old, remove))
                }
            }
            Action::Move(i, name) => {
                if self.config_error.is_empty() {
                    let mut next = self.groups.clone();
                    next.assign(&self.items[i].name, &name);
                    match lock_config(&self.items, &self.groups).and_then(|_lock| next.write()) {
                        Ok(()) => self.groups = next,
                        Err(e) => b.error = Some((self.items[i].name.clone(), e.to_string())),
                    }
                }
            }
            Action::New(e, group) => {
                let mut form = Form::new(
                    Profile {
                        engine: e,
                        port: e.port(),
                        host: if e == Engine::Sqlite {
                            String::new()
                        } else {
                            "localhost".into()
                        },
                        ..Default::default()
                    },
                    None,
                );
                form.group = group;
                self.form = Some(form);
            }
            Action::ReloadConnections => {
                match load().and_then(|items| Ok((items, Groups::load()?))) {
                    Ok((items, groups)) => {
                        self.items = items;
                        self.groups = groups;
                        self.config_error.clear();
                        self.notice = format!("已加载 {} 个连接", self.items.len());
                    }
                    Err(e) => self.config_error = format!("无法读取连接配置，已暂停保存  {e}"),
                }
            }
            Action::DuplicateConnection(i) => {
                self.form = Some(Form::duplicate(&self.items, i, &self.groups));
            }
            Action::Edit(i) => self.form = Some(Form::edit(&self.items, i, &self.groups)),
            Action::Delete(i) => {
                if self.config_error.is_empty() {
                    self.delete = Some(i)
                }
            }
            Action::Dismiss => self.form = None,
            Action::Connect(p) => {
                self.form = None;
                self.objects = true;
                b.connect(p, &mut self.w, ctx);
            }
            Action::Refresh => b.refresh(&mut self.w, ctx),
            Action::Disconnect(name) => b.disconnect(&name),
            Action::Tree(node, intent) => {
                b.object_focus = intent == Intent::Select;
                if let Node::Server(name) = &node
                    && intent == Intent::Open
                {
                    b.set_open(&Node::Group(self.groups.group(name)), true);
                }
                if self.tabs.is_empty() {
                    self.objects = true;
                }
                if let Some(next) = b.interact(
                    node,
                    intent,
                    &self.items,
                    &mut self.w,
                    ctx,
                    &mut self.objects,
                ) {
                    self.action(next, ctx)
                }
            }
            Action::Design(t) => {
                if b.connected() && !b.p.database.is_empty() && t.as_ref().is_none_or(|t| !t.view) {
                    self.objects = false;
                    self.tabs.design(b.p.clone(), t, &mut self.w, ctx);
                }
            }
            Action::Open(t) => {
                self.objects = false;
                self.tabs.open_table(b.p.clone(), t, &mut self.w, ctx)
            }
            Action::Query(t) => {
                let from_browser = self.objects || self.tabs.is_empty() || b.object_focus;
                let (p, table) = if t.is_none()
                    && from_browser
                    && let Some(Node::Server(name)) = &b.selected
                {
                    if let Some(server) = b.sessions.get(name).filter(|s| s.databases.is_some()) {
                        let target = if b.p.name == *name {
                            &b.p
                        } else {
                            &server.profile
                        };
                        (target.clone(), None)
                    } else {
                        if let Some(i) = self.items.iter().position(|p| &p.name == name) {
                            self.form = Some(Form::edit(&self.items, i, &self.groups));
                        }
                        return;
                    }
                } else if t.is_some() || from_browser {
                    let table = t.or_else(|| match &b.selected {
                        Some(Node::Table(_, _, table))
                            if b.has_object_list()
                                && table.view == b.view
                                && b.tables().contains(table) =>
                        {
                            Some(table.clone())
                        }
                        _ => None,
                    });
                    (b.p.clone(), table)
                } else {
                    self.tabs
                        .active()
                        .map(|(p, t)| (p.clone(), t.cloned()))
                        .unwrap_or((b.p.clone(), None))
                };
                if p.name.is_empty() {
                    ctx.memory_mut(|m| m.open_popup(workspace::engine_menu_id()));
                    return;
                }
                let sql = table
                    .map(|t| format!("SELECT * FROM {};", t.sql(p.engine)))
                    .unwrap_or_default();
                b.object_focus = false;
                self.objects = false;
                self.tabs.open_query(p, sql)
            }
        }
    }
}
#[cfg(not(windows))]
impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        // egui-winit applies the restored size after creating the window. Maximize only afterwards.
        if ctx.cumulative_pass_nr() == 0 {
            ctx.send_viewport_cmd(ViewportCommand::Maximized(true));
        }
        self.draw(ctx)
    }
}
impl App {
    pub(crate) fn draw(&mut self, ctx: &Context) {
        self.updates.poll(ctx);
        while let Some(r) = self.w.poll() {
            if let Some(d) = self.transfer.as_mut().filter(|d| matches(d.waiting, r.id)) {
                d.receive(r, &mut self.browser, &mut self.w, ctx)
            } else if self.browser.expects(r.id) {
                self.browser.receive(r, &mut self.w, ctx)
            } else if let Some(f) = self.form.as_mut().filter(|f| matches(f.waiting, r.id)) {
                f.receive(r);
            } else {
                if let Ok(Reply::Structure(defs, _)) = &r.result
                    && let Some((profile, table)) = self.tabs.structure_target(r.id)
                    && let Some(server) = self.browser.sessions.get_mut(&profile.name)
                    && profile.same_server(&server.profile)
                {
                    let key = Node::Table(
                        profile.name.clone(),
                        profile.database.clone(),
                        table.clone(),
                    );
                    self.browser.pending.remove(&key);
                    server.columns.insert(
                        (profile.database.clone(), table.clone()),
                        defs.iter().map(|d| d.column.clone()).collect(),
                    );
                }
                self.tabs.receive(r, &mut self.w, ctx)
            }
        }
        if ctx.input(|i| i.viewport().close_requested())
            && !self.allow_close
            && (self.w.pending > 0 || !self.tabs.is_empty())
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.exit = true
        }
        if ctx.input(|i| i.pointer.any_click()) {
            self.browser.object_focus = false;
        }
        let shortcuts = self.form.is_none()
            && !self.updates.visible
            && self.transfer.is_none()
            && self.delete.is_none()
            && self.group_form.is_none()
            && self.forget.is_none()
            && !self.tabs.modal()
            && !self.exit;
        let mut a = None;
        if shortcuts {
            if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Q)) {
                a = Some(Action::Query(None))
            }
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F8)) {
                self.objects = !self.objects;
                self.browser.object_focus = false;
            }
            if (self.objects || self.tabs.is_empty())
                && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F5))
            {
                a = Some(Action::Refresh)
            }
        }
        if shortcuts && let Some(key) = self.browser.copy_keys(ctx) {
            a = Some(key);
        }
        let shortcuts = shortcuts
            && !matches!(
                a,
                Some(Action::CopyTable(_) | Action::PasteTable(_) | Action::SelectTables(..))
            );
        self.toolbar(ctx, &mut a);
        TopBottomPanel::bottom("status")
            .frame(
                Frame::new()
                    .fill(PALE)
                    .inner_margin(Margin::symmetric(12, 4)),
            )
            .show(ctx, |ui| {
                let p = if self.objects || self.tabs.is_empty() {
                    &self.browser.p
                } else {
                    self.tabs
                        .active()
                        .map(|(p, _)| p)
                        .unwrap_or(&self.browser.p)
                };
                ui.horizontal(|ui| {
                    if p.name.is_empty() {
                        ui.colored_label(GREEN, "●  就绪");
                        ui.separator();
                        ui.weak(format!("{} 个连接", self.items.len()))
                            .on_hover_ui(|ui| {
                                if let Ok(path) = config() {
                                    ui.label(format!("连接配置  {}", path.display()));
                                }
                            });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.weak("Ctrl+Q  新建查询");
                        });
                    } else {
                        ui.colored_label(BLUE, engine(p.engine));
                        ui.separator();
                        if p.engine == Engine::Sqlite {
                            ui.add(Label::new(&p.host).truncate());
                        } else {
                            ui.label(format!(
                                "{}  ·  {}@{}   /   {}",
                                p.name,
                                p.user,
                                p.address(),
                                p.database
                            ));
                        }
                        if p.insecure {
                            ui.colored_label(
                                Color32::from_rgb(175, 90, 5),
                                if p.engine != Engine::SqlServer {
                                    "数据库 TLS 已关闭"
                                } else {
                                    "未验证证书"
                                },
                            );
                        }
                    }
                });
            });
        SidePanel::left("navigation")
            .default_width(261.)
            .frame(
                Frame::new()
                    .fill(Color32::from_rgb(249, 251, 253))
                    .inner_margin(9),
            )
            .width_range(175.0..=490.0)
            .show(ctx, |ui| {
                self.browser.tree(ui, &self.items, &self.groups, &mut a);
            });
        CentralPanel::default().show(ctx, |ui| {
            if !self.notice.is_empty() {
                ui.colored_label(GREEN, &self.notice);
            }
            if !self.config_error.is_empty() {
                ui.colored_label(Color32::DARK_RED, &self.config_error);
            }
            if let Some((name, error)) = &self.browser.error {
                let close = ui
                    .horizontal_wrapped(|ui| {
                        let close = ui.button("关闭").clicked();
                        if let Some(i) = self.items.iter().position(|p| &p.name == name)
                            && ui.button("编辑连接").clicked()
                        {
                            a = Some(Action::Edit(i))
                        }
                        ui.colored_label(Color32::DARK_RED, format!("{name}  ·  {error}"));
                        close
                    })
                    .inner;
                if close {
                    self.browser.error = None;
                }
                ui.separator();
            }
            if (self.browser.has_object_list() || !self.tabs.is_empty())
                && self.tabs.bar(ui, &mut self.objects, shortcuts)
            {
                self.browser.object_focus = false;
            }
            if self.objects || self.tabs.is_empty() {
                self.home(ui, &mut a, shortcuts)
            } else {
                self.tabs
                    .show(ui, &mut self.w, shortcuts, |p| self.browser.catalog(p))
            }
        });
        if let Some(f) = &mut self.form {
            let before = f.original.map(|i| (i, self.items[i].clone()));
            a = f.show(
                ctx,
                &mut self.w,
                &mut self.items,
                &mut self.groups,
                !self.config_error.is_empty(),
            );
            if matches!(a, Some(Action::Dismiss | Action::Connect(_)))
                && let Some((i, old)) = before
                && self.items[i] != old
            {
                self.browser.disconnect(&old.name);
            }
        }
        if let Some(form) = &mut self.group_form
            && form.show(ctx, &self.items, &mut self.groups)
        {
            self.group_form = None
        }
        if let Some(d) = &mut self.transfer
            && d.show(ctx, &mut self.w)
        {
            self.transfer = None;
        }
        if let Some(i) = self.forget {
            match popup::confirm(
                ctx,
                "forget-password",
                "忘记密码",
                &self.items[i].name,
                "将清除这条连接在本机保存的密码。已打开的标签仍可使用本次会话。",
                "清除密码",
            ) {
                popup::Choice::Ok => {
                    match WindowsVault.change(&self.items[i], None) {
                        Ok(()) => {
                            self.items[i].clear_secrets();
                            self.browser.disconnect(&self.items[i].name);
                            self.notice = "已清除密码".into();
                        }
                        Err(e) => {
                            self.browser.error = Some((self.items[i].name.clone(), e.to_string()))
                        }
                    }
                    self.forget = None;
                }
                popup::Choice::Cancel => self.forget = None,
                _ => {}
            }
        }
        if let Some(i) = self.delete {
            match popup::confirm(
                ctx,
                "delete",
                "删除连接",
                &self.items[i].name,
                "这会移除本机的连接配置和保存的密码。服务器上的数据库和数据会保留，已打开的标签仍可使用。",
                "删除连接",
            ) {
                popup::Choice::Ok => {
                    let mut copy = self.items.clone();
                    let p = copy.remove(i);
                    let mut next = self.groups.clone();
                    next.remove(&p.name);
                    match lock_config(&self.items, &self.groups).and_then(|_lock| {
                        vault::transaction(&WindowsVault, &[(&p, None)], || {
                            self.groups.persist(next, &copy)
                        })
                    }) {
                        Ok(()) => {
                            self.items = copy;
                            self.browser.disconnect(&p.name);
                        }
                        Err(e) => {
                            self.browser.error = Some((self.items[i].name.clone(), e.to_string()))
                        }
                    }
                    self.delete = None;
                }
                popup::Choice::Cancel => self.delete = None,
                _ => {}
            }
        }
        if !self.exit
            && self
                .updates
                .dialog(ctx, self.w.pending > 0, !self.tabs.is_empty())
        {
            self.allow_close = true;
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        if self.exit {
            match popup::confirm(
                ctx,
                "quit",
                "退出 QueryDesk",
                "即将关闭本次会话",
                "未保存的查询、表设计草稿和查询历史会丢失。正在执行的数据库操作可能仍会生效。",
                "退出",
            ) {
                popup::Choice::Ok => {
                    self.allow_close = true;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
                popup::Choice::Cancel => self.exit = false,
                _ => {}
            }
        }
        self.browser.finish_click(ctx);
        if let Some(a) = a {
            self.action(a, ctx);
            ctx.request_repaint();
        }
    }
}

#[cfg(all(windows, test))]
impl App {
    pub(crate) fn seed_draft(&mut self) {
        self.objects = false;
        self.tabs.open_query(
            Profile {
                name: "渲染测试".into(),
                database: "demo".into(),
                ..Default::default()
            },
            "SELECT '查询草稿' AS message;".into(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn frame(ctx: &Context, app: &mut App, key: Option<Key>) {
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1150., 730.))),
            ..Default::default()
        };
        if let Some(key) = key {
            input.modifiers = Modifiers::COMMAND;
            input.events.push(Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::COMMAND,
            });
        }
        let _ = ctx.run(input, |ctx| app.draw(ctx));
    }
    #[test]
    fn grouped_profiles_round_trip_without_passwords() {
        #[cfg(windows)]
        let _guard = vault::TEST_STORE.lock().unwrap();
        let mut app = App::new();
        let mut form = Form::new(
            Profile {
                name: format!("开发1-{:?}", std::time::SystemTime::now()),
                user: "example".into(),
                password: "synthetic-test-value".into(),
                ..Default::default()
            },
            None,
        );
        form.group = "测试".into();
        form.commit(&mut app.items, &mut app.groups).unwrap();
        let mut second = App::new();
        assert_eq!(second.groups.group(&second.items[0].name), "测试");
        assert!(second.items[0].password.is_empty());
        second.action(Action::Move(0, "".into()), &Context::default());
        assert!(App::new().groups.group(&form.p.name).is_empty());
        assert!(App::new().groups.0.contains_key("测试"));
    }
    #[cfg(windows)]
    #[test]
    fn windows_remember_and_forget_on_reopen() -> anyhow::Result<()> {
        let _guard = vault::TEST_STORE.lock().unwrap();
        let unique = format!("qd-synthetic-{:?}", std::time::SystemTime::now());
        let p = Profile {
            name: unique,
            user: "synthetic".into(),
            host: "example.invalid".into(),
            ..Default::default()
        };
        let result = (|| -> anyhow::Result<()> {
            let mut app = App::new();
            let mut f = Form::new(p.clone(), None);
            f.p.password = "credential-for-testing".into();
            f.remember = true;
            f.commit(&mut app.items, &mut app.groups)?;
            let mut reopened = App::new();
            anyhow::ensure!(reopened.items[0].password.is_empty());
            let mut edit = Form::edit(&reopened.items, 0, &reopened.groups);
            anyhow::ensure!(edit.has_saved && edit.remember && edit.p.password.is_empty());
            anyhow::ensure!(edit.resolved(&reopened.items)?.password == "credential-for-testing");
            edit.p.insecure = true;
            anyhow::ensure!(edit.resolved(&reopened.items).is_err());
            edit.p.insecure = false;
            edit.remember = false;
            edit.commit(&mut reopened.items, &mut reopened.groups)?;
            anyhow::ensure!(WindowsVault.read(&p)?.is_none());
            Ok(())
        })();
        WindowsVault.change(&p, None)?;
        result
    }
    #[cfg(windows)]
    #[test]
    fn windows_remembers_ssh_and_database_without_saving_plaintext() -> anyhow::Result<()> {
        let _guard = vault::TEST_STORE.lock().unwrap();
        let p = Profile {
            name: format!("qd-ssh-synthetic-{:?}", std::time::SystemTime::now()),
            user: "example".into(),
            host: "db.invalid".into(),
            ssh: Ssh {
                enabled: true,
                host: "ssh.invalid".into(),
                user: "tester".into(),
                fingerprint: "SHA256:fixture".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        let result = (|| -> anyhow::Result<()> {
            let mut app = App::new();
            let mut form = Form::new(p.clone(), None);
            form.p.password = "test-db-secret".into();
            form.p.ssh_secret = "test-ssh-secret".into();
            form.remember = true;
            form.commit(&mut app.items, &mut app.groups)?;
            let config = std::fs::read_to_string(config()?)?;
            anyhow::ensure!(!config.contains("-secret"));
            let mut reopened = App::new();
            let mut edit = Form::edit(&reopened.items, 0, &reopened.groups);
            anyhow::ensure!(
                edit.has_saved && edit.p.password.is_empty() && edit.p.ssh_secret.is_empty()
            );
            edit.p.ssh_secret = "new-ssh-secret".into();
            edit.commit(&mut reopened.items, &mut reopened.groups)?;
            let mut second = Form::edit(&reopened.items, 0, &reopened.groups);
            let resolved = second.resolved(&reopened.items)?;
            anyhow::ensure!(
                resolved.password == "test-db-secret" && resolved.ssh_secret == "new-ssh-secret"
            );
            second.p.ssh.host = "another.invalid".into();
            anyhow::ensure!(second.resolved(&reopened.items).is_err());
            second.p.ssh.host = p.ssh.host.clone();
            second.remember = false;
            second.commit(&mut reopened.items, &mut reopened.groups)?;
            anyhow::ensure!(WindowsVault.read(&p)?.is_none());
            Ok(())
        })();
        WindowsVault.change(&p, None)?;
        result
    }
    #[test]
    fn query_hotkey_respects_active_database_and_dialog() {
        let ctx = Context::default();
        let mut app = App::new();
        app.items.clear();
        app.browser.p = Profile {
            name: "dev".into(),
            database: "sales".into(),
            ..Default::default()
        };

        frame(&ctx, &mut app, Some(Key::Q));
        assert_eq!(app.tabs.active().unwrap().0.database, "sales");
        frame(&ctx, &mut app, None);
        frame(&ctx, &mut app, Some(Key::W));
        assert!(app.tabs.is_empty());
        app.action(Action::New(Engine::SqlServer, String::new()), &ctx);
        frame(&ctx, &mut app, Some(Key::Q));
        assert!(app.tabs.is_empty());
        assert_eq!(app.form.as_ref().unwrap().p.port, 1433);
    }
}

#[cfg(test)]
mod tree_click_tests;
