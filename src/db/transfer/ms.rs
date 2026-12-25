use super::super::sqlserver::Connection;
use super::*;
use futures_util::TryStreamExt;
use std::collections::BTreeMap;
use tiberius::{ColumnData, IntoSql, QueryItem, Row};
const E: Engine = Engine::SqlServer;

fn declaration(kind: &str, length: i16, precision: u8, scale: u8) -> Result<String> {
    Ok(match kind {
        "bigint" | "int" | "tinyint" | "smallint" | "bit" | "date" | "datetime"
        | "smalldatetime" | "uniqueidentifier" | "real" | "money" | "smallmoney" => kind.into(),
        "decimal" | "numeric" => format!("{kind}({precision},{scale})"),
        "float" => format!("float({precision})"),
        "datetime2" | "time" | "datetimeoffset" => format!("{kind}({scale})"),
        "char" | "nchar" | "varchar" | "nvarchar" | "binary" | "varbinary" => {
            let n = if length == -1 {
                "max".into()
            } else if kind.starts_with('n') {
                (length / 2).to_string()
            } else {
                length.to_string()
            };
            format!("{kind}({n})")
        }
        _ => anyhow::bail!("暂不支持复制 SQL Server 字段类型 {kind}"),
    })
}

use crate::model::design::{default_value, integer};
fn text(row: &Row, i: usize) -> Result<&str> {
    row.try_get(i)?.context("读取表结构失败")
}
#[derive(Default)]
struct Index {
    primary: bool,
    clustered: bool,
    unique: bool,
    keys: Vec<String>,
    included: Vec<String>,
}
struct Structure {
    ddl: String,
    names: String,
    expressions: String,
    count: usize,
    identity: bool,
}
async fn structure(c: &mut Connection, t: &Transfer) -> Result<Structure> {
    let binds: &[&dyn tiberius::ToSql] = &[&t.from.schema, &t.from.name];
    let cols=c.query("SELECT c.name,TYPE_NAME(c.user_type_id),c.max_length,c.precision,c.scale,c.is_nullable,
        c.is_computed,c.is_identity,CONVERT(varchar(50),ic.seed_value),CONVERT(varchar(50),ic.increment_value),
        c.collation_name,d.definition,c.default_object_id,c.is_sparse,c.is_filestream
        FROM sys.columns c JOIN sys.tables o ON o.object_id=c.object_id
        JOIN sys.schemas s ON s.schema_id=o.schema_id
        LEFT JOIN sys.identity_columns ic ON ic.object_id=o.object_id AND ic.column_id=c.column_id
        LEFT JOIN sys.default_constraints d ON d.object_id=c.default_object_id
        WHERE s.name=@P1 AND o.name=@P2 ORDER BY c.column_id",binds).await?.into_first_result().await?;
    ensure!(!cols.is_empty(), "找不到源表或无法读取元数据");
    let mut defs = vec![];
    let mut names = vec![];
    let mut expressions = vec![];
    let mut identity = false;
    for r in cols {
        let name = E.quote(text(&r, 0)?);
        let kind = text(&r, 1)?;
        let ty = declaration(
            kind,
            r.try_get(2)?.context("缺少长度")?,
            r.try_get(3)?.context("缺少精度")?,
            r.try_get(4)?.context("缺少小数位数")?,
        )?;
        let flag = |i: usize| r.try_get::<bool, _>(i)?.context("缺少列属性");
        ensure!(
            !flag(6)? && !flag(13)? && !flag(14)?,
            "无法还原特殊列 {name}"
        );
        let mut decl = format!("{name} {ty}");
        if let Some(coll) = r.try_get::<&str, _>(10)? {
            decl += &format!(" COLLATE {}", token(coll)?);
        }
        if flag(7)? {
            identity = true;
            let (seed, step) = (text(&r, 8)?, text(&r, 9)?);
            ensure!(integer(seed) && integer(step), "无法读取标识列种子");
            decl += &format!(" IDENTITY({seed},{step})");
        }
        decl += if flag(5)? { " NULL" } else { " NOT NULL" };
        if r.try_get::<i32, _>(12)? != Some(0) {
            let d = default_value(text(&r, 11)?)
                .with_context(|| format!("无法复制 {name} 的默认值"))?;
            decl += &format!(" DEFAULT ({d})");
        }
        defs.push(decl);
        // Money values otherwise pass through a floating-point decoder.
        expressions.push(if matches!(kind, "money" | "smallmoney") {
            format!("CONVERT(decimal(19,4),{name})")
        } else {
            name.clone()
        });
        names.push(name);
    }
    let rows=c.query("SELECT i.name,i.is_primary_key,i.is_unique,i.type,i.has_filter,i.is_disabled,
        c.name,ic.is_descending_key,ic.is_included_column
        FROM sys.indexes i JOIN sys.tables o ON i.object_id=o.object_id JOIN sys.schemas s ON s.schema_id=o.schema_id
        JOIN sys.index_columns ic ON ic.object_id=o.object_id AND ic.index_id=i.index_id
        JOIN sys.columns c ON c.object_id=o.object_id AND c.column_id=ic.column_id
        WHERE s.name=@P1 AND o.name=@P2 AND i.index_id>0 AND i.is_hypothetical=0
        ORDER BY i.index_id,ic.key_ordinal,ic.index_column_id",binds).await?.into_first_result().await?;
    let mut indexes = BTreeMap::<String, Index>::new();
    for row in rows {
        let name = E.quote(text(&row, 0)?);
        let kind = row.try_get::<u8, _>(3)?.context("索引类型未知")?;
        let flag = |i: usize| row.try_get::<bool, _>(i)?.context("索引属性缺失");
        ensure!(
            matches!(kind, 1 | 2) && !flag(4)? && !flag(5)?,
            "索引 {name} 包含不支持的特殊属性"
        );
        let ix = indexes.entry(name).or_default();
        ix.primary = flag(1)?;
        ix.unique = flag(2)?;
        ix.clustered = kind == 1;
        let mut key = E.quote(text(&row, 6)?);
        if flag(8)? {
            ix.included.push(key);
        } else {
            if flag(7)? {
                key += " DESC";
            }
            ix.keys.push(key);
        }
    }
    let to = t.to.sql(E);
    let mut after = String::new();
    for (name, ix) in indexes {
        let mode = if ix.clustered {
            "CLUSTERED"
        } else {
            "NONCLUSTERED"
        };
        let keys = ix.keys.join(",");
        if ix.primary {
            defs.push(format!("PRIMARY KEY {mode} ({keys})"));
        } else {
            let unique = if ix.unique { "UNIQUE " } else { "" };
            after += &format!(" CREATE {unique}{mode} INDEX {name} ON {to} ({keys})");
            if !ix.included.is_empty() {
                after += &format!(" INCLUDE ({})", ix.included.join(","));
            }
            after += ";";
        }
    }
    Ok(Structure {
        ddl: format!("CREATE TABLE {to} ({});{after}", defs.join(", ")),
        count: names.len(),
        names: names.join(","),
        expressions: expressions.join(","),
        identity,
    })
}
// Keep GUIDs, binary values, dates and decimals in their native TDS representation.
struct Parameter(ColumnData<'static>);
impl<'a> IntoSql<'a> for Parameter {
    fn into_sql(self) -> ColumnData<'a> {
        self.0
    }
}
async fn execute(c: &mut Connection, sql: &str) -> Result<()> {
    c.simple_query(sql).await?.into_results().await?;
    Ok(())
}
pub(super) async fn copy(source: Profile, t: &Transfer) -> Result<()> {
    let (mut src, _src_tunnel) = sqlserver::connect(source).await.context("源连接失败")?;
    let (mut dst, _dst_tunnel) = sqlserver::connect(t.target.clone())
        .await
        .context("目标连接失败")?;
    let from = t.from.sql(E);
    let to = t.to.sql(E);
    execute(
        &mut src,
        &format!("BEGIN TRANSACTION; SELECT TOP (1) 1 FROM {from} WITH (HOLDLOCK)"),
    )
    .await?;
    let meta = structure(&mut src, t).await?;
    t.progress.check()?;
    // A private connection owns the entire transaction. Closing it on an error rolls back the DDL too.
    execute(
        &mut dst,
        "SET XACT_ABORT ON; SET ANSI_WARNINGS ON; BEGIN TRANSACTION;",
    )
    .await?;
    execute(&mut dst, &meta.ddl)
        .await
        .context("目标建表失败，请检查架构、权限和同名对象")?;
    if t.data {
        if meta.identity {
            execute(&mut dst, &format!("SET IDENTITY_INSERT {to} ON")).await?;
        }
        let mut stream = src
            .simple_query(format!(
                "SELECT {} FROM {from} WITH (HOLDLOCK)",
                meta.expressions
            ))
            .await?;
        let size = batches(meta.count);
        loop {
            t.progress.check()?;
            let mut bytes = 0;
            let mut args = Vec::new();
            let mut groups = Vec::new();
            while groups.len() < size && bytes < BUFFER {
                let Some(item) = stream.try_next().await? else {
                    break;
                };
                let QueryItem::Row(row) = item else { continue };
                ensure!(row.len() == meta.count, "源字段发生变化");
                let mut markers = Vec::with_capacity(meta.count);
                for val in row {
                    bytes += match &val {
                        ColumnData::Binary(Some(b)) => b.len(),
                        ColumnData::String(Some(s)) => s.len(),
                        _ => 16,
                    };
                    args.push(Parameter(val));
                    markers.push(format!("@P{}", args.len()));
                }
                groups.push(format!("({})", markers.join(",")));
            }
            if args.is_empty() {
                break;
            }
            let mut query = tiberius::Query::new(format!(
                "INSERT INTO {to} ({}) VALUES {}",
                meta.names,
                groups.join(",")
            ));
            for arg in args {
                query.bind(arg);
            }
            ensure!(
                query.execute(&mut dst).await?.total() == groups.len() as u64,
                "目标写入行数不一致"
            );
            t.progress.add(groups.len());
        }
        if meta.identity {
            execute(&mut dst, &format!("SET IDENTITY_INSERT {to} OFF")).await?;
        }
        let count = dst
            .simple_query(format!("SELECT COUNT_BIG(*) FROM {to}"))
            .await?
            .into_row()
            .await?
            .context("未能校验行数")?;
        ensure!(
            count.try_get::<i64, _>(0)? == Some(t.progress.rows() as i64),
            "目标行数校验失败"
        );
    }
    t.progress.check()?;
    execute(&mut dst, "COMMIT TRANSACTION")
        .await
        .context("提交结果未知，请检查目标表")?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_unicode_precision_and_identity() {
        assert_eq!(declaration("nvarchar", 120, 0, 0).unwrap(), "nvarchar(60)");
        assert_eq!(
            declaration("varbinary", -1, 0, 0).unwrap(),
            "varbinary(max)"
        );
        assert_eq!(declaration("decimal", 0, 32, 8).unwrap(), "decimal(32,8)");
        assert!(declaration("timestamp", 8, 0, 0).is_err());
        assert_eq!(default_value("((0))").unwrap(), "0");
        assert_eq!(default_value("(N'原值''a')").unwrap(), "N'原值''a'");
        assert!(default_value("('x'); SELECT 1; --')").is_err());
        assert!(default_value("(dbo.custom())").is_err());
    }
}
