use super::*;
use std::collections::HashSet;

// Object selection belongs to one database. The clipboard owns an ordered snapshot
// so selecting the destination never changes what will be transferred.
#[derive(Default)]
pub(super) struct TableSelection {
    server: String,
    database: String,
    anchor: Option<Table>,
    picked: HashSet<Table>,
}
pub(super) struct TableCopy {
    pub server: String,
    pub database: String,
    pub tables: Vec<Table>,
    pub text: String,
}

impl TableSelection {
    fn scoped(&self, server: &str, db: &str) -> bool {
        self.server == server && self.database == db
    }
    pub fn count(&self, server: &str, db: &str) -> usize {
        if self.scoped(server, db) {
            self.picked.len()
        } else {
            0
        }
    }
    pub fn contains(&self, n: &Node) -> bool {
        matches!(n,Node::Table(s,d,t) if self.scoped(s,d) && self.picked.contains(t))
    }
    pub fn clear_server(&mut self, server: &str) {
        if self.server == server {
            *self = Self::default();
        }
    }
}

impl Browser {
    pub fn highlighted(&self, n: &Node) -> bool {
        self.selected.as_ref() == Some(n) || self.selection.contains(n)
    }
    fn visible_tables(&self, s: &str, d: &str) -> Vec<&Table> {
        let Some(server) = self.sessions.get(s) else {
            return Vec::new();
        };
        let filter = self.filter.trim().to_lowercase();
        server
            .tables
            .get(d)
            .map(TableList::as_slice)
            .into_iter()
            .flatten()
            .filter(|t| {
                !t.view
                    && (filter.is_empty()
                        || name_matches(&tree::table_label(server.profile.engine, t), &filter))
            })
            .collect()
    }
    pub fn clear_tables(&mut self) {
        self.selection = TableSelection::default();
        if matches!(self.selected, Some(Node::Table(..))) {
            self.selected = None;
        }
    }
    pub fn pick_table(&mut self, n: &Node, mods: Modifiers) {
        let Node::Table(s, d, t) = n else { return };
        let mut picked = std::mem::take(&mut self.selection);
        if !picked.scoped(s, d) {
            picked = TableSelection {
                server: s.clone(),
                database: d.clone(),
                ..Default::default()
            };
        }
        if mods.shift
            && let Some(start) = &picked.anchor
        {
            let visible = self.visible_tables(s, d);
            if let (Some(a), Some(b)) = (
                visible.iter().position(|x| *x == start),
                visible.iter().position(|x| *x == t),
            ) {
                if !mods.command {
                    picked.picked.clear();
                }
                picked
                    .picked
                    .extend(visible[a.min(b)..=a.max(b)].iter().map(|x| (*x).clone()));
                self.selected = Some(n.clone());
                self.selection = picked;
                return;
            }
        }
        if !mods.command {
            picked.picked.clear();
        }
        picked.anchor = Some(t.clone());
        self.selected = if mods.command && picked.picked.remove(t) {
            self.visible_tables(s, d)
                .into_iter()
                .find(|x| picked.picked.contains(*x))
                .map(|t| Node::Table(s.clone(), d.clone(), t.clone()))
        } else {
            picked.picked.insert(t.clone());
            Some(n.clone())
        };
        self.selection = picked;
    }
    pub fn select_all_tables(&mut self, s: String, d: String) {
        let visible = self.visible_tables(&s, &d);
        let Some(first) = visible.first().copied().cloned() else {
            return;
        };
        let picked = visible.into_iter().cloned().collect();
        self.selected = Some(Node::Table(s.clone(), d.clone(), first.clone()));
        self.selection = TableSelection {
            anchor: Some(first),
            picked,
            server: s,
            database: d,
        };
        self.object_focus = true;
    }
    pub fn table_copy(&self, n: &Node) -> Option<TableCopy> {
        let Node::Table(s, d, t) = n else { return None };
        if t.view {
            return None;
        }
        let tables = if self.selection.contains(n) {
            self.visible_tables(s, d)
                .into_iter()
                .filter(|x| self.selection.picked.contains(*x))
                .cloned()
                .collect::<Vec<_>>()
        } else {
            vec![t.clone()]
        };
        if tables.is_empty() {
            return None;
        }
        let text = if tables.len() == 1 {
            tables[0].name.clone()
        } else {
            let engine = self.sessions.get(s)?.profile.engine;
            tables
                .iter()
                .map(|t| tree::table_label(engine, t))
                .collect::<Vec<_>>()
                .join("\n")
        };
        Some(TableCopy {
            server: s.clone(),
            database: d.clone(),
            tables,
            text,
        })
    }
}
