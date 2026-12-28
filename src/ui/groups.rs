use super::*;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub(super) struct Groups(pub BTreeMap<String, BTreeSet<String>>);
const UNGROUPED: &str = "未分组";

impl Groups {
    pub fn load() -> Result<Self> {
        let path = config()?.with_file_name("groups.json");
        if !path.try_exists()? {
            return Ok(Self::default());
        }
        let v: Self = serde_json::from_slice(&std::fs::read(&path)?)?;
        let mut seen = BTreeSet::new();
        for (group, names) in &v.0 {
            ensure!(
                !group.trim().is_empty() && group != UNGROUPED,
                "分组名称不正确"
            );
            for name in names {
                ensure!(seen.insert(name), "同一个连接属于多个组");
            }
        }
        Ok(v)
    }
    pub fn write(&self) -> Result<()> {
        write_json(config()?.with_file_name("groups.json"), self)
    }
    pub fn group(&self, name: &str) -> String {
        self.0
            .iter()
            .find(|(_, m)| m.contains(name))
            .map(|(n, _)| n.clone())
            .unwrap_or_default()
    }
    pub fn assign(&mut self, name: &str, group: &str) {
        self.remove(name);
        if !group.is_empty() {
            self.0
                .entry(group.to_owned())
                .or_default()
                .insert(name.to_owned());
        }
    }
    pub fn remove(&mut self, name: &str) {
        for m in self.0.values_mut() {
            m.remove(name);
        }
    }
    pub fn label(name: &str) -> &str {
        if name.is_empty() { UNGROUPED } else { name }
    }
    pub fn select(&self, ui: &mut Ui, value: &mut String) {
        ComboBox::from_id_salt("group-choice")
            .selected_text(Self::label(value))
            .width(ui.available_width())
            .truncate()
            .show_ui(ui, |ui| {
                ui.selectable_value(value, String::new(), UNGROUPED);
                for key in self.0.keys() {
                    ui.selectable_value(value, key.clone(), key);
                }
            });
    }
    fn apply(&mut self, old: Option<&str>, new: Option<&str>) -> Result<()> {
        if let Some(new) = new {
            ensure!(
                !new.trim().is_empty() && new != UNGROUPED,
                "请输入有效分组名"
            );
            ensure!(
                old == Some(new) || !self.0.contains_key(new),
                "分组名已存在"
            );
        }
        let members = if let Some(old) = old {
            self.0
                .remove(old)
                .ok_or_else(|| anyhow::anyhow!("分组不存在"))?
        } else {
            BTreeSet::new()
        };
        if let Some(new) = new {
            self.0.insert(new.to_owned(), members);
        }
        Ok(())
    }
    pub fn persist(&mut self, next: Self, items: &[Profile]) -> Result<()> {
        if self == &next {
            return save(items);
        }
        next.write()?;
        if let Err(e) = save(items) {
            self.write()?;
            return Err(e);
        }
        *self = next;
        Ok(())
    }
}

pub(super) struct GroupForm {
    original: Option<String>,
    name: String,
    delete: bool,
    error: String,
}
impl GroupForm {
    pub fn new(original: Option<String>, delete: bool) -> Self {
        Self {
            name: original.clone().unwrap_or_default(),
            original,
            delete,
            error: String::new(),
        }
    }
    pub fn show(&mut self, ctx: &Context, items: &[Profile], groups: &mut Groups) -> bool {
        let mut close = false;
        let title = if self.delete {
            "删除分组"
        } else if self.original.is_some() {
            "重命名分组"
        } else {
            "新建分组"
        };
        let mut dialog = popup::Popup::new(
            title,
            if self.delete {
                self.original.as_deref().unwrap_or_default()
            } else {
                "管理导航窗格中的连接"
            },
            icons::Icon::Group,
            400.,
        );
        dialog.danger = self.delete;
        let dismiss = dialog.show(ctx, Id::new("group-editor"), |ui| {
            if self.delete {
                ui.label("分组内的连接将移到「未分组」，已有连接和密码都会保留。");
            } else {
                popup::label(ui, "分组名称");
                ui.add(popup::input(&mut self.name, "例如  集成测试"));
            }
            popup::feedback(ui, &self.error, false);
            let choice = popup::footer(
                ui,
                if self.delete {
                    "删除分组"
                } else if self.original.is_some() {
                    "保存"
                } else {
                    "创建分组"
                },
                self.delete,
                self.delete || !self.name.trim().is_empty(),
                false,
            );
            if choice == popup::Choice::Cancel {
                close = true;
            }
            if choice == popup::Choice::Ok
                || (!self.delete && ui.input(|i| i.key_pressed(Key::Enter)))
            {
                let mut next = groups.clone();
                let result = next
                    .apply(
                        self.original.as_deref(),
                        (!self.delete).then_some(self.name.trim()),
                    )
                    .and_then(|_| lock_config(items, groups))
                    .and_then(|_lock| next.write());
                match result {
                    Ok(()) => {
                        *groups = next;
                        close = true
                    }
                    Err(e) => self.error = e.to_string(),
                }
            }
        });
        close || dismiss
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn move_rename_delete_preserves_connections() {
        let mut g = Groups::default();
        g.apply(None, Some("本地&测试")).unwrap();
        g.assign("orders", "本地&测试");
        g.assign("a", "本地&测试");
        g.apply(Some("本地&测试"), Some("测试")).unwrap();
        g.apply(None, Some("其他")).unwrap();
        assert!(g.apply(Some("测试"), Some("其他")).is_err());
        assert_eq!(g.group("orders"), "测试");
        g.assign("orders", "其他");
        let mut copy: Groups = serde_json::from_str(&serde_json::to_string(&g).unwrap()).unwrap();
        copy.apply(Some("测试"), None).unwrap();
        assert_eq!(copy.group("a"), "");
        assert_eq!(copy.group("orders"), "其他");
        assert!(copy.apply(None, Some("未分组")).is_err());
    }
}
