use super::*;
use mysql_async::{Conn, Params, Row, Value, from_row_opt, prelude::Queryable};
use std::collections::BTreeMap;
const E: Engine = Engine::MySql;

// Reconstruct DDL from individual attributes. Do not execute SHOW CREATE text on another server.
fn field_type(kind: &str, full: &str) -> Result<String> {
    if matches!(kind, "enum" | "set") {
        // MySQL returns quoted members. Parse each literal instead of accepting arbitrary DDL.
        let body = full
            .strip_prefix(kind)
            .and_then(|s| s.strip_prefix('('))
            .and_then(|s| s.strip_suffix(')'))
            .context("枚举定义无效")?;
        let mut chars = body.chars().peekable();
        let mut values = Vec::new();
        loop {
            ensure!(chars.next() == Some('\''), "枚举值的引号无效");
            let mut value = String::new();
            loop {
                match chars.next().context("枚举值不完整")? {
                    '\'' if chars.peek() == Some(&'\'') => {
                        chars.next();
                        value.push('\'');
                    }
                    '\'' => break,
                    '\\' => anyhow::bail!("暂不支持含反斜线的枚举定义"),
                    ch => value.push(ch),
                }
            }
            values.push(literal(&value));
            match chars.next() {
                None => break,
                Some(',') => {}
                _ => anyhow::bail!("枚举定义包含意外内容"),
            }
        }
        return Ok(format!("{kind}({})", values.join(",")));
    }
    let full = full.to_ascii_lowercase();
    ensure!(
        matches!(
            kind,
            "int"
                | "tinyint"
                | "smallint"
                | "mediumint"
                | "bigint"
                | "float"
                | "double"
                | "decimal"
                | "year"
                | "date"
                | "datetime"
                | "timestamp"
                | "time"
                | "varchar"
                | "char"
                | "binary"
                | "varbinary"
                | "text"
                | "mediumtext"
                | "longtext"
                | "tinytext"
                | "blob"
                | "tinyblob"
                | "mediumblob"
                | "longblob"
                | "json"
                | "bit"
        ),
        "暂不支持复制字段类型 {kind}"
    );
    let rest = full.strip_prefix(kind).context("字段类型无效")?;
    let rest = rest.strip_suffix(" zerofill").unwrap_or(rest);
    let rest = rest.strip_suffix(" unsigned").unwrap_or(rest);
    ensure!(
        rest.is_empty()
            || (rest.starts_with('(')
                && rest.ends_with(')')
                && rest[1..rest.len() - 1]
                    .split(',')
                    .all(|n| n.parse::<u32>().is_ok())),
        "无法安全还原字段类型 {kind}"
    );
    Ok(full)
}
fn timestamp(s: &str) -> bool {
    let s = s.to_ascii_lowercase();
    matches!(s.as_str(), "current_timestamp" | "current_timestamp()")
        || s.strip_prefix("current_timestamp(")
            .and_then(|s| s.strip_suffix(')'))
            .is_some_and(|n| matches!(n, "0" | "1" | "2" | "3" | "4" | "5" | "6"))
}
fn column(row: Row, maria: bool) -> Result<(String, String)> {
    type Attrs = (
        String,
        String,
        String,
        String,
        Option<String>,
        String,
        Option<String>,
        Option<String>,
        String,
    );
    let (name, kind, full, nullable, default, extra, charset, collation, comment): Attrs =
        from_row_opt(row)?;
    let default = if maria {
        maria_default(default).map_err(|(_, err)| err)?
    } else {
        default
    };
    let id = E.quote(&name);
    let mut def = format!("{id} {}", field_type(&kind, &full)?);
    if let (Some(cs), Some(coll)) = (charset, collation) {
        def += &format!(" CHARACTER SET {} COLLATE {}", token(&cs)?, token(&coll)?);
    }
    def += if nullable == "YES" {
        " NULL"
    } else {
        " NOT NULL"
    };
    let extra = extra.to_ascii_lowercase();
    let temporal = matches!(kind.as_str(), "timestamp" | "datetime");
    if let Some(v) = default {
        def += " DEFAULT ";
        if temporal && timestamp(&v)
            || kind == "bit"
                && v.starts_with("b'")
                && v.ends_with('\'')
                && v.len() > 3
                && v[2..v.len() - 1].bytes().all(|n| matches!(n, b'0' | b'1'))
        {
            def += &v;
        } else {
            ensure!(
                !extra.contains("default_generated"),
                "字段 {name} 包含不支持的表达式默认值"
            );
            def += &literal(&v);
        }
    }
    let attr = extra.replace("default_generated", "");
    let attr = attr.trim();
    match attr {
        "" => {}
        "auto_increment" => def += " AUTO_INCREMENT",
        _ if temporal && attr.strip_prefix("on update ").is_some_and(timestamp) => {
            def += &format!(" {attr}")
        }
        _ => anyhow::bail!("字段 {name} 包含不支持的生成列或特殊属性"),
    }
    if !comment.is_empty() {
        def += &format!(" COMMENT {}", literal(&comment));
    }
    Ok((id, def))
}
async fn structure(c: &mut Conn, table: &Table, maria: bool) -> Result<(String, String, usize)> {
    let table_info: Option<(String, String, String)> = c
        .exec_first(
            "SELECT ENGINE,TABLE_COLLATION,TABLE_COMMENT FROM information_schema.tables
          WHERE TABLE_SCHEMA=DATABASE() AND TABLE_NAME=? AND TABLE_TYPE='BASE TABLE'",
            (&table.name,),
        )
        .await?;
    let (engine, coll, comment) = table_info.context("源表不存在或不是基表")?;
    ensure!(
        engine.eq_ignore_ascii_case("InnoDB"),
        "目前仅支持复制 InnoDB 表"
    );
    let rows:Vec<Row>=c.exec("SELECT COLUMN_NAME,DATA_TYPE,COLUMN_TYPE,IS_NULLABLE,COLUMN_DEFAULT,EXTRA,CHARACTER_SET_NAME,COLLATION_NAME,COLUMN_COMMENT
         FROM information_schema.columns WHERE TABLE_SCHEMA=DATABASE() AND TABLE_NAME=? ORDER BY ORDINAL_POSITION",(&table.name,)).await?;
    let (names, mut defs): (Vec<_>, Vec<_>) = rows
        .into_iter()
        .map(|r| column(r, maria))
        .collect::<Result<_>>()?;
    ensure!(!names.is_empty(), "未读取到源字段");
    let rows:Vec<Row>=c.exec("SELECT INDEX_NAME,NON_UNIQUE,COLUMN_NAME,SUB_PART,COLLATION,INDEX_TYPE
        FROM information_schema.statistics WHERE TABLE_SCHEMA=DATABASE() AND TABLE_NAME=? ORDER BY INDEX_NAME,SEQ_IN_INDEX",(&table.name,)).await?;
    let mut indexes: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for row in rows {
        type Key = (
            String,
            u8,
            Option<String>,
            Option<u32>,
            Option<String>,
            String,
        );
        let (name, non_unique, col, prefix, direction, kind): Key = from_row_opt(row)?;
        ensure!(kind == "BTREE", "索引 {name} 不是常规 B 树索引");
        let mut part = E.quote(&col.context("暂不支持函数索引")?);
        if let Some(n) = prefix {
            part += &format!("({n})");
        }
        if direction.as_deref() == Some("D") {
            part += " DESC";
        }
        let key = if name == "PRIMARY" {
            "PRIMARY KEY".into()
        } else {
            format!(
                "{}KEY {}",
                if non_unique == 0 { "UNIQUE " } else { "" },
                E.quote(&name)
            )
        };
        indexes.entry(key).or_default().push(part);
    }
    for (key, parts) in indexes {
        defs.push(format!("{key} ({})", parts.join(", ")));
    }
    let charset = coll.split('_').next().context("字符集无效")?;
    let ddl = format!(
        "({}) ENGINE=InnoDB DEFAULT CHARSET={} COLLATE={} COMMENT={}",
        defs.join(", "),
        token(charset)?,
        token(&coll)?,
        literal(&comment)
    );
    Ok((ddl, names.join(", "), names.len()))
}
pub(super) async fn copy(source: Profile, t: &Transfer) -> Result<()> {
    let maria = source.engine == Engine::MariaDb;
    let (mut src, _src_tunnel) = mysql::connect(source).await.context("源连接失败")?;
    let (mut dst, _dst_tunnel) = mysql::connect(t.target.clone())
        .await
        .context("目标连接失败")?;
    let from = t.from.sql(E);
    let to = t.to.sql(E);
    let exists:Option<u8>=dst.exec_first("SELECT 1 FROM information_schema.tables WHERE TABLE_SCHEMA=DATABASE() AND TABLE_NAME=? LIMIT 1",(&t.to.name,)).await?;
    ensure!(exists.is_none(), "目标表已存在，请更改表名");
    for c in [&mut src, &mut dst] {
        c.query_drop("SET SESSION time_zone='+00:00', SESSION sql_mode='STRICT_ALL_TABLES,NO_AUTO_VALUE_ON_ZERO,NO_BACKSLASH_ESCAPES,NO_ENGINE_SUBSTITUTION'").await?;
    }
    src.query_drop("START TRANSACTION READ ONLY").await?;
    src.query_drop(format!("SELECT 1 FROM {from} LIMIT 0"))
        .await?;
    let (definition, columns, count) = structure(&mut src, &t.from, maria).await?;
    t.progress.check()?;
    // DDL implicitly commits in MySQL. Publish only after all rows have been checked.
    let unique: String = dst
        .query_first("SELECT REPLACE(UUID(),'-','')")
        .await?
        .context("无法创建中间表名")?;
    let temp = E.quote(&format!("_qd_copy_{}", token(&unique)?));
    dst.exec_drop(format!("CREATE TABLE {temp} {definition}"), ())
        .await
        .context("目标表结构创建失败")?;
    let result: Result<()> = async {
        ensure!(dst.get_warnings() == 0, "建表时产生警告，已停止复制");
        if t.data {
            let mut tx = dst.start_transaction(Default::default()).await?;
            let mut rows = src
                .exec_iter(format!("SELECT {columns} FROM {from}"), ())
                .await?;
            let size = batches(count);
            let placeholders = format!("({})", vec!["?"; count].join(","));
            loop {
                t.progress.check()?;
                let mut batch = Vec::new();
                let mut bytes = 0;
                while batch.len() < size * count && bytes < BUFFER {
                    let Some(row) = rows.next().await? else { break };
                    ensure!(row.len() == count, "源字段发生变化");
                    for v in row.unwrap() {
                        bytes += match &v {
                            Value::Bytes(s) => s.len(),
                            _ => 16,
                        };
                        batch.push(v);
                    }
                }
                if batch.is_empty() {
                    break;
                }
                let n = batch.len() / count;
                let sql = format!(
                    "INSERT INTO {temp} ({columns}) VALUES {}",
                    vec![placeholders.as_str(); n].join(",")
                );
                tx.exec_drop(sql, Params::Positional(batch)).await?;
                ensure!(
                    tx.affected_rows() == n as u64 && tx.get_warnings() == 0,
                    "写入行数不符或产生转换警告"
                );
                t.progress.add(n);
            }
            t.progress.check()?;
            let actual: Option<u64> = tx
                .query_first(format!("SELECT COUNT(*) FROM {temp}"))
                .await?;
            ensure!(actual == Some(t.progress.rows()), "目标行数校验失败");
            tx.commit().await?;
        }
        t.progress.check()?;
        dst.query_drop(format!("RENAME TABLE {temp} TO {to}"))
            .await
            .context("发布目标表失败，请确认目标名称未被占用")?;
        Ok(())
    }
    .await;
    if let Err(err) = result {
        if dst.query_drop(format!("DROP TABLE {temp}")).await.is_err() {
            return Err(err.context(format!("请检查目标库的中间表 {temp} 和最终表状态")));
        }
        return Err(err);
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mysql_attributes_are_checked_and_literals_escaped() {
        assert!(field_type("decimal", "decimal(24,6) unsigned").is_ok());
        assert!(field_type("int", "int(4),b int").is_err());
        assert!(!timestamp("current_timestamp(7);"));
        assert_eq!(literal("a'b"), "'a''b'");
    }
}

#[cfg(test)]
mod enum_tests {
    use super::*;
    #[test]
    fn mysql_options_are_quoted_as_data_not_type_tokens() {
        assert_eq!(
            field_type("enum", "enum('Paid','a,b','b''s')").unwrap(),
            "enum('Paid','a,b','b''s')"
        );
        assert!(field_type("set", "set('x'),other int,foo set('a')").is_err());
    }
}
