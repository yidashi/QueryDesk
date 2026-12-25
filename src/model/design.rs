use super::*;
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    sync::Arc,
};
mod portable;
pub(crate) use portable::{quoted, safe_constant, sqlite_column};

mod layout;
pub use layout::*;
mod rebuild;
pub(crate) use rebuild::{default_value, integer};
mod alter;
pub use alter::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    Text,
    Int,
    BigInt,
    Decimal,
    Date,
    DateTime,
    Boolean,
    LongText,
}
impl Kind {
    pub const ALL: [Self; 8] = [
        Self::Text,
        Self::Int,
        Self::BigInt,
        Self::Decimal,
        Self::Date,
        Self::DateTime,
        Self::Boolean,
        Self::LongText,
    ];
    pub fn indexable(self, e: Engine) -> bool {
        self != Self::LongText || matches!(e, Engine::PostgreSql | Engine::Sqlite)
    }
    pub fn label(self, e: Engine) -> &'static str {
        if matches!(e, Engine::PostgreSql | Engine::Sqlite) {
            match self {
                Self::Text => return "VARCHAR",
                Self::LongText => return "TEXT",
                Self::Int => return "INTEGER",
                Self::Boolean => return "BOOLEAN",
                Self::DateTime => {
                    return if e == Engine::Sqlite {
                        "DATETIME"
                    } else {
                        "TIMESTAMP"
                    };
                }
                _ => {}
            }
        }
        let mysql = e.mysql();
        match self {
            Self::Text => {
                if mysql {
                    "VARCHAR"
                } else {
                    "NVARCHAR"
                }
            }
            Self::Int => "INT",
            Self::BigInt => "BIGINT",
            Self::Decimal => "DECIMAL",
            Self::Date => "DATE",
            Self::DateTime => {
                if mysql {
                    "DATETIME"
                } else {
                    "DATETIME2"
                }
            }
            Self::Boolean => {
                if mysql {
                    "BOOLEAN"
                } else {
                    "BIT"
                }
            }
            Self::LongText => {
                if mysql {
                    "TEXT"
                } else {
                    "NVARCHAR(MAX)"
                }
            }
        }
    }
}
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub default: DefaultValue,
    pub name: String,
    pub kind: Kind,
    pub length: u16,
    pub precision: u8,
    pub scale: u8,
    pub pk: bool,
    pub auto: bool,
    pub nullable: bool,
}
impl Default for Field {
    fn default() -> Self {
        Self {
            name: String::new(),
            kind: Kind::Text,
            default: DefaultValue::Absent,
            length: 100,
            precision: 18,
            scale: 2,
            pk: false,
            auto: false,
            nullable: true,
        }
    }
}
#[derive(Default, Clone, Debug, PartialEq)]
pub struct Index {
    pub name: String,
    pub unique: bool,
    pub columns: Vec<String>,
}
#[derive(Debug, Clone, PartialEq)]
pub struct StoredIndex {
    pub primary: Option<Primary>,
    pub key: Index,
    pub locked: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Design {
    pub order: Vec<usize>,
    pub removed: BTreeSet<usize>,
    pub original_indexes: Arc<[StoredIndex]>,
    // Original index ordinal -> replacement, or None for an explicit drop.
    pub index_edits: BTreeMap<usize, Option<Index>>,
    pub target: Table,
    pub alter: bool,
    pub original: Arc<[Definition]>,
    pub edits: BTreeMap<usize, Revision>,
    pub fields: Vec<Field>,
    pub indexes: Vec<Index>,
}
impl Index {
    pub fn renamed_to(&self, other: &Index) -> bool {
        self.name != other.name && self.unique == other.unique && self.columns == other.columns
    }
}

impl Design {
    pub fn new(p: &Profile, existing: Option<Table>) -> Self {
        let alter = existing.is_some();
        let target = existing.unwrap_or_else(|| Table {
            schema: if p.engine == Engine::PostgreSql {
                "public".into()
            } else if p.engine == Engine::Sqlite {
                "main".into()
            } else if p.engine == Engine::SqlServer {
                "dbo".into()
            } else {
                p.database.clone()
            },
            name: String::new(),
            view: false,
        });
        let fields = if alter {
            vec![]
        } else {
            vec![Field {
                name: "id".into(),
                kind: if p.engine == Engine::Sqlite {
                    Kind::Int
                } else {
                    Kind::BigInt
                },
                pk: true,
                auto: true,
                nullable: false,
                ..Default::default()
            }]
        };
        Self {
            target,
            alter,
            original: Default::default(),
            order: vec![],
            removed: Default::default(),
            original_indexes: Default::default(),
            index_edits: Default::default(),
            edits: Default::default(),
            fields,
            indexes: vec![],
        }
    }
    pub fn has_changes(&self) -> bool {
        !self.order.is_empty()
            || !self.edits.is_empty()
            || !self.fields.is_empty()
            || !self.removed.is_empty()
            || !self.index_edits.is_empty()
            || !self.indexes.is_empty()
    }
    pub fn sql(&self, e: Engine, existing: &[Column]) -> Result<String> {
        Ok(self.steps(e, existing)?.join("\n\n"))
    }
    fn steps(&self, e: Engine, existing: &[Column]) -> Result<Vec<String>> {
        let mysql = e.mysql();
        let valid = |s: &str| {
            !s.is_empty()
                && s.trim() == s
                && !s.chars().any(char::is_control)
                && e.identifier_len(s) <= e.identifier_limit()
        };
        ensure!(!self.target.view, "不能在视图中设计表");
        ensure!(
            valid(&self.target.name) && valid(&self.target.schema),
            "请填写有效的表名和架构"
        );
        ensure!(!self.alter || !existing.is_empty(), "请先读取原表字段");
        ensure!(
            self.has_changes(),
            if self.alter {
                "编辑字段或索引后可预览 SQL"
            } else {
                "至少需要一个字段"
            }
        );
        let table = self.target.sql(e);
        ensure!(self.alter || !self.fields.is_empty(), "至少需要一个字段");
        ensure!(
            self.removed.is_empty() || self.removed.len() < existing.len(),
            "请至少保留一个原有字段"
        );
        let mut names = HashSet::new();
        for (i, c) in existing.iter().enumerate() {
            let name = self.name_at(i, c);
            ensure!(
                !self.edits.contains_key(&i) || valid(name),
                "第 {} 行字段名无效",
                i + 1
            );
            ensure!(names.insert(name.to_lowercase()), "字段 {name} 重复");
        }
        let mut definitions = vec![];
        let order = self.layout(existing.len())?;
        let keys = self.validate_keys(e, existing, &order)?;
        for (i, f) in self.fields.iter().enumerate() {
            ensure!(valid(&f.name), "第 {} 行字段名无效", i + 1);
            ensure!(names.insert(f.name.to_lowercase()), "字段 {} 重复", f.name);
            let q = e.quote(&f.name);
            let mut kind = f.kind.label(e).to_owned();
            match f.kind {
                Kind::Text => {
                    ensure!((1..=4000).contains(&f.length), "字符长度应为 1 到 4000");
                    kind.push_str(&format!("({})", f.length));
                }
                Kind::Decimal => {
                    ensure!(
                        (1..=38).contains(&f.precision) && f.scale <= f.precision && f.scale <= 30,
                        "请检查精度和小数位"
                    );
                    kind.push_str(&format!("({},{})", f.precision, f.scale));
                }
                _ => {}
            }
            ensure!(!f.pk || f.kind.indexable(e), "长文本不能用作主键");
            if f.auto && e == Engine::PostgreSql {
                kind.push_str(" GENERATED BY DEFAULT AS IDENTITY");
            }
            if f.auto && e == Engine::Sqlite {
                ensure!(
                    keys.len() == 1 && f.pk && f.kind == Kind::Int,
                    "SQLite 自增需要单列 INTEGER 主键"
                );
                kind.push_str(" PRIMARY KEY AUTOINCREMENT");
            }
            if f.auto && e == Engine::SqlServer {
                kind.push_str(" IDENTITY(1,1)");
            }
            let null = if f.nullable { "NULL" } else { "NOT NULL" };
            let suffix = if f.auto && mysql {
                " AUTO_INCREMENT"
            } else {
                ""
            };
            let mut field = format!("{q} {kind} {null}{suffix}");
            if f.default != DefaultValue::Absent {
                ensure!(!f.auto, "自增列不能指定默认值");
                let ty = f.kind.label(e).to_ascii_lowercase();
                let value = f.default.sql(e, &ty, "", f.nullable)?;
                field.push_str(&format!(" DEFAULT {value}"));
            }
            definitions.push(field);
        }
        if e == Engine::Sqlite {
            ensure!(self.target.schema == "main", "请选择 main 数据库");
        }
        if e == Engine::PostgreSql && self.alter {
            ensure!(
                self.order.is_empty(),
                "PostgreSQL 不支持直接调整已有字段顺序"
            );
        }
        if self.rebuild(e) && e == Engine::SqlServer {
            return self.rebuild_sql(existing, &order, &keys);
        }
        let mut statements = vec![];
        if e != Engine::Sqlite
            && self.primary_changed()
            && let Some(idx) = self.primary()
        {
            statements.push(if mysql {
                "DROP PRIMARY KEY".into()
            } else {
                format!(
                    "ALTER TABLE {table} DROP CONSTRAINT {};",
                    e.quote(&idx.key.name)
                )
            });
        }
        let mut indexes = HashSet::new();
        for (i, original) in self.original_indexes.iter().enumerate() {
            let idx = &original.key;
            if let Some(edit) = self.index_edits.get(&i) {
                ensure!(self.alter && !original.locked, "索引 {} 为只读", idx.name);
                if e != Engine::Sqlite && edit.as_ref().is_some_and(|next| idx.renamed_to(next)) {
                    continue;
                }
                let name = e.quote(&idx.name);
                statements.push(if matches!(e, Engine::PostgreSql | Engine::Sqlite) {
                    format!("DROP INDEX {}.{name};", e.quote(&self.target.schema))
                } else if mysql {
                    format!("DROP INDEX {name}")
                } else {
                    format!("DROP INDEX {name} ON {table};")
                });
            } else {
                indexes.insert(idx.name.to_lowercase());
                for &j in &self.removed {
                    if let Some(column) = existing.get(j) {
                        ensure!(
                            !idx.columns.contains(&column.name),
                            "请先从索引 {} 移除字段 {}，或删除该索引",
                            idx.name,
                            column.name
                        );
                    }
                }
            }
        }
        ensure!(
            self.index_edits
                .keys()
                .all(|i| *i < self.original_indexes.len()),
            "索引不存在"
        );
        if e == Engine::Sqlite && self.rebuild(e) {
            statements.extend(self.sqlite_rebuild(existing, &order, &keys, &definitions)?);
        } else if self.alter {
            statements.extend(self.changes(e, existing, &order)?);
            for (pos, &id) in order.iter().enumerate() {
                if id < existing.len() {
                    continue;
                }
                let field = &definitions[id - existing.len()];
                statements.push(if mysql {
                    let position = if self.order.is_empty() {
                        String::new()
                    } else if pos == 0 {
                        " FIRST".to_owned()
                    } else {
                        format!(
                            " AFTER {}",
                            e.quote(self.name_for(existing, order[pos - 1]))
                        )
                    };
                    format!("ADD COLUMN {field}{position}")
                } else {
                    format!("ALTER TABLE {table} ADD {field};")
                });
            }
            if self.primary_changed() && !keys.is_empty() {
                let pk = self.add_primary(e, &keys);
                statements.push(if mysql {
                    format!("ADD {pk}")
                } else {
                    format!("ALTER TABLE {table} ADD {pk};")
                });
            }
        } else {
            let mut definitions = order
                .iter()
                .map(|&id| definitions[id].clone())
                .collect::<Vec<_>>();
            if !(keys.is_empty() || e == Engine::Sqlite && self.fields.iter().any(|f| f.auto)) {
                definitions.push(self.add_primary(e, &keys));
            }
            let suffix = if mysql {
                " ENGINE=InnoDB DEFAULT CHARSET=utf8mb4"
            } else {
                ""
            };
            statements.push(format!(
                "CREATE TABLE {table} (\n    {}\n){suffix};",
                definitions.join(",\n    ")
            ));
        }
        let existing_changes = self.index_edits.iter().filter_map(|(&i, edit)| {
            let key = &self.original_indexes[i].key;
            let idx = edit.as_ref()?;
            Some((idx, key.renamed_to(idx).then_some(&key.name)))
        });
        for (idx, rename_from) in existing_changes.chain(self.indexes.iter().map(|idx| (idx, None)))
        {
            ensure!(
                valid(&idx.name)
                    && (!mysql || !idx.name.eq_ignore_ascii_case("PRIMARY"))
                    && indexes.insert(idx.name.to_lowercase()),
                "请填写不重复的索引名"
            );
            ensure!(
                !idx.columns.is_empty(),
                "索引 {} 至少需要一个字段",
                idx.name
            );
            let mut parts = vec![];
            for col in &idx.columns {
                ensure!(
                    existing
                        .iter()
                        .enumerate()
                        .any(|(i, c)| !self.removed.contains(&i) && self.name_at(i, c) == col)
                        || self
                            .fields
                            .iter()
                            .any(|f| &f.name == col && f.kind.indexable(e)),
                    "索引字段 {col} 不存在或不支持"
                );
                let part = e.quote(col);
                ensure!(!parts.contains(&part), "索引字段重复");
                parts.push(part);
            }
            let unique = if idx.unique { "UNIQUE " } else { "" };
            let key = e.quote(&idx.name);
            if let Some(old) = rename_from
                && e != Engine::Sqlite
            {
                let id = e.quote(old);
                statements.push(if e == Engine::PostgreSql {
                    format!(
                        "ALTER INDEX {}.{id} RENAME TO {key};",
                        e.quote(&self.target.schema)
                    )
                } else if mysql {
                    format!("RENAME INDEX {id} TO {key}")
                } else {
                    let path = format!("{table}.{id}").replace('\'', "''");
                    let to = idx.name.replace('\'', "''");
                    format!("EXEC sys.sp_rename N'{path}', N'{to}', N'INDEX';")
                });
                continue;
            }
            let columns = parts.join(", ");
            statements.push(if e == Engine::Sqlite {
                format!(
                    "CREATE {unique}INDEX main.{key} ON {} ({columns});",
                    e.quote(&self.target.name)
                )
            } else if self.alter && mysql {
                format!("ADD {unique}INDEX {key} ({columns})")
            } else {
                format!("CREATE {unique}INDEX {key} ON {table} ({columns});")
            });
        }
        ensure!(!statements.is_empty(), "尚未修改字段");
        if self.alter && mysql {
            return Ok(vec![format!(
                "ALTER TABLE {table}\n    {};",
                statements.join(",\n    ")
            )]);
        }
        Ok(statements)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn generated_keys_and_quoted_names_are_dialect_specific() {
        for engine in [Engine::MySql, Engine::SqlServer] {
            let p = Profile {
                database: "shop".into(),
                engine,
                ..Default::default()
            };
            let mut draft = Design::new(&p, None);
            draft.target.name = "a]`b".into();
            draft.fields.push(Field {
                name: "title".into(),
                ..Default::default()
            });
            draft.indexes.push(Index {
                name: "by_title".into(),
                unique: true,
                columns: vec!["title".into(), "id".into()],
            });
            let sql = draft.sql(engine, &[]).unwrap();
            if engine.mysql() {
                assert!(
                    sql.contains("`shop`.`a]``b`")
                        && sql.contains("AUTO_INCREMENT")
                        && sql.contains("ENGINE=InnoDB")
                );
                assert!(sql.contains("(`title`, `id`)"));
            } else {
                assert!(
                    sql.contains("[dbo].[a]]`b]")
                        && sql.contains("IDENTITY(1,1)")
                        && sql.contains("NVARCHAR(100)")
                );
                assert!(sql.contains("([title], [id])"));
            }
            assert!(sql.contains("PRIMARY KEY") && sql.contains("CREATE UNIQUE INDEX"));
            draft.fields[1].name = "ID".into();
            assert!(draft.sql(engine, &[]).is_err());
        }
    }
    #[test]
    fn alter_generates_only_additions_and_rejects_invalid_references() {
        let e = Engine::SqlServer;
        let mut d = Design::new(
            &Profile::default(),
            Some(Table {
                schema: "sales".into(),
                name: "orders".into(),
                view: false,
            }),
        );
        let cols = [Column {
            comment: None,
            name: "id".into(),
            kind: "bigint".into(),
            editable: false,
            nullable: false,
            base: true,
            managed: true,
            pk: true,
        }];
        d.fields.push(Field {
            name: "memo".into(),
            ..Default::default()
        });
        let sql = d.sql(e, &cols).unwrap();
        assert_eq!(
            sql,
            "ALTER TABLE [sales].[orders] ADD [memo] NVARCHAR(100) NULL;"
        );
        d.indexes.push(Index {
            name: "ix".into(),
            columns: vec!["missing".into()],
            unique: false,
        });
        assert!(d.sql(e, &cols).is_err());
        d.indexes[0].columns = vec!["id".into()];
        assert!(d.sql(e, &cols).unwrap().contains("CREATE INDEX [ix]"));
    }
}
