use super::*;
use mysql_async::{
    Conn, OptsBuilder, Row, SslOpts, Value, consts::ColumnType::*, from_row_opt, prelude::Queryable,
};

pub(super) async fn connect(p: Profile) -> Result<(Conn, Option<ssh::Tunnel>)> {
    let tunnel = ssh::open(&p).await?;
    let opts = OptsBuilder::default()
        .ip_or_hostname(p.host)
        .tcp_port(tunnel.as_ref().map_or(p.port, |t| t.port))
        .resolved_ips(
            tunnel
                .as_ref()
                .map(|_| vec![std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)]),
        )
        .prefer_socket(false)
        .user(Some(p.user))
        .pass(Some(p.password))
        .db_name((!p.database.is_empty()).then_some(p.database.as_str()))
        .ssl_opts((!p.insecure).then(SslOpts::default))
        .init(vec!["SET NAMES utf8mb4"]);
    Ok((Conn::new(opts).await?, tunnel))
}

pub(super) async fn run(p: Profile, job: Query) -> Result<Reply> {
    let db = p.database.clone();
    let (mut conn, _tunnel) = connect(p).await?;
    match job {
        Query::Test => Ok(Reply::Message("连接成功".into())),
        Query::Databases => {
            let rows: Vec<Row> = conn.query("SHOW DATABASES").await?;
            Ok(Reply::Databases(
                rows.into_iter()
                    .map(from_row_opt)
                    .collect::<Result<_, _>>()?,
            ))
        }
        Query::Tables => {
            let rows: Vec<Row> = conn
                .query(
                    "SELECT TABLE_SCHEMA,TABLE_NAME,TABLE_TYPE,COALESCE(TABLE_COMMENT,'') FROM information_schema.TABLES
                 WHERE TABLE_SCHEMA=DATABASE() ORDER BY TABLE_NAME",
                )
                .await?;
            let mut tables = TableList::default();
            for row in rows {
                let (schema, name, kind, comment): (String, String, String, String) =
                    from_row_opt(row)?;
                tables.push(
                    Table {
                        schema,
                        name,
                        view: kind != "BASE TABLE",
                    },
                    if kind == "VIEW" {
                        String::new()
                    } else {
                        comment
                    },
                );
            }
            Ok(Reply::Tables(tables))
        }
        Query::Columns(t) => Ok(Reply::Columns(columns(&mut conn, &t).await?)),
        Query::Modify(edit) => {
            ensure!(
                edit.table.schema.is_empty() || edit.table.schema == db,
                "当前数据库与目标不一致"
            );
            let mut tx = conn.start_transaction(Default::default()).await?;
            // Acquire the table's metadata lock before checking engine and column flags.
            tx.query_drop(format!(
                "SELECT 1 FROM {} LIMIT 0",
                edit.table.sql(Engine::MySql)
            ))
            .await?;
            ensure!(
                columns(&mut tx, &edit.table).await? == edit.columns,
                CHANGED
            );
            if let Some((lock, expected)) = edit.lock {
                bind(&mut tx, edit.args.iter().flatten().cloned().collect()).await?;
                let rows: Vec<Row> = tx.query(lock).await?;
                ensure!(rows.len() == 1, CONFLICT);
                let current = decode(rows.into_iter().next().unwrap())?;
                ensure!(
                    current.iter().eq(expected.iter().map(|c| &c.value)),
                    CONFLICT
                );
            }
            tx.exec_drop(edit.sql, edit.args).await?;
            let affected = tx.affected_rows();
            let warnings = tx.get_warnings();
            if affected != 1 || warnings != 0 {
                tx.rollback().await?;
                ensure!(warnings == 0, "写入产生警告，已回滚，请检查数据类型和长度");
                anyhow::bail!(CONFLICT)
            }
            tx.commit().await?;
            Ok(Reply::Message(edit.message.into()))
        }
        Query::Stream(sql, mut out, args) => {
            bind(&mut conn, args).await?;
            let mut result = conn.query_iter(sql).await?;
            loop {
                let cols = result.columns_ref();
                if !cols.is_empty() {
                    out.headers(
                        cols.iter()
                            .map(|c| std::str::from_utf8(c.name_ref()).map(str::to_owned))
                            .collect::<Result<_, _>>()?,
                    )?;
                } else {
                    out.grid.affected += result.affected_rows();
                }
                while let Some(row) = result.next().await? {
                    if out.grid.more {
                        continue;
                    }
                    let values = decode(row)?;
                    out.row(values)?;
                }
                if result.columns().is_none() {
                    break;
                }
            }
            out.finish()
        }
    }
}

async fn columns(conn: &mut impl Queryable, t: &Table) -> Result<Vec<Column>> {
    // COLUMN_KEY can report PRI for a UNIQUE NOT NULL index on a table without a primary key.
    let rows: Vec<Row> = conn
        .exec(
            "SELECT c.COLUMN_NAME,c.DATA_TYPE,COALESCE(k.CONSTRAINT_NAME,''),c.IS_NULLABLE,
                c.EXTRA,COALESCE(t.ENGINE,''),c.COLUMN_COMMENT
         FROM information_schema.COLUMNS c JOIN information_schema.TABLES t
         ON c.TABLE_SCHEMA=t.TABLE_SCHEMA AND c.TABLE_NAME=t.TABLE_NAME
         LEFT JOIN information_schema.KEY_COLUMN_USAGE k
         ON k.TABLE_SCHEMA=c.TABLE_SCHEMA AND k.TABLE_NAME=c.TABLE_NAME
            AND k.COLUMN_NAME=c.COLUMN_NAME AND k.CONSTRAINT_NAME='PRIMARY'
         WHERE c.TABLE_SCHEMA=DATABASE() AND c.TABLE_NAME=? ORDER BY c.ORDINAL_POSITION",
            (&t.name,),
        )
        .await?;
    ensure!(!rows.is_empty(), "表不存在或无权查看");
    let mut cols = Vec::new();
    for row in rows {
        let (name, kind, key, nullable, extra, engine, comment): (
            String,
            String,
            String,
            String,
            String,
            String,
            String,
        ) = from_row_opt(row)?;
        let mut c = Column {
            comment: (!comment.is_empty()).then(|| comment.into()),
            name,
            kind,
            pk: key == "PRIMARY",
            editable: false,
            nullable: nullable == "YES",
            base: !t.view && engine.eq_ignore_ascii_case("InnoDB"),
            managed: extra.contains("VIRTUAL GENERATED")
                || extra.contains("STORED GENERATED")
                || extra.contains("auto_increment"),
        };
        c.editable = c.base && !c.managed && !c.pk && c.supported(Engine::MySql);
        cols.push(c);
    }
    Ok(cols)
}

fn decode(row: Row) -> Result<Vec<Option<String>>> {
    let columns = row.columns();
    row.unwrap()
        .into_iter()
        .zip(columns.iter())
        .map(|(v, c)| match v {
            Value::NULL => Ok(None),
            Value::Bytes(b)
                if c.character_set() == 63
                    && matches!(
                        c.column_type(),
                        MYSQL_TYPE_STRING
                            | MYSQL_TYPE_VAR_STRING
                            | MYSQL_TYPE_VARCHAR
                            | MYSQL_TYPE_BIT
                            | MYSQL_TYPE_GEOMETRY
                            | MYSQL_TYPE_BLOB
                            | MYSQL_TYPE_LONG_BLOB
                            | MYSQL_TYPE_MEDIUM_BLOB
                            | MYSQL_TYPE_TINY_BLOB
                    ) =>
            {
                Ok(Some(format!("0x{}", hex::encode(b))))
            }
            Value::Bytes(b) => Ok(Some(String::from_utf8(b)?)),
            _ => anyhow::bail!("未知 MySQL 文本协议值"),
        })
        .collect()
}
async fn bind(conn: &mut impl Queryable, args: Vec<String>) -> Result<()> {
    if !args.is_empty() {
        let vars = (1..=args.len())
            .map(|i| format!("@qd_{i}=CONVERT(? USING utf8mb4)"))
            .collect::<Vec<_>>()
            .join(", ");
        conn.exec_drop(format!("SET {vars}"), args).await?;
    }
    Ok(())
}
