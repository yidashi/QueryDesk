use super::*;
use chrono::{FixedOffset, NaiveDate, NaiveDateTime, NaiveTime};
use futures_util::TryStreamExt;
use tiberius::{
    AuthMethod, Client, ColumnData, ColumnType, Config, EncryptionLevel, FromSql, QueryItem, Row,
    ToSql,
};
use tokio::net::TcpStream;
use tokio_util::compat::{Compat, TokioAsyncWriteCompatExt};

pub(super) type Connection = Client<Compat<TcpStream>>;

pub(super) async fn connect(p: Profile) -> Result<(Connection, Option<ssh::Tunnel>)> {
    let tunnel = ssh::open(&p).await?;
    let mut config = Config::new();
    config.host(&p.host);
    config.port(p.port);
    config.authentication(AuthMethod::sql_server(p.user, p.password));
    if !p.database.is_empty() {
        config.database(p.database);
    }
    config.encryption(EncryptionLevel::Required);
    if p.insecure {
        config.trust_cert();
    }
    let tcp = match &tunnel {
        Some(t) => TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, t.port)).await?,
        None => TcpStream::connect((p.host.as_str(), p.port)).await?,
    };
    tcp.set_nodelay(true)?;
    Ok((Client::connect(config, tcp.compat_write()).await?, tunnel))
}

pub(super) async fn run(p: Profile, job: Query) -> Result<Reply> {
    let (mut conn, _tunnel) = connect(p).await?;
    match job {
        Query::Test => Ok(Reply::Message("连接成功".into())),
        Query::Databases => {
            let rows = conn.simple_query(
                "SELECT name FROM sys.databases WHERE HAS_DBACCESS(name)=1 AND state=0 ORDER BY name"
            ).await?.into_first_result().await?;
            Ok(Reply::Databases(
                rows.iter().map(|r| text(r, 0)).collect::<Result<_>>()?,
            ))
        }
        Query::Tables => {
            let rows = conn
                .simple_query(
                    "SELECT s.name,o.name,o.type,TRY_CONVERT(nvarchar(4000),ep.value)
                 FROM sys.objects o JOIN sys.schemas s ON s.schema_id=o.schema_id
                 LEFT JOIN sys.extended_properties ep ON ep.class=1 AND ep.major_id=o.object_id
                    AND ep.minor_id=0 AND ep.name=N'MS_Description'
                 WHERE o.type IN ('U','V') AND o.is_ms_shipped=0 ORDER BY s.name,o.name",
                )
                .await?
                .into_first_result()
                .await?;
            let mut tables = TableList::default();
            for row in rows {
                tables.push(
                    Table {
                        schema: text(&row, 0)?,
                        name: text(&row, 1)?,
                        view: text(&row, 2)?.trim() != "U",
                    },
                    row.try_get::<&str, _>(3)?.unwrap_or_default().to_owned(),
                );
            }
            Ok(Reply::Tables(tables))
        }
        Query::Columns(table) => Ok(Reply::Columns(columns(&mut conn, &table).await?)),
        Query::Modify(edit) => {
            let params: Vec<_> = edit.args.iter().map(|arg| arg as &dyn ToSql).collect();
            // Keep transaction control outside sp_executesql. Hold a lock through the metadata check.
            conn.simple_query(format!(
                "SET XACT_ABORT ON; SET ANSI_WARNINGS ON; BEGIN TRANSACTION;
                 SELECT TOP (1) 1 FROM {} WITH (HOLDLOCK)",
                edit.table.sql(Engine::SqlServer)
            ))
            .await?
            .into_results()
            .await?;
            // Dropping this dedicated connection also rolls back on any early error.
            ensure!(
                columns(&mut conn, &edit.table).await? == edit.columns,
                CHANGED
            );
            if let Some((lock, expected)) = edit.lock {
                let rows = conn.query(lock, &params).await?.into_first_result().await?;
                ensure!(rows.len() == 1, CONFLICT);
                let current = rows[0]
                    .cells()
                    .map(|(c, v)| value(c.column_type(), v))
                    .collect::<Result<Vec<_>>>()?;
                ensure!(
                    current.iter().eq(expected.iter().map(|c| &c.value)),
                    CONFLICT
                );
            }
            let sql = edit.sql;
            let sql = format!("{sql}; IF @@ROWCOUNT <> 1 THROW 50001, N'{CONFLICT}', 1;");
            conn.execute(sql, &params).await?;
            conn.simple_query("COMMIT TRANSACTION")
                .await?
                .into_results()
                .await?;
            Ok(Reply::Message(edit.message.into()))
        }
        Query::Stream(mut sql, mut out, args) => {
            // QueryStream doesn't expose DONE counts. Ask for the count in the same batch
            // only for direct DML in the editor. Never modify or re-execute export SQL.
            let dml = out.csv.is_none()
                && matches!(
                    sql.split_whitespace()
                        .next()
                        .unwrap_or("")
                        .to_ascii_uppercase()
                        .as_str(),
                    "INSERT" | "UPDATE" | "DELETE" | "MERGE"
                );
            const COUNT: &str = "__querydesk_affected_rows";
            if dml {
                sql.push_str(&format!("\n;SELECT ROWCOUNT_BIG() AS [{COUNT}]"));
            }
            let params: Vec<_> = args.iter().map(|arg| arg as &dyn ToSql).collect();
            let mut stream = if params.is_empty() {
                conn.simple_query(sql).await?
            } else {
                conn.query(sql, &params).await?
            };
            let mut is_count = false;
            while let Some(item) = stream.try_next().await? {
                match item {
                    QueryItem::Metadata(meta) => {
                        let names: Vec<_> =
                            meta.columns().iter().map(|c| c.name().to_owned()).collect();
                        is_count = dml && names == [COUNT];
                        if !is_count {
                            out.headers(names)?;
                        }
                    }
                    QueryItem::Row(row) if is_count => {
                        out.grid.affected = row
                            .try_get::<i64, _>(0)?
                            .context("无法读取影响行数")?
                            .try_into()?
                    }
                    QueryItem::Row(row) if !out.grid.more => out.row(
                        row.cells()
                            .map(|(c, v)| value(c.column_type(), v))
                            .collect::<Result<_>>()?,
                    )?,
                    QueryItem::Row(_) => {}
                }
            }
            out.finish()
        }
    }
}

fn text(row: &Row, i: usize) -> Result<String> {
    Ok(row
        .try_get::<&str, _>(i)?
        .context("对象元数据缺失")?
        .to_owned())
}

async fn columns(conn: &mut Connection, t: &Table) -> Result<Vec<Column>> {
    let rows = conn.query(
       "SELECT c.name,TYPE_NAME(c.user_type_id),c.is_nullable,
         CAST(CASE WHEN EXISTS(SELECT 1 FROM sys.index_columns ic JOIN sys.indexes i
            ON ic.object_id=i.object_id AND ic.index_id=i.index_id
            WHERE i.is_primary_key=1 AND ic.object_id=c.object_id AND ic.column_id=c.column_id AND ic.key_ordinal>0)
            THEN 1 ELSE 0 END AS bit),
         CAST(CASE WHEN o.type='U' THEN 1 ELSE 0 END AS bit),
         CAST(CASE WHEN c.is_computed=1 OR c.is_identity=1 OR c.system_type_id=189 THEN 1 ELSE 0 END AS bit),
         TRY_CONVERT(nvarchar(4000),ep.value)
         FROM sys.columns c JOIN sys.objects o ON o.object_id=c.object_id
         JOIN sys.schemas s ON s.schema_id=o.schema_id
         LEFT JOIN sys.extended_properties ep ON ep.class=1 AND ep.major_id=c.object_id
            AND ep.minor_id=c.column_id AND ep.name=N'MS_Description'
         WHERE s.name=@P1 AND o.name=@P2 AND o.type IN ('U','V') ORDER BY c.column_id",
         &[&t.schema,&t.name]).await?.into_first_result().await?;
    ensure!(!rows.is_empty(), "表不存在或无权查看");
    let mut cols = vec![];
    for row in rows {
        let flag = |i: usize| -> Result<bool> { row.try_get(i)?.context("字段属性缺失") };
        let mut c = Column {
            comment: row
                .try_get::<&str, _>(6)?
                .filter(|s| !s.is_empty())
                .map(Into::into),
            name: text(&row, 0)?,
            kind: text(&row, 1)?,
            nullable: flag(2)?,
            pk: flag(3)?,
            editable: false,
            base: !t.view && flag(4)?,
            managed: flag(5)?,
        };
        c.editable = c.base && !c.managed && !c.pk && c.supported(Engine::SqlServer);
        cols.push(c);
    }
    Ok(cols)
}

fn decimal(number: i128, scale: usize) -> String {
    if scale == 0 {
        return number.to_string();
    }
    let mut digits = format!("{:0width$}", number.unsigned_abs(), width = scale + 1);
    digits.insert(digits.len() - scale, '.');
    if number < 0 {
        digits.insert(0, '-');
    }
    digits
}

fn value(kind: ColumnType, v: &ColumnData<'static>) -> Result<Option<String>> {
    use ColumnData::*;
    Ok(match v {
        U8(n) => n.map(|v| v.to_string()),
        I16(n) => n.map(|v| v.to_string()),
        I32(n) => n.map(|v| v.to_string()),
        I64(n) => n.map(|v| v.to_string()),
        F32(n) => n.map(|v| v.to_string()),
        // Tiberius maps variable-length MONEY to Money and fixed SMALLMONEY to Money4.
        F64(Some(_)) if matches!(kind, ColumnType::Money | ColumnType::Money4) => {
            anyhow::bail!(
                "MONEY / SMALLMONEY 可能损失精度，请使用 CAST(列名 AS decimal(19,4)) 查询"
            )
        }
        F64(n) => n.map(|v| v.to_string()),
        Bit(n) => n.map(|v| v.to_string()),
        Guid(n) => n.map(|v| v.to_string()),
        Xml(n) => n.as_ref().map(|v| v.to_string()),
        String(n) => n.as_ref().map(|v| v.to_string()),
        Binary(n) => n.as_ref().map(|b| format!("0x{}", hex::encode(b))),
        Numeric(n) => n.map(|v| decimal(v.value(), v.scale() as usize)),
        DateTime(_) | SmallDateTime(_) | DateTime2(_) => {
            NaiveDateTime::from_sql(v)?.map(|v| v.to_string())
        }
        Time(_) => NaiveTime::from_sql(v)?.map(|v| v.to_string()),
        Date(_) => NaiveDate::from_sql(v)?.map(|v| v.to_string()),
        DateTimeOffset(_) => chrono::DateTime::<FixedOffset>::from_sql(v)?.map(|v| v.to_rfc3339()),
    })
}

#[cfg(test)]
mod tests {
    use super::{ColumnData, ColumnType, value};

    #[test]
    fn money_requires_decimal_cast_without_affecting_float_or_null() {
        let number = ColumnData::F64(Some(1.125));
        for kind in [ColumnType::Money, ColumnType::Money4] {
            assert!(value(kind, &number).is_err());
            assert_eq!(value(kind, &ColumnData::F64(None)).unwrap(), None);
        }
        assert_eq!(
            value(ColumnType::Float8, &number).unwrap().as_deref(),
            Some("1.125")
        );
    }

    #[test]
    fn exact_numeric() {
        assert_eq!(super::decimal(-1, 4), "-0.0001");
        assert_eq!(super::decimal(-12340, 2), "-123.40");
        assert_eq!(super::decimal(100, 0), "100");
    }
}
