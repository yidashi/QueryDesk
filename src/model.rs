pub mod design;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

mod browse;
mod row_sql;
pub use row_sql::RowSql;
mod transfer;
pub use browse::*;
pub use transfer::*;
pub const PAGE_SIZE: usize = 200;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Engine {
    #[default]
    MySql,
    SqlServer,
    PostgreSql,
    Sqlite,
    MariaDb,
}
impl Engine {
    pub const ALL: [Self; 5] = [
        Self::MySql,
        Self::SqlServer,
        Self::PostgreSql,
        Self::Sqlite,
        Self::MariaDb,
    ];
    pub fn port(self) -> u16 {
        match self {
            Self::MySql | Self::MariaDb => 3306,
            Self::SqlServer => 1433,
            Self::PostgreSql => 5432,
            Self::Sqlite => 0,
        }
    }
    pub fn mysql(self) -> bool {
        matches!(self, Self::MySql | Self::MariaDb)
    }
    pub fn has_schemas(self) -> bool {
        matches!(self, Self::PostgreSql | Self::SqlServer)
    }
    pub fn identifier_len(self, s: &str) -> usize {
        match self {
            Self::PostgreSql => s.len(),
            Self::SqlServer => s.encode_utf16().count(),
            _ => s.chars().count(),
        }
    }
    pub fn identifier_limit(self) -> usize {
        match self {
            Self::PostgreSql => 63,
            Self::SqlServer => 128,
            Self::Sqlite => usize::MAX,
            _ => 64,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ssh {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub private_key: bool,
    pub key_file: String,
    pub fingerprint: String,
}

impl Default for Ssh {
    fn default() -> Self {
        Self {
            enabled: false,
            host: String::new(),
            port: 22,
            user: String::new(),
            private_key: false,
            key_file: String::new(),
            fingerprint: String::new(),
        }
    }
}

impl Ssh {
    pub fn validate_host(&self) -> Result<()> {
        ensure!(
            self.enabled && !self.host.trim().is_empty() && self.port > 0,
            "请填写 SSH 主机和端口"
        );
        Ok(())
    }
    pub fn validate(&self, secret: &str) -> Result<()> {
        if !self.enabled {
            return Ok(());
        }
        self.validate_host()?;
        ensure!(
            !self.fingerprint.is_empty(),
            "请在 SSH 页获取并核对主机指纹"
        );
        ensure!(!self.user.trim().is_empty(), "请填写 SSH 用户名");
        if self.private_key {
            ensure!(!self.key_file.trim().is_empty(), "请选择 SSH 私钥文件");
        } else {
            ensure!(!secret.is_empty(), "请填写 SSH 密码");
        }
        Ok(())
    }
    fn same_gateway(&self, other: &Self) -> bool {
        self.enabled == other.enabled
            && (!self.enabled
                || (self.host.eq_ignore_ascii_case(&other.host) && self.port == other.port))
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub name: String,
    pub engine: Engine,
    pub host: String,
    pub port: u16,
    pub user: String,
    #[serde(skip)]
    pub password: String,
    pub ssh: Ssh,
    #[serde(skip)]
    pub ssh_secret: String,
    pub database: String,
    pub insecure: bool,
}

impl Profile {
    pub fn clear_secrets(&mut self) {
        use zeroize::Zeroize;
        self.password.zeroize();
        self.ssh_secret.zeroize();
    }
    pub fn address(&self) -> String {
        if self.engine == Engine::Sqlite {
            return self.host.clone();
        }
        let mut address = format!("{}:{}", self.host, self.port);
        if self.ssh.enabled {
            address.push_str(&format!("  ·  SSH {}:{}", self.ssh.host, self.ssh.port));
        }
        address
    }

    pub fn same_server(&self, other: &Self) -> bool {
        self.engine == other.engine
            && self.host == other.host
            && self.port == other.port
            && self.user == other.user
            && self.insecure == other.insecure
            && ((!self.ssh.enabled && !other.ssh.enabled) || self.ssh == other.ssh)
    }
}
impl Default for Profile {
    fn default() -> Self {
        Self {
            name: String::new(),
            engine: Engine::MySql,
            host: "localhost".into(),
            port: 3306,
            user: String::new(),
            password: String::new(),
            ssh: Ssh::default(),
            ssh_secret: String::new(),
            database: String::new(),
            insecure: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Table {
    pub schema: String,
    pub name: String,
    pub view: bool,
}

// Keep descriptions out of Table identity (tree keys, open tabs and copy targets).
#[derive(Debug, Default)]
pub struct TableList {
    tables: Vec<Table>,
    comments: Vec<String>,
}

impl TableList {
    pub fn push(&mut self, table: Table, comment: String) {
        self.tables.push(table);
        self.comments.push(comment);
    }

    pub fn as_slice(&self) -> &[Table] {
        &self.tables
    }

    pub fn comment(&self, index: usize) -> &str {
        &self.comments[index]
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub comment: Option<std::sync::Arc<str>>,
    pub name: String,
    pub kind: String,
    pub pk: bool,
    pub editable: bool,
    pub nullable: bool,
    pub base: bool,
    pub managed: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cell {
    pub value: Option<String>,
    pub truncated: bool,
    // SQLite values can have a different storage class from their declared type.
    pub sqlite_type: Option<rusqlite::types::Type>,
}

#[derive(Debug, Clone, Default)]
pub struct Grid {
    pub headers: Vec<String>,
    pub rows: Vec<Vec<Cell>>,
    pub more: bool,
    pub affected: u64,
}

#[derive(Debug, Clone)]
pub struct Edit {
    pub table: Table,
    pub columns: Vec<Column>,
    pub row: Vec<Cell>,
    pub index: usize,
    pub new: Option<String>,
}

#[derive(Clone)]
pub enum Job {
    SshFingerprint,
    Transfer(Box<Transfer>),
    Test,
    Databases,
    Tables,
    Columns(Table),
    Structure(Table),
    ApplyDesign(Box<design::Design>),
    Page(Table, Vec<Column>, usize),
    Browse(Table, Vec<Column>, Browse, usize),
    Change(Table, Vec<Column>, Change),
    Sql(String),
    Update(Edit),
    Export(String, PathBuf),
    Snapshot(std::sync::Arc<Grid>, Vec<usize>, PathBuf),
}

#[derive(Debug)]
pub enum Reply {
    Message(String),
    Databases(Vec<String>),
    Tables(TableList),
    Columns(Vec<Column>),
    Structure(Vec<design::Definition>, Vec<design::StoredIndex>),
    Grid(Grid),
    Results(Vec<Grid>),
}

impl Engine {
    pub fn quote(self, name: &str) -> String {
        match self {
            Self::MySql | Self::MariaDb => format!("`{}`", name.replace('`', "``")),
            Self::PostgreSql | Self::Sqlite => format!("\"{}\"", name.replace('"', "\"\"")),
            Self::SqlServer => format!("[{}]", name.replace(']', "]]")),
        }
    }

    fn parameter(self, index: usize) -> String {
        match self {
            Self::MySql | Self::MariaDb | Self::Sqlite => "?".into(),
            Self::PostgreSql => format!("${index}"),
            Self::SqlServer => format!("@P{index}"),
        }
    }

    fn exact(self, column: &Column, index: usize) -> String {
        self.compare(column, self.parameter(index))
    }
    fn compare(self, column: &Column, p: String) -> String {
        let name = self.quote(&column.name);
        // MySQL can coerce text parameters to double in integer comparisons.
        // DECIMAL(20,0) covers the full signed and unsigned BIGINT ranges.
        match (self, column.integer()) {
            (Self::MySql | Self::MariaDb, true) => format!("{name} = CAST({p} AS DECIMAL(20,0))"),
            (Self::Sqlite, _) => format!("{name} COLLATE BINARY = {p}"),
            (Self::PostgreSql, false) => format!("{name}::text COLLATE \"C\" = {p}"),
            (Self::PostgreSql | Self::SqlServer, true) => format!("{name} = {p}"),
            // Compare the same encoding byte for byte, including trailing spaces.
            (Self::MySql | Self::MariaDb, false) => format!(
                "CAST(CONVERT({name} USING utf8mb4) AS BINARY) = CAST(CONVERT({p} USING utf8mb4) AS BINARY)"
            ),
            (Self::SqlServer, false) => format!(
                "CONVERT(varbinary(max), CONVERT(nvarchar(max), {name})) = CONVERT(varbinary(max), CONVERT(nvarchar(max), {p}))"
            ),
        }
    }
}

impl Table {
    pub fn sql(&self, engine: Engine) -> String {
        if self.schema.is_empty() {
            engine.quote(&self.name)
        } else {
            format!(
                "{}.{}",
                engine.quote(&self.schema),
                engine.quote(&self.name)
            )
        }
    }

    pub fn page(&self, engine: Engine, cols: &[Column], page: usize) -> String {
        Browse::default()
            .select(engine, self, cols, Some(page))
            .expect("no criteria")
            .0
    }
}

impl Column {
    fn integer(&self) -> bool {
        matches!(
            self.kind.as_str(),
            "tinyint" | "smallint" | "mediumint" | "int" | "bigint" | "integer"
        )
    }

    fn valid_value(&self, cell: &Option<String>) -> bool {
        !self.integer()
            || cell
                .as_deref()
                .is_none_or(|v| v.parse::<i64>().is_ok() || v.parse::<u64>().is_ok())
    }

    pub fn supported(&self, engine: Engine) -> bool {
        self.safe_key(engine)
            || (engine.mysql()
                && matches!(
                    self.kind.as_str(),
                    "tinytext" | "text" | "mediumtext" | "longtext"
                ))
    }

    pub fn safe_key(&self, engine: Engine) -> bool {
        self.integer()
            || matches!(self.kind.as_str(), "varchar" | "nvarchar")
            || (matches!(engine, Engine::Sqlite | Engine::PostgreSql) && self.kind == "text")
    }
}

impl Edit {
    /// Check whether the existing row can be edited, independently of the proposed value.
    pub fn check_eligibility(&self, engine: Engine) -> Result<()> {
        ensure!(!self.table.view, "视图只读");
        ensure!(
            self.columns.len() == self.row.len() && self.index < self.row.len(),
            "列信息已变化，请刷新"
        );
        let target = &self.columns[self.index];
        let old = &self.row[self.index];
        ensure!(
            target.editable && !target.pk && target.supported(engine) && !old.truncated,
            "当前单元格只读"
        );
        ensure!(target.valid_value(&old.value), "整数格式错误");
        ensure!(self.columns.iter().any(|col| col.pk), "无主键的表只读");
        for (col, cell) in self.columns.iter().zip(&self.row).filter(|(col, _)| col.pk) {
            ensure!(
                col.safe_key(engine)
                    && !cell.truncated
                    && cell.value.is_some()
                    && col.valid_value(&cell.value),
                "主键类型不支持或主键值不完整"
            );
        }
        Ok(())
    }

    pub fn statement(&self, engine: Engine) -> Result<(String, Vec<Option<String>>)> {
        self.check_eligibility(engine)?;
        let target = &self.columns[self.index];
        let old = &self.row[self.index];
        target.check_input(engine, &self.new)?;
        let mut args = vec![self.new.clone()];
        let mut predicates = Vec::new();
        for (col, cell) in self.columns.iter().zip(&self.row).filter(|(col, _)| col.pk) {
            args.push(cell.value.clone());
            predicates.push(engine.exact(col, args.len()));
        }
        let name = engine.quote(&target.name);
        if old.value.is_none() {
            predicates.push(format!("{name} IS NULL"));
        } else {
            args.push(old.value.clone());
            predicates.push(engine.exact(target, args.len()));
        }
        let sql = format!(
            "UPDATE {} SET {name} = {} WHERE {}",
            self.table.sql(engine),
            engine.parameter(1),
            predicates.join(" AND ")
        );
        Ok((sql, args))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit() -> Edit {
        let mut columns = Vec::new();
        for name in ["a", "b", "value"] {
            let pk = name != "value";
            columns.push(Column {
                comment: None,
                name: name.into(),
                kind: if pk { "int" } else { "varchar" }.into(),
                pk,
                editable: !pk,
                nullable: !pk,
                base: true,
                managed: false,
            });
        }
        Edit {
            table: Table {
                schema: "s".into(),
                name: "t".into(),
                view: false,
            },
            columns,
            row: ["1", "2", "old"]
                .map(|s| Cell {
                    value: Some(s.into()),
                    ..Default::default()
                })
                .into(),
            index: 2,
            new: Some("don't interpolate".into()),
        }
    }

    #[test]
    fn filters_are_bound_and_order_breaks_ties_on_remaining_keys() {
        let e = edit();
        let mut browse = Browse {
            sort: Some(("b".into(), true)),
            rules: vec![
                Rule {
                    column: "value".into(),
                    op: Op::Contains,
                    value: "a'%_![b".into(),
                },
                Rule {
                    column: "a".into(),
                    op: Op::NotNull,
                    value: "unused".into(),
                },
            ],
        };
        for engine in [Engine::MySql, Engine::SqlServer] {
            let (sql, args) = browse
                .select(engine, &e.table, &e.columns, Some(2))
                .unwrap();
            assert!(!sql.contains("a'"));
            assert!(sql.contains("IS NOT NULL") && sql.contains("OFFSET 400"));
            if engine == Engine::MySql {
                assert!(sql.contains("ORDER BY `b` DESC, `a`"));
                assert_eq!(args, ["%a'!%!_!![b%"]);
            } else {
                assert!(sql.contains("ORDER BY [b] DESC, [a]"));
                assert_eq!(args, ["%a'!%!_!!![b%"]);
            }
        }
        browse.rules[0].column = "missing".into();
        assert!(
            browse
                .select(Engine::MySql, &e.table, &e.columns, None)
                .is_err()
        );
    }
    #[test]
    fn delete_requires_original_row_complete_key_and_base_table() {
        let mut e = edit();
        for engine in [Engine::MySql, Engine::SqlServer] {
            let change = Change::Delete(e.row.clone());
            let plan = change.prepare(engine, &e.table, &e.columns).unwrap();
            assert_eq!(plan.args, vec![Some("1".into()), Some("2".into())]);
            assert!(plan.sql.contains(" WHERE ") && plan.sql.contains(" AND "));
            assert!(
                plan.lock
                    .as_ref()
                    .unwrap()
                    .0
                    .contains(if engine == Engine::MySql {
                        "FOR UPDATE"
                    } else {
                        "UPDLOCK"
                    })
            );
        }
        e.row[2].truncated = true;
        assert!(
            Change::Delete(e.row.clone())
                .prepare(Engine::MySql, &e.table, &e.columns)
                .is_err()
        );
        e.row[2].truncated = false;
        e.columns.iter_mut().for_each(|c| c.pk = false);
        assert!(
            Change::Delete(e.row.clone())
                .prepare(Engine::SqlServer, &e.table, &e.columns)
                .is_err()
        );
        e.table.view = true;
        assert!(
            Change::Insert(vec![Input::Default; 3])
                .prepare(Engine::MySql, &e.table, &e.columns)
                .is_err()
        );
    }
    #[test]
    fn inserts_distinguish_managed_fields_defaults_empty_and_null() {
        let mut e = edit();
        e.columns[0].managed = true;
        for engine in [Engine::MySql, Engine::SqlServer] {
            for input in [Input::Null, Input::Value(String::new())] {
                let plan = Change::Insert(vec![
                    Input::Default,
                    Input::Value("5".into()),
                    input.clone(),
                ])
                .prepare(engine, &e.table, &e.columns)
                .unwrap();
                assert_eq!(
                    plan.args[1],
                    if input == Input::Null {
                        None
                    } else {
                        Some(String::new())
                    }
                );
                assert!(!plan.sql.contains(&engine.quote("a")));
            }
            assert!(
                Change::Insert(vec![
                    Input::Value("2".into()),
                    Input::Default,
                    Input::Default
                ])
                .prepare(engine, &e.table, &e.columns)
                .is_err()
            );
        }
    }
    #[test]
    fn delimiters_are_escaped() {
        assert_eq!(Engine::MySql.quote("a`b"), "`a``b`");
        assert_eq!(Engine::SqlServer.quote("a]b"), "[a]]b]");
    }

    #[test]
    fn composite_key_and_original_are_bound() {
        let e = edit();
        for engine in [Engine::MySql, Engine::SqlServer] {
            let (sql, args) = e.statement(engine).unwrap();
            assert!(!sql.contains("interpolate"));
            assert_eq!(
                args,
                vec![
                    e.new.clone(),
                    Some("1".into()),
                    Some("2".into()),
                    Some("old".into())
                ]
            );
            assert!(sql.contains(&engine.quote("a")) && sql.contains(&engine.quote("b")));
        }
    }

    #[test]
    fn missing_key_rejected() {
        let mut e = edit();
        for c in &mut e.columns {
            c.pk = false;
        }
        assert!(e.statement(Engine::MySql).is_err());
    }

    #[test]
    fn null_is_distinct_from_empty() {
        let mut e = edit();
        e.row[2].value = None;
        e.new = Some(String::new());
        let (sql, args) = e.statement(Engine::SqlServer).unwrap();
        assert!(sql.contains("[value] IS NULL"));
        assert_eq!(
            args,
            vec![Some(String::new()), Some("1".into()), Some("2".into())]
        );
    }

    #[test]
    fn passwords_are_never_stored() {
        let p = Profile {
            password: "never-save".into(),
            ..Default::default()
        };
        let mut json = serde_json::to_value(p).unwrap();
        assert!(json.get("password").is_none());
        json["password"] = "ignored".into();
        assert!(
            serde_json::from_value::<Profile>(json)
                .unwrap()
                .password
                .is_empty()
        );
    }

    #[test]
    fn paging_orders_by_both_keys_and_fetches_lookahead() {
        let mut e = edit();
        assert_eq!(
            e.table.page(Engine::MySql, &e.columns, 1),
            "SELECT `a`, `b`, `value` FROM `s`.`t` ORDER BY `a`, `b` LIMIT 201 OFFSET 200"
        );
        assert_eq!(
            e.table.page(Engine::SqlServer, &e.columns, 0),
            "SELECT [a], [b], [value] FROM [s].[t] ORDER BY [a], [b] OFFSET 0 ROWS FETCH NEXT 201 ROWS ONLY"
        );
        e.columns.iter_mut().for_each(|c| c.pk = false);
        assert!(
            e.table
                .page(Engine::SqlServer, &e.columns, 2)
                .contains("ORDER BY (SELECT NULL) OFFSET 400")
        );
    }

    #[test]
    fn guards_against_lossy_key_and_text_comparisons() {
        let mut e = edit();
        e.columns[0].kind = "bigint".into();
        e.row[0].value = Some(u64::MAX.to_string());
        e.row[2].value = Some("Old ".into());
        let (sql, args) = e.statement(Engine::MySql).unwrap();
        assert_eq!(args[1], Some(u64::MAX.to_string()));
        assert_eq!(args[3].as_deref(), Some("Old "));
        assert!(sql.contains("`a` = CAST(? AS DECIMAL(20,0))"));
        assert!(sql.contains("CAST(CONVERT(`value` USING utf8mb4) AS BINARY)"));
        assert_eq!(sql.matches('?').count(), args.len());
        e.row[0].value = Some("1".into());
        let (sql, _) = e.statement(Engine::SqlServer).unwrap();
        assert!(sql.contains(
            "SET [value] = @P1 WHERE [a] = @P2 AND [b] = @P3 AND CONVERT(varbinary(max),"
        ));
        assert!(sql.ends_with("CONVERT(varbinary(max), CONVERT(nvarchar(max), @P4))"));
    }

    #[test]
    fn sql_server_varchar_rejects_only_non_ascii_writes() {
        let mut e = edit();
        e.row[2].value = Some("旧值".into());
        for new in [None, Some(String::new()), Some("ABC 123".into())] {
            e.new = new;
            assert!(e.statement(Engine::SqlServer).is_ok());
        }
        e.new = Some("新值".into());
        assert!(
            e.statement(Engine::SqlServer)
                .unwrap_err()
                .to_string()
                .contains("ASCII")
        );
        assert_eq!(e.statement(Engine::MySql).unwrap().1[0], e.new);
        e.columns[2].kind = "nvarchar".into();
        assert_eq!(e.statement(Engine::SqlServer).unwrap().1[0], e.new);
    }

    #[test]
    fn sql_server_varchar_eligibility_ignores_draft_and_retains_guards() {
        let mut e = edit();
        e.row[2].value = Some("原值".into());
        e.new = e.row[2].value.clone();
        assert!(e.check_eligibility(Engine::SqlServer).is_ok());
        assert!(e.statement(Engine::SqlServer).is_err());
        for replacement in [Some("ASCII".into()), None] {
            e.new = replacement;
            let (_, args) = e.statement(Engine::SqlServer).unwrap();
            assert_eq!(args[0], e.new);
            assert_eq!(args.last(), Some(&e.row[2].value));
        }
        e.row[0].truncated = true;
        assert!(e.check_eligibility(Engine::SqlServer).is_err());
    }

    #[test]
    fn unsafe_updates_are_rejected() {
        let changes: &[fn(&mut Edit)] = &[
            |e| e.table.view = true,
            |e| e.row[1].value = None,
            |e| e.row[0].value = Some("invalid".into()),
            |e| e.row[1].truncated = true,
            |e| e.columns[0].kind = "float".into(),
            |e| e.columns[2].editable = false,
            |e| e.row[2].truncated = true,
            |e| e.index = 0,
            |e| e.index = 3,
            |e| e.row.clear(),
            |e| {
                e.columns[2].nullable = false;
                e.new = None;
            },
        ];
        for change in changes {
            let mut e = edit();
            change(&mut e);
            for engine in [Engine::MySql, Engine::SqlServer] {
                assert!(e.statement(engine).is_err(), "{e:?}");
            }
        }
    }
}
