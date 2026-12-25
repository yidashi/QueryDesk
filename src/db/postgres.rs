use super::*;
use futures_util::TryStreamExt;
use tokio_postgres::{
    Config, GenericClient, NoTls, SimpleQueryMessage,
    config::SslMode,
    types::{Format, IsNull, ToSql, Type},
};

// PostgreSQL infers each parameter type from the column. Send the original text
// using the protocol's text format, never interpolating cell values into SQL.
#[derive(Debug)]
struct Param(Option<String>);
impl ToSql for Param {
    fn to_sql(
        &self,
        _: &Type,
        out: &mut bytes::BytesMut,
    ) -> Result<IsNull, Box<dyn std::error::Error + Send + Sync>> {
        if let Some(s) = &self.0 {
            out.extend_from_slice(s.as_bytes());
            Ok(IsNull::No)
        } else {
            Ok(IsNull::Yes)
        }
    }
    fn accepts(_: &Type) -> bool {
        true
    }
    fn encode_format(&self, _: &Type) -> Format {
        Format::Text
    }
    tokio_postgres::types::to_sql_checked!();
}

mod structure;
pub(super) use structure::{copy, structure};
struct Session {
    client: tokio_postgres::Client,
    _guard: tokio_util::task::AbortOnDropHandle<std::result::Result<(), tokio_postgres::Error>>,
    _tunnel: Option<ssh::Tunnel>,
}
async fn connect(p: Profile) -> Result<Session> {
    let tunnel = ssh::open(&p).await?;
    let mut cfg = Config::new();
    cfg.host(&p.host)
        .user(&p.user)
        .password(&p.password)
        .dbname(if p.database.is_empty() {
            "postgres"
        } else {
            &p.database
        })
        .application_name("QueryDesk");
    if let Some(t) = &tunnel {
        cfg.hostaddr(std::net::Ipv4Addr::LOCALHOST.into())
            .port(t.port);
    } else {
        cfg.port(p.port);
    }
    let (client, task) = if p.insecure {
        let (c, conn) = cfg.ssl_mode(SslMode::Disable).connect(NoTls).await?;
        (c, tokio::spawn(conn))
    } else {
        let roots =
            rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        // Keep the same ring provider as the MySQL TLS client and avoid
        // selecting a process-wide provider when using multiple drivers.
        #[allow(deprecated)]
        let provider = rustls::crypto::ring::default_provider();
        let tls = rustls::ClientConfig::builder_with_provider(provider.into())
            .with_safe_default_protocol_versions()?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let (c, conn) = cfg
            .ssl_mode(SslMode::Require)
            .connect(tokio_postgres_rustls::MakeRustlsConnect::new(tls))
            .await?;
        (c, tokio::spawn(conn))
    };
    let _guard = tokio_util::task::AbortOnDropHandle::new(task);
    Ok(Session {
        client,
        _guard,
        _tunnel: tunnel,
    })
}
pub(super) async fn run(p: Profile, job: Query) -> Result<Reply> {
    let mut session = connect(p).await?;
    let client = &mut session.client;
    match job {
        Query::Test => Ok(Reply::Message("连接成功".into())),
        Query::Databases => {
            let rows=client.query("SELECT datname FROM pg_database WHERE datallowconn AND NOT datistemplate AND has_database_privilege(datname,'CONNECT') ORDER BY datname",&[]).await?;
            Ok(Reply::Databases(rows.iter().map(|r| r.get(0)).collect()))
        }
        Query::Tables => {
            let rows=client.query("SELECT n.nspname,c.relname,c.relkind IN ('v','m','f'),coalesce(obj_description(c.oid,'pg_class'),'')
                FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace
                WHERE c.relkind IN ('r','p','v','m','f') AND n.nspname !~ '^pg_' AND n.nspname <> 'information_schema'
                AND has_schema_privilege(n.oid,'USAGE') ORDER BY 1,2",&[]).await?;
            let mut list = TableList::default();
            for row in rows {
                list.push(
                    Table {
                        schema: row.try_get(0)?,
                        name: row.try_get(1)?,
                        view: row.try_get(2)?,
                    },
                    row.try_get(3)?,
                );
            }
            Ok(Reply::Tables(list))
        }
        Query::Columns(t) => Ok(Reply::Columns(columns(client, &t).await?)),
        Query::Stream(sql, mut out, args) => {
            if args.is_empty() {
                let stream = client.simple_query_raw(&sql).await?;
                tokio::pin!(stream);
                while let Some(msg) = stream.try_next().await? {
                    match msg {
                        SimpleQueryMessage::RowDescription(cols) => {
                            out.headers(cols.iter().map(|c| c.name().to_owned()).collect())?
                        }
                        SimpleQueryMessage::Row(row) => out.row(
                            (0..row.len())
                                .map(|i| row.try_get(i).map(|s| s.map(str::to_owned)))
                                .collect::<Result<_, _>>()?,
                        )?,
                        SimpleQueryMessage::CommandComplete(n) => {
                            out.grid.affected = out.grid.affected.saturating_add(n)
                        }
                        _ => {}
                    }
                }
            } else {
                let stmt = client.prepare(&sql).await?;
                out.headers(stmt.columns().iter().map(|c| c.name().to_owned()).collect())?;
                let rows = client
                    .query_raw(&stmt, args.into_iter().map(|v| Param(Some(v))))
                    .await?;
                tokio::pin!(rows);
                while let Some(row) = rows.try_next().await? {
                    out.row(decode(&row)?)?;
                }
            }
            out.finish()
        }
        Query::Modify(edit) => {
            let tx = client.transaction().await?;
            tx.batch_execute(&format!(
                "LOCK TABLE {} IN ROW EXCLUSIVE MODE",
                edit.table.sql(Engine::PostgreSql)
            ))
            .await?;
            ensure!(columns(&tx, &edit.table).await? == edit.columns, CHANGED);
            let params = edit.args.into_iter().map(Param).collect::<Vec<_>>();
            let params = params
                .iter()
                .map(|p| p as &(dyn ToSql + Sync))
                .collect::<Vec<_>>();
            if let Some((lock, expected)) = edit.lock {
                let rows = tx
                    .query(&pg_text_query(&lock, &edit.columns), &params)
                    .await?;
                ensure!(
                    rows.len() == 1
                        && decode(&rows[0])?
                            .iter()
                            .eq(expected.iter().map(|c| &c.value)),
                    CONFLICT
                );
            }
            ensure!(tx.execute(&edit.sql, &params).await? == 1, CONFLICT);
            tx.commit().await?;
            Ok(Reply::Message(edit.message.into()))
        }
    }
}
fn decode(row: &tokio_postgres::Row) -> Result<Vec<Option<String>>> {
    Ok((0..row.len())
        .map(|i| row.try_get(i))
        .collect::<Result<_, _>>()?)
}
async fn columns(c: &impl GenericClient, t: &Table) -> Result<Vec<Column>> {
    let rows=c.query("SELECT a.attname,CASE ty.typname WHEN 'int2' THEN 'smallint' WHEN 'int4' THEN 'integer' WHEN 'int8' THEN 'bigint' ELSE ty.typname END,
        NOT a.attnotnull, EXISTS(SELECT 1 FROM pg_index i WHERE i.indrelid=c.oid AND i.indisprimary AND a.attnum=ANY(i.indkey[0:i.indnkeyatts-1])),
        a.attidentity<>'' OR a.attgenerated<>'',c.relkind IN ('r','p'),col_description(c.oid,a.attnum)
        FROM pg_catalog.pg_attribute a JOIN pg_catalog.pg_class c ON c.oid=a.attrelid
        JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace JOIN pg_catalog.pg_type ty ON ty.oid=a.atttypid
        WHERE n.nspname=$1 AND c.relname=$2 AND a.attnum>0 AND NOT a.attisdropped ORDER BY a.attnum",
        &[&t.schema,&t.name]).await?;
    ensure!(!rows.is_empty(), "表不存在或无权查看");
    let mut cols = Vec::new();
    for row in rows {
        let mut col = Column {
            name: row.try_get(0)?,
            kind: row.try_get(1)?,
            nullable: row.try_get(2)?,
            pk: row.try_get(3)?,
            managed: row.try_get(4)?,
            base: !t.view && row.try_get(5)?,
            comment: row.try_get::<_, Option<&str>>(6)?.map(Into::into),
            editable: false,
        };
        col.editable = col.base && !col.managed && !col.pk && col.supported(Engine::PostgreSql);
        cols.push(col);
    }
    Ok(cols)
}
