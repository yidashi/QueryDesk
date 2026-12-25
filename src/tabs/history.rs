use super::*;
use crate::ui::{
    icons::Icon,
    popup::{self, Choice, Popup},
};
use std::collections::VecDeque;

struct Entry {
    id: u64,
    target: Profile,
    sql: String,
    time: String,
    result: Option<(bool, u128)>,
}
impl Entry {
    fn matches(&self, p: &Profile, needle: &str) -> bool {
        self.target.name == p.name
            && self.target.same_server(p)
            && self.target.database == p.database
            && (needle.is_empty() || self.sql.to_lowercase().contains(needle))
    }
}
#[derive(Default)]
pub(super) struct History {
    entries: VecDeque<Entry>,
    pub open: bool,
    search: String,
    confirm: bool,
}
impl History {
    pub fn record(&mut self, id: u64, p: &Profile, sql: &str) {
        const LIMIT: usize = 1024 * 1024;
        if sql.len() > LIMIT {
            return;
        }
        let mut target = p.clone();
        target.clear_secrets();
        let mut total = sql.len() + self.entries.iter().map(|e| e.sql.len()).sum::<usize>();
        while self.entries.len() >= 100 || total > LIMIT {
            if let Some(old) = self.entries.pop_back() {
                total -= old.sql.len();
            }
        }
        self.entries.push_front(Entry {
            id,
            target,
            sql: sql.into(),
            time: chrono::Local::now().format("%H:%M:%S").to_string(),
            result: None,
        });
    }
    pub fn finish(&mut self, id: u64, ok: bool, ms: u128) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.id == id) {
            e.result = Some((ok, ms));
        }
    }
    pub fn show(&mut self, ctx: &Context, tab: &Tab) -> Option<String> {
        let mut open = None;
        let mut close = false;
        let dismiss = Popup::new("查询历史", &tab.target(), Icon::Query, 620.).show(
            ctx,
            Id::new("query-history"),
            |ui| {
                ui.add(popup::input(&mut self.search, "搜索当前连接和数据库的 SQL"));
                let needle = self.search.trim().to_lowercase();
                ScrollArea::vertical()
                    .max_height((ctx.screen_rect().height() - 292.).clamp(120., 325.))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let mut found = false;
                        for e in self.entries.iter().filter(|e| e.matches(&tab.p, &needle)) {
                            found = true;
                            ui.horizontal(|ui| {
                                ui.weak(&e.time);
                                if let Some((ok, ms)) = e.result {
                                    let (color, s) = if ok {
                                        (Color32::from_rgb(20, 132, 99), "成功")
                                    } else {
                                        (Color32::DARK_RED, "失败")
                                    };
                                    ui.colored_label(color, format!("{s}   {ms} ms"));
                                } else {
                                    ui.weak("执行中");
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui.button("在新查询中打开").clicked() {
                                        open = Some(e.sql.clone());
                                    }
                                    if ui.button("复制").clicked() {
                                        ctx.copy_text(e.sql.clone());
                                    }
                                });
                            });
                            ui.add(
                                Label::new(RichText::new(short(&e.sql, 160)).monospace())
                                    .truncate(),
                            )
                            .on_hover_text(e.sql.chars().take(1000).collect::<String>());
                            ui.separator();
                        }
                        if !found {
                            ui.add_space(46.);
                            ui.vertical_centered(|ui| {
                                ui.weak("没有匹配的查询记录");
                            });
                        }
                    });
                if self.confirm {
                    popup::note(ui, "清空当前数据库的全部查询历史？此操作无法撤销。", true);
                    match popup::footer(ui, "清空历史", true, true, false) {
                        Choice::Ok => {
                            self.entries.retain(|e| !e.matches(&tab.p, ""));
                            self.confirm = false;
                        }
                        Choice::Cancel => self.confirm = false,
                        _ => {}
                    }
                } else {
                    popup::divider(ui);
                    ui.horizontal(|ui| {
                        popup::label(ui, "仅保留本次会话，打开历史不会执行 SQL");
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            close = popup::button(ui, "关闭", Some(BLUE), true);
                            if popup::button(
                                ui,
                                "清空当前库…",
                                None,
                                self.entries.iter().any(|e| e.matches(&tab.p, "")),
                            ) {
                                self.confirm = true;
                            }
                        });
                    });
                }
            },
        );
        if dismiss || close || open.is_some() {
            self.open = false;
            self.confirm = false;
            self.search.clear();
        }
        open
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn history_filters_target_and_tracks_out_of_order_failures() {
        let mut h = History::default();
        let mut p = Profile {
            database: "sales".into(),
            password: "private".into(),
            ssh_secret: "private-ssh".into(),
            ..Default::default()
        };
        h.record(1, &p, "SELECT 1");
        h.record(2, &p, "SELECT 2");
        h.finish(2, true, 42);
        h.finish(1, false, 7);
        p.password.clear();
        assert!(h.entries[0].target.password.is_empty());
        assert!(h.entries[0].target.ssh_secret.is_empty());
        assert_eq!(h.entries[0].result, Some((true, 42)));
        assert_eq!(h.entries[1].result, Some((false, 7)));
        assert!(h.entries[1].matches(&p, "select"));
        p.host = "elsewhere".into();
        assert!(!h.entries[1].matches(&p, ""));
    }
    #[test]
    fn no_partial_sql_and_bounded_memory() {
        let mut h = History::default();
        let p = Profile::default();
        for i in 0..120 {
            h.record(i, &p, "SELECT 1");
        }
        assert_eq!(h.entries.len(), 100);
        for i in 120..150 {
            h.record(i, &p, &"a".repeat(65536));
        }
        assert!(h.entries.iter().map(|e| e.sql.len()).sum::<usize>() <= 1024 * 1024);
        h.record(150, &p, &"a".repeat(1024 * 1024 + 1));
        assert_eq!(h.entries[0].id, 149);
    }
}
