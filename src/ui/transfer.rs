use super::*;
use popup::{Choice, Popup};
use std::sync::Arc;

use std::collections::{HashMap, HashSet};
mod panel;
#[cfg(test)]
mod tests;

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
enum Phase {
    Edit,
    Checking,
    Running(usize),
    Finished,
}

pub(super) struct Item {
    from: Table,
    pub to: Table,
    include: bool,
    issue: Option<String>,
    rows: Option<u64>,
}
pub(super) struct CopyDialog {
    pub source: Profile,
    pub target: Profile,
    pub items: Vec<Item>,
    data: bool,
    progress: Arc<Progress>,
    pub waiting: Option<u64>,
    phase: Phase,
    existing: HashSet<(String, String)>,
    error: String,
    reveal: Option<usize>,
}
impl Browser {
    pub fn copy_menu(&self, ui: &mut Ui, node: &Node, action: &mut Option<Action>) {
        if matches!(node,Node::Table(s,..)|Node::Database(s,..)|Node::Folder(s,..) if self.sessions.get(s).is_some_and(|v|!v.profile.engine.supports_design_and_copy()))
        {
            return;
        }
        let count = match node {
            Node::Table(s, d, _) if self.selection.contains(node) => self.selection.count(s, d),
            _ => 1,
        };
        let label = if count > 1 {
            format!("复制 {count} 张表    Ctrl+C")
        } else {
            "复制表    Ctrl+C".to_owned()
        };
        if matches!(node,Node::Table(_,_,t) if !t.view) && ui.button(label).clicked() {
            *action = Some(Action::CopyTable(node.clone()));
            ui.close_menu();
        }
        if ui
            .add_enabled(self.copied.is_some(), Button::new("粘贴表…    Ctrl+V"))
            .on_disabled_hover_text("请先复制源表")
            .clicked()
        {
            *action = Some(Action::PasteTable(node.clone()));
            ui.close_menu();
        }
    }
    pub fn copy_keys(&self, ctx: &Context) -> Option<Action> {
        if !self.p.engine.supports_design_and_copy()
            || !self.object_focus
            || ctx.wants_keyboard_input()
            || ctx.memory(|m| m.any_popup_open())
        {
            return None;
        }
        let node = self.selected.as_ref()?;
        if let Node::Table(s, d, t) = node
            && !t.view
            && ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::A))
        {
            return Some(Action::SelectTables(s.clone(), d.clone()));
        }
        let (copy, paste) = ctx.input(|i| {
            let shortcut = |key| i.modifiers.command && !i.modifiers.shift && i.key_pressed(key);
            let paste = i.events.iter().find_map(|e| {
                if let Event::Paste(s) = e {
                    Some(s)
                } else {
                    None
                }
            });
            (
                i.events.contains(&Event::Copy) || shortcut(Key::C),
                if let Some(s) = paste {
                    self.copied
                        .as_ref()
                        .is_some_and(|c| c.text == s.replace("\r\n", "\n"))
                } else {
                    shortcut(Key::V)
                },
            )
        });
        if copy && matches!(node,Node::Table(_,_,t) if !t.view) {
            return Some(Action::CopyTable(node.clone()));
        }
        if paste
            && self.copied.is_some()
            && matches!(
                node,
                Node::Database(..) | Node::Folder(_, _, false) | Node::Table(..)
            )
        {
            return Some(Action::PasteTable(node.clone()));
        }
        None
    }
    fn profile_at(&self, server: &str, db: &str) -> Option<Profile> {
        let session = self.sessions.get(server)?;
        if !session.databases.as_ref()?.iter().any(|name| name == db) {
            return None;
        }
        let mut p = session.profile.clone();
        p.database = db.to_owned();
        Some(p)
    }
    pub fn paste(&self, node: &Node) -> Option<CopyDialog> {
        let clip = self.copied.as_ref()?;
        let source = self.profile_at(&clip.server, &clip.database)?;
        let (s, d) = match node {
            Node::Database(s, d) | Node::Folder(s, d, false) | Node::Table(s, d, _) => (s, d),
            _ => return None,
        };
        let target = self.profile_at(s, d)?;
        let cached = self
            .sessions
            .get(s)?
            .tables
            .get(d)
            .map_or(&[][..], TableList::as_slice);
        Some(CopyDialog::new(source, target, &clip.tables, cached))
    }
}

fn key(table: &Table) -> (String, String) {
    (table.schema.to_lowercase(), table.name.to_lowercase())
}
fn suggested_name(name: &str, index: usize, engine: Engine) -> String {
    let suffix = if index == 1 {
        "_copy".into()
    } else {
        format!("_copy{index}")
    };
    let mut remaining = if engine == Engine::MySql { 64 } else { 128 } - suffix.len();
    let mut out = String::new();
    for c in name.chars() {
        let n = if engine == Engine::MySql {
            1
        } else {
            c.len_utf16()
        };
        if n > remaining {
            break;
        }
        out.push(c);
        remaining -= n;
    }
    out + &suffix
}

impl CopyDialog {
    fn new(source: Profile, target: Profile, tables: &[Table], catalog: &[Table]) -> Self {
        let existing = catalog.iter().map(key).collect::<HashSet<_>>();
        let mut items = tables
            .iter()
            .map(|from| {
                let mut to = from.clone();
                if target.engine == Engine::MySql {
                    to.schema = target.database.clone();
                }
                Item {
                    from: from.clone(),
                    to,
                    include: true,
                    issue: None,
                    rows: None,
                }
            })
            .collect::<Vec<_>>();
        // A suggested suffix must not take another source table's natural name.
        let mut reserved = existing.clone();
        reserved.extend(items.iter().map(|item| key(&item.to)));
        for item in &mut items {
            if existing.contains(&key(&item.to)) {
                for index in 1.. {
                    item.to.name = suggested_name(&item.from.name, index, target.engine);
                    if reserved.insert(key(&item.to)) {
                        break;
                    }
                }
            }
        }
        let mut dlg = Self {
            source,
            target,
            items,
            data: true,
            progress: Default::default(),
            waiting: None,
            phase: Phase::Edit,
            existing,
            error: String::new(),
            reveal: None,
        };
        dlg.check();
        dlg
    }
    fn set_catalog(&mut self, tables: &[Table]) {
        self.existing = tables.iter().map(key).collect();
        self.check();
    }
    fn next(&self, start: usize) -> Option<usize> {
        self.items
            .iter()
            .enumerate()
            .skip(start)
            .find(|(_, x)| x.include && x.rows.is_none())
            .map(|(i, _)| i)
    }
    fn valid(&self) -> bool {
        self.next(0).is_some() && self.items.iter().all(|x| x.issue.is_none())
    }
    fn check(&mut self) {
        let mut seen = HashMap::new();
        for i in 0..self.items.len() {
            let item = &mut self.items[i];
            item.issue = None;
            if !item.include || item.rows.is_some() {
                continue;
            }
            let name = key(&item.to);
            if self.existing.contains(&name) {
                item.issue = Some("目标已存在".into());
            } else if let Some(previous) = seen.insert(name, i) {
                item.issue = Some("批内重名".into());
                self.items[previous].issue = Some("批内重名".into());
            } else {
                item.issue =
                    Transfer::validate_tables(&self.source, &item.from, &self.target, &item.to)
                        .err()
                        .map(|e| e.to_string());
            }
        }
    }
    fn edit_remaining(&mut self) {
        self.phase = Phase::Edit;
        self.error.clear();
        self.progress = Default::default();
        self.reveal = self.next(0);
        self.check();
    }
    fn start(&mut self, worker: &mut Worker, ctx: &Context) {
        if self.phase != Phase::Edit || !self.valid() {
            return;
        }
        self.error.clear();
        self.progress = Default::default();
        // Check the entire destination before starting the first write, even for
        // unopened databases. The drivers still guard against concurrent CREATEs.
        match worker.send(ctx, self.target.clone(), Job::Tables) {
            Ok(id) => {
                self.phase = Phase::Checking;
                self.waiting = Some(id);
            }
            Err(e) => self.error = e,
        }
    }
    fn queue(&mut self, start: usize, w: &mut Worker, ctx: &Context) -> bool {
        let Some(i) = self.next(start) else {
            return false;
        };
        if self.progress.cancelled() {
            self.error = "已停止复制，未开始的表不会写入。".into();
            return false;
        }
        self.progress = Default::default();
        let item = &self.items[i];
        let task = Transfer {
            from: item.from.clone(),
            to: item.to.clone(),
            target: self.target.clone(),
            data: self.data,
            progress: self.progress.clone(),
        };
        self.reveal = Some(i);
        match w.send(ctx, self.source.clone(), Job::Transfer(Box::new(task))) {
            Ok(id) => {
                self.phase = Phase::Running(i);
                self.waiting = Some(id);
                true
            }
            Err(e) => {
                self.error = e;
                false
            }
        }
    }
    pub fn receive(
        &mut self,
        r: crate::runtime::Response,
        b: &mut Browser,
        w: &mut Worker,
        ctx: &Context,
    ) {
        if self.waiting != Some(r.id) {
            return;
        }
        self.waiting = None;
        let db = Node::Database(self.target.name.clone(), self.target.database.clone());
        match self.phase {
            Phase::Checking => {
                self.phase = Phase::Edit;
                if self.progress.cancelled() {
                    self.error = "已取消检查，未开始复制。".into();
                    return;
                }
                match r.result {
                    Ok(Reply::Tables(tables)) => {
                        self.set_catalog(tables.as_slice());
                        if !self.valid() {
                            self.reveal = self.items.iter().position(|x| x.issue.is_some());
                            self.error = "目标库存在同名对象，请修改表名或取消勾选。".into();
                            return;
                        }
                        self.queue(0, w, ctx);
                    }
                    Err(e) => self.error = format!("检查目标库失败，未写入数据。{e}"),
                    _ => self.error = "无法检查目标库，未写入数据。".into(),
                }
                return;
            }
            Phase::Running(i) => {
                let item = &mut self.items[i];
                match r.result {
                    Ok(Reply::Message(_)) => {
                        item.rows = Some(self.progress.rows());
                        self.existing.insert(key(&item.to));
                        if self.queue(i + 1, w, ctx) {
                            return;
                        }
                    }
                    Err(e) => {
                        self.error = format!("{}    {e}", item.to.name);
                        item.issue = Some(
                            if self.progress.cancelled() {
                                "已取消"
                            } else {
                                "失败"
                            }
                            .into(),
                        );
                    }
                    _ => self.error = "返回结果异常，请检查目标表。".into(),
                }
            }
            _ => return,
        }
        self.phase = Phase::Finished;
        if self.items.iter().any(|x| x.rows.is_some()) {
            b.pending.remove(&db);
            b.set_open(&db, true);
            b.set_open(
                &Node::Folder(
                    self.target.name.clone(),
                    self.target.database.clone(),
                    false,
                ),
                true,
            );
            b.fetch(db, true, w, ctx);
        }
    }
}
