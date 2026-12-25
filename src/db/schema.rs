//! Read full column attributes only for the designer. A write always uses the
//! same connection for the metadata recheck and the reviewed DDL.
use super::*;
use design::{Definition, Design, Primary, StoredIndex};
use mysql_async::{Conn, Row, from_row_opt, prelude::Queryable};

pub(super) async fn run(p: Profile, t: Table, apply: Option<Design>) -> Result<Reply> {
    ensure!(!t.view && !p.database.is_empty(), "请选择数据库中的基表");
    let (defs, indexes) = match p.engine {
        Engine::Sqlite => return sqlite::structure(p, t, apply).await,
        Engine::PostgreSql => return postgres::structure(p, t, apply).await,
        Engine::MySql | Engine::MariaDb => {
            let engine = p.engine;
            ensure!(p.database == t.schema, "当前数据库与目标不一致");
            let (mut c, _tunnel) = mysql::connect(p).await?;
            let defs = mysql_structure(&mut c, &t, engine).await?;
            if let Some(d) = apply {
                let steps = d.checked_steps(engine, &defs.0, &defs.1)?;
                ensure!(steps.len() == 1, "此表设计需要单条 ALTER TABLE 语句");
                for (&i, edit) in &d.edits {
                    let old = &d.original[i];
                    if edit.auto && !old.auto() {
                        let col = Engine::MySql.quote(&old.column.name);
                        let bad: Option<u8> = c
                            .query_first(format!(
                                "SELECT 1 FROM {} WHERE {col} IS NULL OR {col}=0 LIMIT 1",
                                t.sql(Engine::MySql)
                            ))
                            .await?;
                        ensure!(
                            bad.is_none(),
                            "自增候选列 {col} 存在 NULL 或 0，请先检查已有编号"
                        );
                    }
                }
                c.query_drop("SET SESSION sql_mode=CONCAT_WS(',',NULLIF(@@SESSION.sql_mode,''),'STRICT_ALL_TABLES','NO_AUTO_VALUE_ON_ZERO')").await?;
                c.query_drop(&steps[0]).await?;
                mysql_structure(&mut c, &t, engine)
                    .await
                    .context("修改已执行，刷新失败。请重新打开设计器，不要重复提交")?
            } else {
                defs
            }
        }
        Engine::SqlServer => {
            let (mut c, _tunnel) = sqlserver::connect(p).await?;
            if let Some(d) = apply {
                c.simple_query("SET XACT_ABORT ON; SET ANSI_WARNINGS ON; BEGIN TRANSACTION")
                    .await?
                    .into_results()
                    .await?;
                match ms_apply(&mut c, &t, &d).await {
                    Ok(result) => {
                        c.simple_query("COMMIT TRANSACTION")
                            .await?
                            .into_results()
                            .await?;
                        result
                    }
                    Err(error) => {
                        if let Ok(stream) = c
                            .simple_query("IF @@TRANCOUNT>0 ROLLBACK TRANSACTION")
                            .await
                        {
                            let _ = stream.into_results().await;
                        }
                        return Err(error);
                    }
                }
            } else {
                ms_structure(&mut c, &t).await?
            }
        }
    };
    Ok(Reply::Structure(defs, indexes))
}

async fn ms_apply(
    c: &mut sqlserver::Connection,
    t: &Table,
    d: &Design,
) -> Result<(Vec<Definition>, Vec<StoredIndex>)> {
    let e = Engine::SqlServer;
    let rebuild = d.rebuild(e);
    if rebuild {
        c.simple_query(format!(
            "SELECT TOP (1) 1 FROM {} WITH (TABLOCKX,HOLDLOCK)",
            t.sql(e)
        ))
        .await?
        .into_results()
        .await?;
    }
    let defs = ms_structure(c, t).await?;
    for step in d.checked_steps(e, &defs.0, &defs.1)? {
        c.simple_query(step).await?.into_results().await?;
    }
    let result = ms_structure(c, t).await?;
    if rebuild {
        d.verify_rebuild(&result.0, &result.1)?;
    }
    Ok(result)
}

async fn mysql_structure(
    c: &mut Conn,
    t: &Table,
    db: Engine,
) -> Result<(Vec<Definition>, Vec<StoredIndex>)> {
    let rows:Vec<Row>=c.exec(
        "SELECT c.COLUMN_NAME,c.DATA_TYPE,c.COLUMN_TYPE,c.IS_NULLABLE,c.COLUMN_DEFAULT,c.EXTRA,
            c.CHARACTER_SET_NAME,c.COLLATION_NAME,c.COLUMN_COMMENT,COALESCE(k.CONSTRAINT_NAME,''),t.ENGINE
         FROM information_schema.COLUMNS c JOIN information_schema.TABLES t
          ON c.TABLE_SCHEMA=t.TABLE_SCHEMA AND c.TABLE_NAME=t.TABLE_NAME
         LEFT JOIN information_schema.KEY_COLUMN_USAGE k
          ON k.TABLE_SCHEMA=c.TABLE_SCHEMA AND k.TABLE_NAME=c.TABLE_NAME
             AND k.COLUMN_NAME=c.COLUMN_NAME AND k.CONSTRAINT_NAME='PRIMARY'
         WHERE c.TABLE_SCHEMA=DATABASE() AND c.TABLE_NAME=? AND t.TABLE_TYPE='BASE TABLE'
         ORDER BY c.ORDINAL_POSITION",(&t.name,)).await?;
    ensure!(!rows.is_empty(), "基表不存在或无权查看");
    let mut defs = Vec::new();
    for row in rows {
        type Attributes = (
            String,
            String,
            String,
            String,
            Option<String>,
            String,
            Option<String>,
            Option<String>,
            String,
            String,
            String,
        );
        let (name, kind, full, null, default, extra, charset, collation, comment, key, engine): Attributes =
            from_row_opt(row)?;
        let kind = kind.to_ascii_lowercase();
        let full = full.to_ascii_lowercase();
        let extra_lower = extra.to_ascii_lowercase();
        let managed = extra_lower
            .split_ascii_whitespace()
            .any(|part| matches!(part, "generated" | "auto_increment"));
        let mut d = Definition::new(Column {
            name,
            kind: kind.clone(),
            comment: (!comment.is_empty()).then(|| comment.as_str().into()),
            nullable: null.eq_ignore_ascii_case("YES"),
            pk: key == "PRIMARY",
            managed,
            base: engine.eq_ignore_ascii_case("InnoDB"),
            editable: false,
        });
        let (ty, flags) = full.split_once(' ').unwrap_or((&full, ""));
        if let Some((base, size)) = ty.strip_suffix(')').and_then(|s| s.split_once('(')) {
            if base != kind || !size.bytes().all(|b| b.is_ascii_digit() || b == b',') {
                d.special = true;
            } else if design::has_size(&kind, Engine::MySql) {
                d.size = size.into();
            } else if !matches!(
                kind.as_str(),
                "tinyint" | "smallint" | "mediumint" | "int" | "bigint" | "year"
            ) {
                d.special = true;
            } else {
                // Keep legacy integer display widths (especially tinyint(1)).
                d.display_width = Some(size.into());
            }
        } else if ty != kind {
            d.special = true
        }
        d.mysql_engine = Some(engine);
        d.modifier = flags.into();
        d.default = if db == Engine::MariaDb {
            match maria_default(default) {
                Ok(v) => v,
                Err((raw, _)) => {
                    d.special = true;
                    Some(raw)
                }
            }
        } else {
            default
        };
        d.comment = comment;
        d.extra = extra;
        d.charset = charset;
        d.collation = collation;
        defs.push(d);
    }
    Ok((defs, mysql_indexes(c, t).await?))
}

async fn ms_structure(
    c: &mut sqlserver::Connection,
    t: &Table,
) -> Result<(Vec<Definition>, Vec<StoredIndex>)> {
    let rows=c.query(
        "SELECT c.name,TYPE_NAME(c.user_type_id),c.max_length,c.precision,c.scale,c.is_nullable,c.collation_name,
         CAST(CASE WHEN EXISTS(SELECT 1 FROM sys.index_columns ic JOIN sys.indexes i
           ON ic.object_id=i.object_id AND ic.index_id=i.index_id
           WHERE i.is_primary_key=1 AND ic.object_id=c.object_id AND ic.column_id=c.column_id AND ic.key_ordinal>0)
           THEN 1 ELSE 0 END AS bit),
         CAST(CASE WHEN c.is_identity=1 OR c.is_computed=1 OR c.system_type_id=189 THEN 1 ELSE 0 END AS bit),
         CAST(CASE WHEN c.is_sparse=1 OR c.is_filestream=1 OR c.is_column_set=1 OR c.is_rowguidcol=1
             OR c.user_type_id<>c.system_type_id OR c.generated_always_type<>0 OR c.is_masked=1
             OR c.encryption_type IS NOT NULL OR c.is_hidden=1 OR (c.default_object_id<>0 AND dc.name IS NULL) THEN 1 ELSE 0 END AS bit), dc.definition, dc.name, c.is_identity,
         TRY_CONVERT(nvarchar(4000),ep.value)
         FROM sys.columns c JOIN sys.tables o ON o.object_id=c.object_id
         JOIN sys.schemas s ON s.schema_id=o.schema_id
         LEFT JOIN sys.extended_properties ep ON ep.class=1 AND ep.major_id=c.object_id
            AND ep.minor_id=c.column_id AND ep.name=N'MS_Description'
         LEFT JOIN sys.default_constraints dc ON c.default_object_id=dc.object_id
         WHERE s.name=@P1 AND o.name=@P2 ORDER BY c.column_id",&[&t.schema,&t.name]).await?.into_first_result().await?;
    ensure!(!rows.is_empty(), "基表不存在或无权查看");
    let mut defs = Vec::new();
    for r in rows {
        let flag = |i: usize| r.try_get::<bool, _>(i)?.context("缺少字段属性");
        let name = r.try_get::<&str, _>(0)?.context("缺少字段名")?.to_owned();
        let kind = r
            .try_get::<&str, _>(1)?
            .context("缺少类型")?
            .to_ascii_lowercase();
        let length = r.try_get::<i16, _>(2)?.context("缺少长度")?;
        let precision = r.try_get::<u8, _>(3)?.context("缺少精度")?;
        let scale = r.try_get::<u8, _>(4)?.context("缺少小数位")?;
        let mut d = Definition::new(Column {
            name,
            kind: kind.clone(),
            comment: r
                .try_get::<&str, _>(13)?
                .filter(|s| !s.is_empty())
                .map(Into::into),
            nullable: flag(5)?,
            pk: flag(7)?,
            managed: flag(8)?,
            base: true,
            editable: false,
        });
        d.special = flag(9)?;
        if flag(12)? {
            d.extra = "identity".into();
        }
        d.collation = r.try_get::<&str, _>(6)?.map(str::to_owned);
        d.constraint = r.try_get::<&str, _>(11)?.map(str::to_owned);
        d.default = r.try_get::<&str, _>(10)?.map(str::to_owned);
        d.size = match kind.as_str() {
            "decimal" | "numeric" => format!("{precision},{scale}"),
            "datetime2" | "time" | "datetimeoffset" => scale.to_string(),
            "float" => precision.to_string(),
            "varchar" | "char" | "binary" | "varbinary" | "nvarchar" | "nchar" => {
                if length == -1 {
                    "MAX".into()
                } else if kind.starts_with('n') {
                    (length / 2).to_string()
                } else {
                    length.to_string()
                }
            }
            _ => String::new(),
        };
        defs.push(d)
    }
    Ok((defs, ms_indexes(c, t).await?))
}

// SHOW INDEX is available on both MySQL 5.7 and 8. Newer versions also
// expose visibility and expressions. Never turn a special index into a plain one.
async fn mysql_indexes(c: &mut Conn, t: &Table) -> Result<Vec<StoredIndex>> {
    let rows: Vec<Row> = c
        .query(format!("SHOW INDEX FROM {}", t.sql(Engine::MySql)))
        .await?;
    let mut keys = std::collections::BTreeMap::<String, StoredIndex>::new();
    for row in rows {
        let text = |key: &str| {
            row.get_opt::<Option<String>, _>(key)
                .transpose()
                .map(Option::flatten)
        };
        let name = text("Key_name")?.context("缺少索引名")?;
        let idx = keys.entry(name.clone()).or_insert_with(|| StoredIndex {
            primary: None,
            key: design::Index {
                name: name.clone(),
                ..Default::default()
            },
            locked: false,
        });
        let n = row
            .get_opt::<u64, _>("Seq_in_index")
            .context("缺少索引列序号")??;
        idx.key.unique = row
            .get_opt::<u64, _>("Non_unique")
            .context("缺少唯一性")??
            == 0;
        let column = text("Column_name")?;
        let special = text("Index_type")?.as_deref() != Some("BTREE")
            || text("Collation")?.as_deref() != Some("A")
            || text("Visible")?.is_some_and(|v| v != "YES")
            || text("Index_comment")?.is_some_and(|v| !v.is_empty())
            || text("Comment")?.is_some_and(|v| !v.is_empty())
            || text("Sub_part")?.is_some()
            || column.is_none()
            || n != idx.key.columns.len() as u64 + 1;
        if name == "PRIMARY" {
            if special {
                idx.primary = Some(Primary::Special);
            } else {
                idx.primary.get_or_insert(Primary::MySql);
            }
        }
        idx.locked |= special || idx.primary.is_some();
        idx.key
            .columns
            .push(column.unwrap_or_else(|| "〈表达式〉".into()));
    }
    Ok(keys.into_values().collect())
}

async fn ms_indexes(c: &mut sqlserver::Connection, t: &Table) -> Result<Vec<StoredIndex>> {
    let rows=c.query(
        "SELECT i.name,i.is_unique,col.name,
         CAST(CASE WHEN i.type NOT IN (1,2) OR i.is_unique_constraint=1
             OR i.is_disabled=1 OR i.has_filter=1 OR ic.is_descending_key=1 OR ic.is_included_column=1
             OR ic.key_ordinal=0 OR i.fill_factor NOT IN (0,100) OR i.is_padded=1 OR i.ignore_dup_key=1
             OR i.allow_row_locks=0 OR i.allow_page_locks=0 OR ds.type<>'FG' OR ds.is_default=0
             OR EXISTS(SELECT 1 FROM sys.partitions p WHERE p.object_id=i.object_id AND p.index_id=i.index_id
                       AND p.data_compression<>0)
             THEN 1 ELSE 0 END AS bit),i.is_primary_key,i.type
         FROM sys.indexes i JOIN sys.tables o ON o.object_id=i.object_id
         JOIN sys.schemas s ON s.schema_id=o.schema_id
         JOIN sys.index_columns ic ON ic.object_id=i.object_id AND ic.index_id=i.index_id
         JOIN sys.columns col ON col.object_id=o.object_id AND col.column_id=ic.column_id
         LEFT JOIN sys.data_spaces ds ON ds.data_space_id=i.data_space_id
         WHERE s.name=@P1 AND o.name=@P2 AND i.index_id>0 AND i.is_hypothetical=0
         ORDER BY i.index_id,ic.key_ordinal,ic.index_column_id",
         &[&t.schema,&t.name]).await?.into_first_result().await?;
    let mut keys = std::collections::BTreeMap::<String, StoredIndex>::new();
    for row in rows {
        let name = row.try_get::<&str, _>(0)?.context("缺少索引名")?.to_owned();
        let idx = keys.entry(name.clone()).or_insert_with(|| StoredIndex {
            primary: None,
            key: design::Index {
                name,
                ..Default::default()
            },
            locked: false,
        });
        idx.key.unique = row.try_get::<bool, _>(1)?.context("缺少唯一性")?;
        idx.key.columns.push(
            row.try_get::<&str, _>(2)?
                .context("缺少索引字段")?
                .to_owned(),
        );
        let special = row.try_get::<bool, _>(3)?.context("缺少索引属性")?;
        let clustered = row.try_get::<u8, _>(5)?.context("缺少索引类型")? == 1;
        if row.try_get::<bool, _>(4)?.context("缺少主键属性")? {
            if special {
                idx.primary = Some(Primary::Special);
            } else {
                idx.primary.get_or_insert(if clustered {
                    Primary::Clustered
                } else {
                    Primary::Nonclustered
                });
            }
        }
        idx.locked |= special || clustered || idx.primary.is_some();
    }
    Ok(keys.into_values().collect())
}
