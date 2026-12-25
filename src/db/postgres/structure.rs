use super::*;
use design::{Definition, Design, Index, Primary, StoredIndex, quoted, safe_constant};
use futures_util::SinkExt;
use tokio_postgres::Transaction;
const E: Engine = Engine::PostgreSql;
const SETTINGS: &str = "SET LOCAL search_path=pg_catalog; SET LOCAL standard_conforming_strings=on; SET LOCAL DateStyle='ISO, YMD'; SET LOCAL IntervalStyle='postgres'; SET LOCAL TimeZone='UTC'; SET LOCAL extra_float_digits=3;";
type Schema = (Vec<Definition>, Vec<StoredIndex>);

async fn inspect(tx: &Transaction<'_>, t: &Table, copying: bool) -> Result<Schema> {
    let cols = columns(tx, t).await?;
    ensure!(cols.iter().all(|c| c.base), "只支持普通表");
    let rows=tx.query(
        "SELECT ty.typname,format_type(a.atttypid,a.atttypmod),pg_get_expr(d.adbin,d.adrelid),
        a.attidentity::text, a.attgenerated<>'',ty.typnamespace='pg_catalog'::regnamespace,
        a.attcollation<>ty.typcollation,pg_get_serial_sequence(quote_ident(n.nspname)||'.'||quote_ident(c.relname),a.attname)
        FROM pg_attribute a JOIN pg_class c ON c.oid=a.attrelid JOIN pg_namespace n ON n.oid=c.relnamespace
        JOIN pg_type ty ON ty.oid=a.atttypid LEFT JOIN pg_attrdef d ON d.adrelid=c.oid AND d.adnum=a.attnum
        WHERE n.nspname=$1 AND c.relname=$2 AND a.attnum>0 AND NOT a.attisdropped ORDER BY a.attnum",
        &[&t.schema,&t.name]).await?;
    ensure!(rows.len() == cols.len(), "字段定义已变化");
    let mut defs = vec![];
    for (mut c, r) in cols.into_iter().zip(rows) {
        let ty: &str = r.try_get(0)?;
        let ddl: &str = r.try_get(1)?;
        c.kind = match ty {
            "int2" => "smallint",
            "int4" => "integer",
            "int8" => "bigint",
            "bpchar" => "char",
            "float4" => "real",
            "float8" => "double precision",
            "bool" => "boolean",
            other => other,
        }
        .into();
        let mut d = Definition::new(c);
        d.comment = d.column.comment.as_deref().unwrap_or_default().to_string();
        d.default = r.try_get(2)?;
        let identity: &str = r.try_get(3)?;
        let seq: Option<String> = r.try_get(7)?;
        if !identity.is_empty() {
            d.extra = if identity == "a" {
                "identity always"
            } else {
                "identity"
            }
            .into();
        } else if let Some(seq) = seq
            && d.default.as_deref() == Some(&format!("nextval({}::regclass)", quoted(&seq)))
        {
            d.extra = "serial".into();
            d.default = None;
        }
        d.special = r.try_get::<_, bool>(4)?
            || !r.try_get::<_, bool>(5)?
            || r.try_get::<_, bool>(6)?
            || ty == "char"
            || (ty == "interval" && ddl != "interval");
        if let Some((_, rest)) = ddl.split_once('(')
            && let Some((size, _)) = rest.split_once(')')
        {
            d.size = size.into();
        }
        defs.push(d);
    }
    let rows=tx.query(
        "SELECT ix.relname,i.indisprimary,i.indisunique,co.oid IS NOT NULL,
        am.amname <> 'btree' OR i.indpred IS NOT NULL OR i.indexprs IS NOT NULL OR i.indnkeyatts<>i.indnatts
        OR NOT i.indisvalid OR NOT i.indisready OR i.indisclustered OR i.indisreplident
        OR coalesce(co.condeferrable,false) OR coalesce(co.contype='x',false)
        OR coalesce((to_jsonb(i)->>'indnullsnotdistinct')::boolean,false)
        OR EXISTS(SELECT FROM generate_series(0,i.indnkeyatts-1) k JOIN pg_opclass op ON op.oid=i.indclass[k]
        LEFT JOIN pg_attribute a ON a.attrelid=c.oid AND a.attnum=i.indkey[k]
        WHERE NOT op.opcdefault OR i.indoption[k]<>0 OR i.indcollation[k]<>a.attcollation),
        ARRAY(SELECT coalesce(a.attname::text,'〈表达式〉') FROM unnest(i.indkey) WITH ORDINALITY k(num,pos)
        LEFT JOIN pg_attribute a ON a.attrelid=c.oid AND a.attnum=k.num ORDER BY k.pos)
        FROM pg_index i JOIN pg_class c ON c.oid=i.indrelid JOIN pg_namespace n ON n.oid=c.relnamespace
        JOIN pg_class ix ON ix.oid=i.indexrelid JOIN pg_am am ON am.oid=ix.relam
        LEFT JOIN pg_constraint co ON co.conindid=ix.oid AND co.conrelid=c.oid AND co.contype IN ('p','u','x')
        WHERE n.nspname=$1 AND c.relname=$2 ORDER BY ix.relname",&[&t.schema,&t.name]).await?;
    let mut keys = vec![];
    for r in rows {
        let special: bool = r.try_get(4)?;
        if special && copying {
            anyhow::bail!("无法安全复制特殊索引 {}", r.try_get::<_, String>(0)?);
        }
        let primary = r.try_get::<_, bool>(1)?.then_some(if special {
            Primary::Special
        } else {
            Primary::Standard
        });
        keys.push(StoredIndex {
            primary,
            locked: special || r.try_get::<_, bool>(3)?,
            key: Index {
                name: r.try_get(0)?,
                unique: r.try_get(2)?,
                columns: r.try_get(5)?,
            },
        });
    }
    Ok((defs, keys))
}

pub(in crate::db) async fn structure(p: Profile, t: Table, apply: Option<Design>) -> Result<Reply> {
    let mut session = connect(p).await?;
    let tx = session.client.transaction().await?;
    let mode = if apply.is_some() {
        "ACCESS EXCLUSIVE"
    } else {
        "ACCESS SHARE"
    };
    tx.batch_execute(&format!(
        "{SETTINGS} LOCK TABLE {} IN {mode} MODE",
        t.sql(E)
    ))
    .await?;
    let (mut defs, mut indexes) = inspect(&tx, &t, false).await?;
    if let Some(d) = apply {
        for step in d.checked_steps(E, &defs, &indexes)? {
            tx.batch_execute(&step).await?;
        }
        (defs, indexes) = inspect(&tx, &t, false).await?;
    }
    tx.commit().await?;
    Ok(Reply::Structure(defs, indexes))
}

fn pg_default(raw: &str) -> Result<String> {
    if raw == "now()" {
        return Ok("CURRENT_TIMESTAMP".into());
    }
    if let Ok(value) = safe_constant(raw) {
        return Ok(value);
    }
    let (v, cast) = raw.rsplit_once("::").context("不支持复制表达式默认值")?;
    ensure!(
        cast.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b" (),".contains(&b)),
        "不支持此默认值类型"
    );
    safe_constant(v)
}
fn field(d: &Definition) -> Result<String> {
    ensure!(
        !d.special && (!d.column.managed || d.auto()),
        "字段 {} 有特殊属性",
        d.column.name
    );
    let mut sql = format!(
        "{} {}",
        E.quote(&d.column.name),
        design::declaration(E, &d.column.kind, &d.size)?
    );
    if d.auto() {
        let mode = if d.extra == "identity always" {
            "ALWAYS"
        } else {
            "BY DEFAULT"
        };
        sql.push_str(&format!(" GENERATED {mode} AS IDENTITY"));
    } else if let Some(raw) = &d.default {
        sql.push_str(&format!(" DEFAULT {}", pg_default(raw)?));
    }
    if !d.column.nullable {
        sql.push_str(" NOT NULL");
    }
    Ok(sql)
}

pub(in crate::db) async fn copy(p: Profile, t: &Transfer) -> Result<()> {
    let mut src = connect(p).await.context("源连接失败")?;
    let mut dst = connect(t.target.clone()).await.context("目标连接失败")?;
    let read = src
        .client
        .build_transaction()
        .read_only(true)
        .isolation_level(tokio_postgres::IsolationLevel::RepeatableRead)
        .start()
        .await?;
    let from = t.from.sql(E);
    let to = t.to.sql(E);
    read.batch_execute(&format!(
        "{SETTINGS} SET LOCAL row_security=off; LOCK TABLE {from} IN ACCESS SHARE MODE"
    ))
    .await?;
    let table=read.query_one(
        "SELECT obj_description(oid,'pg_class') FROM pg_class
         WHERE oid=$1::text::regclass AND relkind='r' AND NOT relispartition
         AND NOT EXISTS(SELECT FROM pg_inherits WHERE inhparent=pg_class.oid OR inhrelid=pg_class.oid)",
         &[&from]).await.context("仅支持复制普通非分区表")?;
    let (defs, keys) = inspect(&read, &t.from, true).await?;
    let mut fields = defs.iter().map(field).collect::<Result<Vec<_>>>()?;
    let mut indexes = vec![];
    for k in keys {
        let cols = k
            .key
            .columns
            .iter()
            .map(|s| E.quote(s))
            .collect::<Vec<_>>()
            .join(", ");
        if let Some(kind) = k.primary {
            ensure!(kind != Primary::Special, "不支持特殊主键");
            fields.push(format!("PRIMARY KEY ({cols})"));
        } else if k.locked {
            // Special indexes were rejected during inspection. A remaining
            // locked non-primary index backs a plain UNIQUE constraint.
            fields.push(format!("UNIQUE ({cols})"));
        } else {
            indexes.push((k.key, cols));
        }
    }
    t.progress.check()?;
    let tx = dst.client.transaction().await?;
    tx.batch_execute(SETTINGS).await?;
    tx.batch_execute(&format!("CREATE TABLE {to} ({})", fields.join(", ")))
        .await
        .context("无法新建目标表，请检查架构、权限或同名对象")?;
    if let Some(comment) = table.try_get::<_, Option<String>>(0)? {
        tx.batch_execute(&format!("COMMENT ON TABLE {to} IS {}", quoted(&comment)))
            .await?;
    }
    for d in &defs {
        if !d.comment.is_empty() {
            tx.batch_execute(&format!(
                "COMMENT ON COLUMN {to}.{} IS {}",
                E.quote(&d.column.name),
                quoted(&d.comment)
            ))
            .await?;
        }
    }
    if t.data {
        // COPY text escapes embedded newlines, bytea and NULLs. The stream never
        // passes through the display grid or its preview and cell size limits.
        let columns = defs
            .iter()
            .map(|d| E.quote(&d.column.name))
            .collect::<Vec<_>>()
            .join(", ");
        let stream = read
            .copy_out(&format!("COPY {from} ({columns}) TO STDOUT"))
            .await?;
        let sink = tx
            .copy_in(&format!("COPY {to} ({columns}) FROM STDIN"))
            .await?;
        tokio::pin!(stream, sink);
        while let Some(bytes) = stream.try_next().await? {
            t.progress.check()?;
            let rows = bytes.iter().filter(|&&b| b == b'\n').count();
            sink.as_mut().feed(bytes).await?;
            t.progress.add(rows);
        }
        ensure!(
            sink.as_mut().finish().await? == t.progress.rows(),
            "写入行数不符"
        );
        for d in defs.iter().filter(|d| d.auto()) {
            let col = E.quote(&d.column.name);
            tx.query_one(&format!("SELECT setval(pg_get_serial_sequence($1,$2),GREATEST(COALESCE(MAX({col}),0)+1,1),false) FROM {to}"),&[&to,&d.column.name]).await?;
        }
    }
    for (idx, cols) in indexes {
        t.progress.check()?;
        let unique = if idx.unique { "UNIQUE " } else { "" };
        let name = format!("{}.{}", E.quote(&t.to.schema), E.quote(&idx.name));
        let exists: bool = tx
            .query_one("SELECT to_regclass($1) IS NOT NULL", &[&name])
            .await?
            .try_get(0)?;
        let id = if exists {
            String::new()
        } else {
            E.quote(&idx.name)
        };
        tx.batch_execute(&format!("CREATE {unique}INDEX {id} ON {to} ({cols})"))
            .await?;
    }
    let count: i64 = tx
        .query_one(&format!("SELECT count(*) FROM {to}"), &[])
        .await?
        .try_get(0)?;
    ensure!(count as u64 == t.progress.rows(), "目标行数校验失败");
    read.commit().await?;
    t.progress.check()?;
    tx.commit().await?;
    Ok(())
}
