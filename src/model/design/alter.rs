use super::*;
use anyhow::Context;

/// Schema-only attributes, kept out of the data grid's per-query column copies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Definition {
    pub column: Column,
    // Set only by the MySQL BASE TABLE query. Column.base is a row-editing
    // capability (requires InnoDB); a DDL snapshot must not grant that capability.
    pub mysql_engine: Option<String>,
    // SQLite permits NULL on legacy non-rowid primary keys unless NOT NULL
    // was explicitly declared. Preserve this when copying or rebuilding.
    pub sqlite_implicit_null: bool,
    pub size: String,
    pub modifier: String,
    pub display_width: Option<String>,
    pub charset: Option<String>,
    pub collation: Option<String>,
    pub default: Option<String>,
    pub constraint: Option<String>,
    pub extra: String,
    pub comment: String,
    pub special: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Revision {
    pub pk: bool,
    pub auto: bool,
    pub default: DefaultValue,
    pub name: String,
    pub kind: String,
    pub size: String,
    pub nullable: bool,
    pub comment: String,
}
pub fn types(e: Engine) -> &'static [&'static str] {
    match e {
        Engine::Sqlite => &[
            "integer",
            "int",
            "bigint",
            "smallint",
            "text",
            "varchar",
            "char",
            "blob",
            "real",
            "numeric",
            "decimal",
            "date",
            "datetime",
            "timestamp",
            "boolean",
            "double",
            "float",
        ],
        Engine::PostgreSql => &[
            "smallint",
            "integer",
            "bigint",
            "numeric",
            "real",
            "double precision",
            "varchar",
            "char",
            "text",
            "boolean",
            "date",
            "time",
            "timestamp",
            "timestamptz",
            "json",
            "jsonb",
            "uuid",
            "bytea",
            "interval",
            "inet",
        ],
        Engine::MySql | Engine::MariaDb => &[
            "varchar",
            "char",
            "text",
            "mediumtext",
            "longtext",
            "tinytext",
            "tinyint",
            "smallint",
            "mediumint",
            "int",
            "bigint",
            "decimal",
            "float",
            "double",
            "date",
            "datetime",
            "timestamp",
            "time",
            "year",
            "binary",
            "varbinary",
            "blob",
            "longblob",
            "json",
        ],
        Engine::SqlServer => &[
            "nvarchar",
            "varchar",
            "nchar",
            "char",
            "tinyint",
            "smallint",
            "int",
            "bigint",
            "bit",
            "decimal",
            "numeric",
            "float",
            "real",
            "money",
            "smallmoney",
            "date",
            "datetime",
            "datetime2",
            "smalldatetime",
            "time",
            "datetimeoffset",
            "uniqueidentifier",
            "binary",
            "varbinary",
        ],
    }
}

fn text_type(kind: &str) -> bool {
    matches!(
        kind,
        "varchar" | "char" | "text" | "mediumtext" | "longtext" | "tinytext" | "nvarchar" | "nchar"
    )
}
pub fn initial_size(kind: &str, e: Engine) -> &'static str {
    match kind {
        "varchar" | "char" | "binary" | "varbinary" | "nvarchar" | "nchar" => "100",
        "decimal" | "numeric" => "18,2",
        "datetime2" | "datetimeoffset" => "7",
        "time" if e == Engine::SqlServer => "7",
        "float" if e == Engine::SqlServer => "53",
        _ => "",
    }
}
pub fn has_size(kind: &str, e: Engine) -> bool {
    !initial_size(kind, e).is_empty()
        || e == Engine::PostgreSql && matches!(kind, "time" | "timestamp" | "timestamptz")
        || e.mysql() && matches!(kind, "timestamp" | "datetime" | "time")
}
pub(crate) fn declaration(e: Engine, kind: &str, size: &str) -> Result<String> {
    ensure!(types(e).contains(&kind), "不支持的字段类型");
    let mysql = e.mysql();
    let size = size.trim();
    if matches!(e, Engine::PostgreSql | Engine::Sqlite) && size.is_empty() {
        return Ok(kind.to_ascii_uppercase());
    }
    let n = size.parse::<u32>().ok();
    let valid = match kind {
        "decimal" | "numeric" => size.split_once(',').is_some_and(|(p, s)| {
            let (Ok(p), Ok(s)) = (p.trim().parse::<u32>(), s.trim().parse::<u32>()) else {
                return false;
            };
            p > 0 && p <= if mysql { 65 } else { 38 } && s <= p && (!mysql || s <= 30)
        }),
        "varchar" | "char" | "nvarchar" | "nchar" | "binary" | "varbinary" => {
            let max = match (mysql, kind) {
                (true, "char" | "binary") => 255,
                (true, _) => 65535,
                (false, "nvarchar" | "nchar") => 4000,
                _ => 8000,
            };
            n.is_some_and(|x| (1..=max).contains(&x))
                || (!mysql
                    && matches!(kind, "varchar" | "nvarchar" | "varbinary")
                    && size.eq_ignore_ascii_case("max"))
        }
        "timestamp" | "timestamptz" | "time" if e == Engine::PostgreSql => {
            n.is_some_and(|x| x <= 6)
        }
        "datetime2" | "datetimeoffset" | "time" if !mysql => n.is_some_and(|x| x <= 7),
        "datetime" | "time" | "timestamp" if mysql => size.is_empty() || n.is_some_and(|x| x <= 6),
        "float" if !mysql => n.is_some_and(|x| (1..=53).contains(&x)),
        _ => size.is_empty(),
    };
    ensure!(
        valid
            && size.bytes().all(|c| c.is_ascii_digit()
                || c == b','
                || c == b' '
                || size.eq_ignore_ascii_case("max")),
        "请检查长度或精度，小数类型请填写精度和小数位，例如 18,2"
    );
    let mut sql = kind.to_ascii_uppercase();
    if !size.is_empty() {
        sql.push_str(&format!("({})", size.to_ascii_uppercase()));
    }
    Ok(sql)
}

fn token(s: &str) -> Result<&str> {
    ensure!(
        !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'),
        "排序规则或字符集无效"
    );
    Ok(s)
}
fn literal(s: &str) -> Result<String> {
    ensure!(
        !s.contains(['\\', '\0']),
        "默认值或注释中有反斜线或空字符，无法安全重建"
    );
    Ok(format!("'{}'", s.replace('\'', "''")))
}
fn current_time(s: &str) -> bool {
    matches!(s, "current_timestamp" | "current_timestamp()")
        || s.strip_prefix("current_timestamp(")
            .and_then(|v| v.strip_suffix(')'))
            .is_some_and(|n| matches!(n, "0" | "1" | "2" | "3" | "4" | "5" | "6"))
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DefaultValue {
    Keep,
    Absent,
    Null,
    Literal(String),
    CurrentTimestamp,
}

impl DefaultValue {
    pub(super) fn sql(&self, e: Engine, kind: &str, size: &str, nullable: bool) -> Result<String> {
        match self {
            Self::Keep | Self::Absent => anyhow::bail!("请选择默认值"),
            Self::Null => {
                ensure!(nullable, "非空字段不能使用 NULL 默认值");
                Ok("NULL".into())
            }
            Self::Literal(v) => {
                ensure!(!v.contains('\0'), "默认值包含空字符");
                if matches!(e, Engine::Sqlite | Engine::PostgreSql) {
                    Ok(format!("'{}'", v.replace('\'', "''")))
                } else if e.mysql() {
                    ensure!(
                        !matches!(
                            kind,
                            "text"
                                | "tinytext"
                                | "mediumtext"
                                | "longtext"
                                | "blob"
                                | "longblob"
                                | "json"
                        ),
                        "该类型不支持普通文本默认值"
                    );
                    literal(v)
                } else {
                    Ok(format!("N'{}'", v.replace('\'', "''")))
                }
            }
            Self::CurrentTimestamp => {
                ensure!(
                    matches!(
                        kind,
                        "timestamp"
                            | "timestamptz"
                            | "datetime"
                            | "datetime2"
                            | "smalldatetime"
                            | "datetimeoffset"
                    ) || (e == Engine::SqlServer && kind == "date"),
                    "当前时间默认值需要日期时间类型"
                );
                if e.mysql() && !size.trim().is_empty() {
                    let n = size.trim().parse::<u8>()?;
                    ensure!(n <= 6, "时间精度无效");
                    Ok(format!("CURRENT_TIMESTAMP({n})"))
                } else {
                    Ok("CURRENT_TIMESTAMP".into())
                }
            }
        }
    }
}
impl Definition {
    pub fn new(column: Column) -> Self {
        Self {
            column,
            mysql_engine: None,
            sqlite_implicit_null: false,
            size: String::new(),
            modifier: String::new(),
            display_width: None,
            charset: None,
            collation: None,
            default: None,
            constraint: None,
            extra: String::new(),
            comment: String::new(),
            special: false,
        }
    }
    pub fn draft(&self) -> Revision {
        Revision {
            default: DefaultValue::Keep,
            pk: self.column.pk,
            auto: self.auto(),
            name: self.column.name.clone(),
            kind: self.column.kind.clone(),
            size: self.size.clone(),
            nullable: self.column.nullable,
            comment: self.comment.clone(),
        }
    }
    pub fn auto(&self) -> bool {
        self.extra.eq_ignore_ascii_case("auto_increment")
            || matches!(
                self.extra.as_str(),
                "identity" | "serial" | "identity always"
            )
    }
    pub fn supports_layout(&self, e: Engine) -> bool {
        if e.mysql() {
            return self.locked(e).is_none();
        }
        self.column.base
            && !self.special
            && (!self.column.managed || self.auto())
            && (self.auto() || self.column.pk || self.locked(e).is_none())
            && types(e).contains(&self.column.kind.as_str())
            && (!self.column.pk || self.extra.is_empty() || self.auto())
    }
    pub fn locked(&self, e: Engine) -> Option<&'static str> {
        if e == Engine::SqlServer && self.column.pk {
            return Some("SQL Server 主键");
        }
        if self.column.managed && !(e != Engine::SqlServer && self.auto()) {
            return Some(if self.auto() {
                "标识列"
            } else {
                "生成列"
            });
        }
        if !(self.column.base || e.mysql() && self.mysql_engine.is_some()) {
            return Some("未确认是基表");
        }
        if e.mysql()
            && self
                .extra
                .to_ascii_lowercase()
                .contains("default_generated")
            && !self
                .default
                .as_deref()
                .is_some_and(|v| current_time(&v.to_ascii_lowercase()))
        {
            return Some("表达式默认值");
        }
        if self.special {
            return Some("特殊字段属性");
        }
        if !types(e).contains(&self.column.kind.as_str()) {
            return Some("暂不支持此类型");
        }
        None
    }

    pub(super) fn attributes(&self, e: Engine, f: &Revision) -> Result<String> {
        let mut sql = declaration(e, &f.kind, &f.size)?;
        if let Some(width) = &self.display_width
            && f.kind == self.column.kind
        {
            ensure!(
                !width.is_empty() && width.bytes().all(|b| b.is_ascii_digit()),
                "显示宽度无效"
            );
            sql.push_str(&format!("({width})"));
        }
        if !self.modifier.is_empty() {
            ensure!(
                e.mysql()
                    && matches!(
                        self.modifier.as_str(),
                        "unsigned" | "unsigned zerofill" | "zerofill"
                    )
                    && (f.kind == self.column.kind
                        || integer_type(&f.kind) && integer_type(&self.column.kind)),
                "带符号属性的字段不支持切换类型"
            );
            sql.push_str(&format!(" {}", self.modifier));
        }
        if text_type(&f.kind) {
            if let Some(cs) = &self.charset {
                sql.push_str(&format!(" CHARACTER SET {}", token(cs)?));
            }
            if let Some(coll) = &self.collation {
                sql.push_str(&format!(" COLLATE {}", token(coll)?));
            }
        }
        sql.push_str(if f.nullable { " NULL" } else { " NOT NULL" });
        if e.mysql() {
            let temporal = matches!(f.kind.as_str(), "timestamp" | "datetime");
            let extra = self.extra.to_ascii_lowercase();
            if !matches!(f.default, DefaultValue::Keep | DefaultValue::Absent) {
                let value = f.default.sql(e, &f.kind, &f.size, f.nullable)?;
                sql.push_str(&format!(" DEFAULT {value}"));
            } else if f.default == DefaultValue::Keep
                && let Some(v) = &self.default
            {
                sql.push_str(" DEFAULT ");
                if extra.contains("default_generated")
                    || (matches!(self.column.kind.as_str(), "timestamp" | "datetime")
                        && current_time(&v.to_ascii_lowercase()))
                {
                    ensure!(
                        temporal && current_time(&v.to_ascii_lowercase()),
                        "无法保留表达式默认值"
                    );
                    sql.push_str(v);
                } else {
                    sql.push_str(&literal(v)?);
                }
            }
            if f.auto {
                sql.push_str(" AUTO_INCREMENT");
            }
            let attr = extra.trim_start_matches("default_generated").trim();
            let attr = if attr == "auto_increment" { "" } else { attr };
            if !attr.is_empty() {
                ensure!(
                    temporal && attr.strip_prefix("on update ").is_some_and(current_time),
                    "无法保留特殊字段属性"
                );
                sql.push_str(&format!(" {attr}"));
            }
            if !f.comment.is_empty() {
                sql.push_str(&format!(" COMMENT {}", literal(&f.comment)?));
            }
        }
        Ok(sql)
    }
}

impl Design {
    pub fn checked_steps(
        &self,
        e: Engine,
        current: &[Definition],
        indexes: &[StoredIndex],
    ) -> Result<Vec<String>> {
        ensure!(
            self.alter
                && !current.is_empty()
                && self.original.as_ref() == current
                && self.original_indexes.as_ref() == indexes,
            "表结构已变化，已停止提交。请重新打开表设计"
        );
        let cols = current.iter().map(|d| d.column.clone()).collect::<Vec<_>>();
        self.steps(e, &cols)
    }
    pub fn name_at<'a>(&'a self, i: usize, col: &'a Column) -> &'a str {
        self.edits.get(&i).map_or(&col.name, |f| &f.name)
    }
    pub(super) fn changes(
        &self,
        e: Engine,
        cols: &[Column],
        order: &[usize],
    ) -> Result<Vec<String>> {
        let mut sql = Vec::new();
        let table = self.target.sql(e);
        let drop_default = |sql: &mut Vec<String>, old: &Definition| -> Result<()> {
            if e == Engine::SqlServer {
                if let Some(name) = &old.constraint {
                    sql.push(format!(
                        "ALTER TABLE {table} DROP CONSTRAINT {};",
                        e.quote(name)
                    ));
                } else {
                    ensure!(old.default.is_none(), "无法读取默认约束名");
                }
            }
            Ok(())
        };
        for &i in &self.removed {
            let old = self.original.get(i).context("字段不存在")?;
            ensure!(
                self.alter
                    && cols.get(i) == Some(&old.column)
                    && old.locked(e).is_none()
                    && !old.column.pk
                    && !old.auto()
                    && !self.edits.contains_key(&i),
                "字段不可删除或已变化"
            );
            drop_default(&mut sql, old)?;
            let name = e.quote(&old.column.name);
            sql.push(if e.mysql() {
                format!("DROP COLUMN {name}")
            } else {
                format!("ALTER TABLE {table} DROP COLUMN {name};")
            });
        }
        ensure!(self.edits.keys().all(|i| *i < cols.len()), "字段不存在");
        // Move each out-of-place column after the previous surviving column. Use
        // the final name as the anchor, including when the anchor was renamed.
        let mut remaining = (0..cols.len())
            .filter(|i| !self.removed.contains(i))
            .collect::<BTreeSet<_>>();
        let mut prev = None;
        for &i in order.iter().filter(|&&i| i < cols.len()) {
            let moved = remaining.first() != Some(&i);
            remaining.remove(&i);
            let after = prev;
            prev = Some(i);
            if !moved && !self.edits.contains_key(&i) {
                continue;
            }
            let old = self.original.get(i).context("缺少原字段信息")?;
            ensure!(
                self.alter && cols.get(i) == Some(&old.column) && old.supports_layout(e),
                "字段 {} 不支持直接调整",
                old.column.name
            );
            let draft = old.draft();
            let f = self.edits.get(&i).unwrap_or(&draft);
            let mut attributes = draft.clone();
            attributes.pk = f.pk;
            attributes.auto = f.auto;
            if f.auto && f.default == DefaultValue::Absent {
                attributes.default = DefaultValue::Absent;
            }
            ensure!(
                old.locked(e).is_none() || f == &attributes,
                "主键和自增列只支持调整主键、自增和位置"
            );
            if !moved && f.auto == draft.auto && *f == attributes {
                continue;
            }
            let from = &old.column.name;
            let rename = from != &f.name;
            if rename {
                ensure!(
                    !cols
                        .iter()
                        .enumerate()
                        .any(|(j, c)| j != i && c.name.to_lowercase() == f.name.to_lowercase()),
                    "目标字段名已存在"
                );
            }
            let id = e.quote(from);
            // A default-only change should not rebuild the column or restate
            // unrelated attributes. MySQL temporal functions need MODIFY COLUMN.
            if e.mysql()
                && !moved
                && f.auto == old.auto()
                && !matches!(
                    f.default,
                    DefaultValue::Keep | DefaultValue::CurrentTimestamp
                )
                && !rename
                && old.column.kind == f.kind
                && old.size == f.size
                && old.column.nullable == f.nullable
                && old.comment == f.comment
            {
                let action = if f.default == DefaultValue::Absent {
                    "DROP DEFAULT".to_owned()
                } else {
                    format!(
                        "SET DEFAULT {}",
                        f.default.sql(e, &f.kind, &f.size, f.nullable)?
                    )
                };
                sql.push(format!("ALTER COLUMN {id} {action}"));
                continue;
            }
            if e == Engine::Sqlite {
                ensure!(rename && !self.rebuild(e), "此操作需要重建表");
                sql.push(format!(
                    "ALTER TABLE {table} RENAME COLUMN {id} TO {};",
                    e.quote(&f.name)
                ));
                continue;
            }
            if e == Engine::PostgreSql {
                sql.extend(self.postgres_changes(old, f)?);
                continue;
            }
            let ty = old
                .attributes(e, f)
                .with_context(|| format!("字段 {from} 的定义无效"))?;
            if e.mysql() {
                let op = if rename {
                    format!("CHANGE COLUMN {id} {}", e.quote(&f.name))
                } else {
                    format!("MODIFY COLUMN {id}")
                };
                let position = if !moved {
                    String::new()
                } else if let Some(j) = after {
                    format!(" AFTER {}", e.quote(self.name_at(j, &cols[j])))
                } else {
                    " FIRST".to_owned()
                };
                sql.push(format!("{op} {ty}{position}"));
            } else {
                if f.default != DefaultValue::Keep {
                    drop_default(&mut sql, old)?;
                }
                if old.column.kind != f.kind
                    || old.size != f.size
                    || old.column.nullable != f.nullable
                {
                    sql.push(format!("ALTER TABLE {table} ALTER COLUMN {id} {ty};"));
                }
                if rename {
                    let path = format!("{table}.{id}").replace('\'', "''");
                    let to = f.name.replace('\'', "''");
                    sql.push(format!("EXEC sys.sp_rename N'{path}', N'{to}', N'COLUMN';"));
                }
                if !matches!(f.default, DefaultValue::Keep | DefaultValue::Absent) {
                    let value = f.default.sql(e, &f.kind, &f.size, f.nullable)?;
                    let prefix = old
                        .constraint
                        .as_ref()
                        .map(|n| format!("CONSTRAINT {} ", e.quote(n)))
                        .unwrap_or_default();
                    sql.push(format!(
                        "ALTER TABLE {table} ADD {prefix}DEFAULT {value} FOR {};",
                        e.quote(&f.name)
                    ));
                }
            }
        }
        Ok(sql)
    }
}
