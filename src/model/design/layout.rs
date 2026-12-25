use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Primary {
    MySql,
    Standard,
    Clustered,
    Nonclustered,
    Special,
}

pub fn integer_type(ty: &str) -> bool {
    matches!(
        ty,
        "integer" | "tinyint" | "smallint" | "mediumint" | "int" | "bigint"
    )
}
pub fn key_type(ty: &str, size: &str) -> bool {
    !matches!(
        ty,
        "text" | "tinytext" | "mediumtext" | "longtext" | "blob" | "longblob" | "json"
    ) && !size.eq_ignore_ascii_case("max")
}

impl Design {
    // Rows retain their original ordinal even when moved past renamed or newly added columns.
    pub fn rows(&self, existing: usize) -> Vec<usize> {
        let total = existing + self.fields.len();
        let mut ids = self.order.clone();
        ids.extend(ids.len()..total);
        ids
    }
    fn set_order(&mut self, mut ids: Vec<usize>) {
        if ids.iter().copied().eq(0..ids.len()) {
            ids.clear();
        }
        self.order = ids;
    }
    pub fn move_row(&mut self, existing: usize, from: usize, to: usize) {
        let mut ids = self.rows(existing);
        if from < ids.len() && to < ids.len() {
            let id = ids.remove(from);
            ids.insert(to, id);
            self.set_order(ids);
        }
    }
    pub fn remove_field(&mut self, existing: usize, i: usize) {
        let mut ids = self.rows(existing);
        self.fields.remove(i);
        ids.retain(|&id| id != existing + i);
        for id in &mut ids {
            if *id > existing + i {
                *id -= 1;
            }
        }
        self.set_order(ids);
    }
    pub(super) fn layout(&self, n: usize) -> Result<Vec<usize>> {
        let mut rows = self.rows(n);
        let len = n + self.fields.len();
        let mut seen = vec![false; len];
        for &i in &rows {
            ensure!(
                i < len && !std::mem::replace(&mut seen[i], true),
                "字段顺序无效"
            );
        }
        rows.retain(|id| !self.removed.contains(id));
        Ok(rows)
    }
    pub fn has_primary(&self) -> bool {
        self.fields.iter().any(|f| f.pk)
            || self
                .original
                .iter()
                .enumerate()
                .any(|(i, d)| self.edits.get(&i).map_or(d.column.pk, |f| f.pk))
    }
    pub fn primary_changed(&self) -> bool {
        self.alter
            && (self.fields.iter().any(|f| f.pk)
                || self
                    .edits
                    .iter()
                    .any(|(&i, f)| self.original.get(i).is_some_and(|d| d.column.pk != f.pk)))
    }
    pub fn auto_changed(&self) -> bool {
        self.fields.iter().any(|f| f.auto)
            || self
                .edits
                .iter()
                .any(|(&i, f)| self.original.get(i).is_some_and(|d| d.auto() != f.auto))
    }
    pub fn rebuild(&self, e: Engine) -> bool {
        if e == Engine::Sqlite && self.alter {
            return !self.order.is_empty()
                || self.edits.iter().any(|(&i, edit)| {
                    let Some(old) = self.original.get(i) else {
                        return true;
                    };
                    let mut renamed = old.draft();
                    renamed.name.clone_from(&edit.name);
                    renamed != *edit
                })
                || self
                    .fields
                    .iter()
                    .any(|f| f.pk || f.auto || f.default == DefaultValue::CurrentTimestamp);
        }
        if e != Engine::SqlServer || !self.alter {
            return false;
        }
        let n = self.original.len();
        let mut existing = self
            .order
            .iter()
            .copied()
            .filter(|id| !self.removed.contains(id));
        let moved = (0..n)
            .filter(|id| !self.removed.contains(id))
            .any(|i| existing.next() != Some(i));
        (!self.order.is_empty() && moved)
            || self
                .edits
                .iter()
                .any(|(&i, f)| self.original.get(i).is_some_and(|d| d.auto() != f.auto))
    }
    pub(super) fn name_for<'a>(&'a self, cols: &'a [Column], id: usize) -> &'a str {
        if id < cols.len() {
            self.name_at(id, &cols[id])
        } else {
            &self.fields[id - cols.len()].name
        }
    }
    pub(super) fn primary(&self) -> Option<&StoredIndex> {
        self.original_indexes
            .iter()
            .find(|idx| idx.primary.is_some())
    }

    pub(super) fn validate_keys(
        &self,
        e: Engine,
        cols: &[Column],
        rows: &[usize],
    ) -> Result<Vec<String>> {
        let mut keys = Vec::new();
        let mut auto = None;
        for &i in rows {
            let (pk, identity, nullable) = if let Some(c) = cols.get(i) {
                if let Some(f) = self.edits.get(&i) {
                    ensure!(
                        !f.pk
                            || key_type(&f.kind, &f.size)
                            || (matches!(e, Engine::Sqlite | Engine::PostgreSql)
                                && f.kind == "text"),
                        "字段 {} 不能作为普通主键",
                        f.name
                    );
                    if f.auto {
                        ensure!(integer_type(&f.kind), "自增仅支持整数列");
                        ensure!(
                            f.default == DefaultValue::Absent
                                || f.default == DefaultValue::Keep
                                    && self
                                        .original
                                        .get(i)
                                        .is_some_and(|def| def.default.is_none()),
                            "请先移除自增列的默认值"
                        );
                    }
                    (f.pk, f.auto, f.nullable)
                } else {
                    (
                        c.pk,
                        self.original.get(i).is_some_and(Definition::auto),
                        c.nullable,
                    )
                }
            } else {
                let f = &self.fields[i - cols.len()];
                ensure!(
                    !f.auto || matches!(f.kind, Kind::Int | Kind::BigInt),
                    "自增仅支持整数列"
                );
                (f.pk, f.auto, f.nullable)
            };
            let name = self.name_for(cols, i);
            if pk {
                ensure!(!nullable, "主键字段 {name} 不允许 NULL");
                keys.push(name.to_owned());
            }
            if identity {
                ensure!(!nullable, "自增列不允许 NULL");
                ensure!(
                    auto.replace((i, name)).is_none(),
                    "一张表只能有一个自增字段"
                );
            }
        }
        if let Some((id, name)) = auto
            && e.mysql()
        {
            // A column move alone must not change the order of a composite key.
            // Unchanged indexes still refer to the pre-rename column names.
            let old_name = cols.get(id).map(|col| col.name.as_str());
            let leads_existing = |idx: &Index| {
                old_name.is_some() && idx.columns.first().map(String::as_str) == old_name
            };
            let first = if self.alter && !self.primary_changed() {
                self.primary().is_some_and(|idx| leads_existing(&idx.key))
            } else {
                keys.first().is_some_and(|key| key == name)
            };
            let indexed = self
                .original_indexes
                .iter()
                .enumerate()
                .filter(|(i, idx)| idx.primary.is_none() && !self.index_edits.contains_key(i))
                .any(|(_, idx)| leads_existing(&idx.key))
                || self
                    .index_edits
                    .values()
                    .flatten()
                    .chain(&self.indexes)
                    .any(|idx| idx.columns.first().is_some_and(|col| col == name));
            ensure!(
                first || self.alter && indexed,
                "自增列 {name} 必须是主键或其他索引的第一列"
            );
        }
        if self.primary_changed() {
            ensure!(
                !cols.iter().any(|c| c.pk) || self.primary().is_some(),
                "缺少原主键约束，请重新打开设计表"
            );
            ensure!(
                !self
                    .primary()
                    .is_some_and(|k| k.primary == Some(Primary::Special)),
                "不支持直接修改带特殊属性的主键"
            );
        }
        Ok(keys)
    }
    pub(super) fn add_primary(&self, e: Engine, names: &[String]) -> String {
        let parts = names
            .iter()
            .map(|key| e.quote(key))
            .collect::<Vec<_>>()
            .join(", ");
        let mut constraint = String::new();
        let mut kind = "";
        if let Some(idx) = self.primary()
            && e == Engine::SqlServer
        {
            constraint = format!("CONSTRAINT {} ", e.quote(&idx.key.name));
            kind = if idx.primary == Some(Primary::Clustered) {
                " CLUSTERED"
            } else {
                " NONCLUSTERED"
            };
        }
        format!("{constraint}PRIMARY KEY{kind} ({parts})")
    }
}
