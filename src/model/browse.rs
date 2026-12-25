use super::*;
use anyhow::Context;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Eq,
    Ne,
    Gt,
    Ge,
    Lt,
    Le,
    Contains,
    Starts,
    Null,
    NotNull,
}
impl Op {
    pub const ALL: [Self; 10] = [
        Self::Eq,
        Self::Ne,
        Self::Contains,
        Self::Starts,
        Self::Gt,
        Self::Ge,
        Self::Lt,
        Self::Le,
        Self::Null,
        Self::NotNull,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Eq => "=",
            Self::Ne => "<>",
            Self::Gt => ">",
            Self::Ge => ">=",
            Self::Lt => "<",
            Self::Le => "<=",
            Self::Contains => "包含",
            Self::Starts => "开头是",
            Self::Null => "IS NULL",
            Self::NotNull => "IS NOT NULL",
        }
    }
    pub fn takes_value(self) -> bool {
        !matches!(self, Self::Null | Self::NotNull)
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub column: String,
    pub op: Op,
    pub value: String,
}
#[derive(Default, Debug, Clone, PartialEq, Eq)]
pub struct Browse {
    pub rules: Vec<Rule>,
    pub sort: Option<(String, bool)>,
}

fn fields(engine: Engine, cols: &[Column]) -> String {
    if cols.is_empty() {
        return "*".into();
    }
    cols.iter()
        .map(|c| engine.quote(&c.name))
        .collect::<Vec<_>>()
        .join(", ")
}
impl Engine {
    // Reads use typed parameters on SQL Server and connection-local bound values
    // on MySQL, preserving the text protocol for decimals, dates and binary data.
    fn read_param(self, n: usize) -> String {
        match self {
            Self::MySql | Self::MariaDb => format!("@qd_{n}"),
            Self::SqlServer | Self::PostgreSql | Self::Sqlite => self.parameter(n),
        }
    }
}
impl Browse {
    pub fn select(
        &self,
        engine: Engine,
        t: &Table,
        cols: &[Column],
        page: Option<usize>,
    ) -> Result<(String, Vec<String>)> {
        let column = |name: &str| {
            cols.iter()
                .find(|c| c.name == name)
                .with_context(|| format!("字段 {name} 已不存在，请清除筛选或排序"))
        };
        let mut sql = format!("SELECT {} FROM {}", fields(engine, cols), t.sql(engine));
        let mut args = vec![];
        let mut conditions = vec![];
        for r in &self.rules {
            let c = column(&r.column)?;
            let name = engine.quote(&c.name);
            let op = r.op.label();
            if !r.op.takes_value() {
                conditions.push(format!("{name} {op}"));
                continue;
            }
            let mut param = engine.read_param(args.len() + 1);
            if matches!(r.op, Op::Contains | Op::Starts) {
                let mut v = String::new();
                if r.op == Op::Contains {
                    v.push('%');
                }
                for ch in r.value.chars() {
                    if matches!(ch, '!' | '%' | '_') || (engine == Engine::SqlServer && ch == '[') {
                        v.push('!');
                    }
                    v.push(ch);
                }
                v.push('%');
                args.push(v);
                conditions.push(format!("{name} LIKE {param} ESCAPE '!'"));
            } else {
                ensure!(
                    c.valid_value(&Some(r.value.clone())),
                    "{} 需要整数条件",
                    c.name
                );
                if engine.mysql() && c.integer() {
                    param = format!("CAST({param} AS DECIMAL(20,0))");
                }
                conditions.push(format!("{name} {op} {param}"));
                args.push(r.value.clone());
            }
        }
        if !conditions.is_empty() {
            sql.push_str(&format!(" WHERE {}", conditions.join(" AND ")));
        }
        let mut order = vec![];
        if let Some((name, desc)) = &self.sort {
            order.push(format!(
                "{} {}",
                engine.quote(&column(name)?.name),
                if *desc { "DESC" } else { "ASC" }
            ));
        }
        for c in cols.iter().filter(|c| c.pk) {
            if self.sort.as_ref().is_none_or(|(name, _)| name != &c.name) {
                order.push(engine.quote(&c.name));
            }
        }
        if order.is_empty() && engine == Engine::SqlServer && page.is_some() {
            order.push("(SELECT NULL)".into());
        }
        if !order.is_empty() {
            sql.push_str(&format!(" ORDER BY {}", order.join(", ")));
        }
        if let Some(page) = page {
            let offset = page.saturating_mul(PAGE_SIZE);
            let count = PAGE_SIZE + 1;
            sql.push_str(&match engine {
                Engine::MySql | Engine::MariaDb | Engine::Sqlite | Engine::PostgreSql => {
                    format!(" LIMIT {count} OFFSET {offset}")
                }
                Engine::SqlServer => format!(" OFFSET {offset} ROWS FETCH NEXT {count} ROWS ONLY"),
            });
        }
        if engine == Engine::PostgreSql && !args.is_empty() {
            sql = pg_text_query(&sql, cols);
        }
        Ok((sql, args))
    }
}

// Bound PostgreSQL queries use the binary protocol. Ask the server for text
// representations after filtering and ordering by the original types.
pub(crate) fn pg_text_query(sql: &str, cols: &[Column]) -> String {
    let fields = cols
        .iter()
        .map(|c| {
            let name = Engine::PostgreSql.quote(&c.name);
            format!("{name}::text AS {name}")
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("SELECT {fields} FROM ({sql}) AS qd_rows")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    Default,
    Null,
    Value(String),
}
#[derive(Debug, Clone)]
pub enum Change {
    Insert(Vec<Input>),
    Delete(Vec<Cell>),
}
pub struct Plan {
    pub table: Table,
    pub columns: Vec<Column>,
    pub sql: String,
    pub args: Vec<Option<String>>,
    pub lock: Option<(String, Vec<Cell>)>,
    pub message: &'static str,
}
impl Edit {
    pub(crate) fn prepare(self, engine: Engine) -> Result<Plan> {
        let (sql, args) = self.statement(engine)?;
        Ok(Plan {
            table: self.table,
            columns: self.columns,
            sql,
            args,
            lock: None,
            message: "已更新 1 行",
        })
    }
}
impl Change {
    pub fn prepare(&self, engine: Engine, table: &Table, columns: &[Column]) -> Result<Plan> {
        ensure!(
            !table.view && !columns.is_empty() && columns.iter().all(|c| c.base),
            "当前对象不支持增删记录"
        );
        let target = table.sql(engine);
        let mut args = vec![];
        let (sql, lock, message) = match self {
            Self::Insert(inputs) => {
                ensure!(inputs.len() == columns.len(), "列信息已变化，请刷新");
                let mut names = vec![];
                let mut params = vec![];
                for (c, v) in columns.iter().zip(inputs) {
                    let value = match v {
                        Input::Default => continue,
                        Input::Null => None,
                        Input::Value(s) => Some(s.clone()),
                    };
                    ensure!(
                        c.can_insert(engine),
                        "{} 由数据库生成或类型暂不支持",
                        c.name
                    );
                    c.check_input(engine, &value)?;
                    args.push(value);
                    names.push(engine.quote(&c.name));
                    params.push(engine.parameter(args.len()));
                }
                let values = if names.is_empty() {
                    match engine {
                        Engine::SqlServer | Engine::Sqlite | Engine::PostgreSql => {
                            "DEFAULT VALUES".into()
                        }
                        Engine::MySql | Engine::MariaDb => "() VALUES ()".into(),
                    }
                } else {
                    format!("({}) VALUES ({})", names.join(", "), params.join(", "))
                };
                (
                    format!("INSERT INTO {target} {values}"),
                    None,
                    "已新增 1 行",
                )
            }
            Self::Delete(row) => {
                ensure!(
                    columns.len() == row.len() && row.iter().all(|c| !c.truncated),
                    "行数据不完整，不能删除"
                );
                let mut predicates = vec![];
                let mut read = vec![];
                for (c, cell) in columns.iter().zip(row).filter(|(c, _)| c.pk) {
                    ensure!(
                        c.safe_key(engine) && cell.value.is_some() && c.valid_value(&cell.value),
                        "主键类型不支持或值不完整"
                    );
                    args.push(cell.value.clone());
                    predicates.push(engine.exact(c, args.len()));
                    read.push(engine.compare(c, engine.read_param(args.len())));
                }
                ensure!(!args.is_empty(), "没有主键，无法安全删除");
                let (hint, suffix) = match engine {
                    Engine::MySql | Engine::MariaDb | Engine::PostgreSql => ("", " FOR UPDATE"),
                    Engine::Sqlite => ("", ""),
                    Engine::SqlServer => (" WITH (UPDLOCK,HOLDLOCK)", ""),
                };
                let select = format!(
                    "SELECT {} FROM {target}{hint} WHERE {}{suffix}",
                    fields(engine, columns),
                    read.join(" AND ")
                );
                (
                    format!("DELETE FROM {target} WHERE {}", predicates.join(" AND ")),
                    Some((select, row.clone())),
                    "已删除 1 行",
                )
            }
        };
        Ok(Plan {
            table: table.clone(),
            columns: columns.to_vec(),
            sql,
            args,
            lock,
            message,
        })
    }
}
impl Column {
    pub fn can_insert(&self, engine: Engine) -> bool {
        self.base
            && !self.managed
            && (self.supported(engine)
                || matches!(
                    self.kind.as_str(),
                    "decimal"
                        | "numeric"
                        | "datetime"
                        | "datetime2"
                        | "date"
                        | "time"
                        | "bit"
                        | "char"
                        | "nchar"
                ))
    }
    pub fn check_input(&self, engine: Engine, value: &Option<String>) -> Result<()> {
        ensure!(
            self.nullable || value.is_some(),
            "{} 不允许 NULL",
            self.name
        );
        ensure!(self.valid_value(value), "{} 需要整数", self.name);
        if engine == Engine::SqlServer && matches!(self.kind.as_str(), "varchar" | "char") {
            ensure!(
                value.as_deref().is_none_or(str::is_ascii),
                "SQL Server 的 varchar 和 char 列仅允许写入 ASCII 字符。中文请使用 nvarchar 列"
            );
        }
        Ok(())
    }
}
