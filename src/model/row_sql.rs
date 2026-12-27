//! Generate clipboard text from a loaded table row. No database requests.
use super::*;
use anyhow::{Context, bail};
use rusqlite::types::Type;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RowSql {
    Insert,
    Update,
}

impl Grid {
    pub fn row_sql(
        &self,
        engine: Engine,
        table: &Table,
        columns: &[Column],
        index: usize,
        action: RowSql,
    ) -> Result<String> {
        ensure!(!table.view, "视图不支持复制写入语句");
        let row = self.rows.get(index).context("记录已变化，请刷新")?;
        ensure!(
            row.len() == columns.len() && self.headers.iter().eq(columns.iter().map(|c| &c.name)),
            "列信息已变化，请刷新"
        );
        let mut fields = Vec::new();
        let mut values = Vec::new();
        let mut keys = Vec::new();
        for (col, cell) in columns.iter().zip(row) {
            let key = action == RowSql::Update && col.pk;
            if col.managed && !key {
                continue;
            }
            ensure!(
                !cell.truncated,
                "字段 {} 的值已截断，无法复制完整 SQL",
                col.name
            );
            let name = engine.quote(&col.name);
            let value = literal(engine, col, cell)
                .with_context(|| format!("字段 {} 的值无法完整转换为 SQL", col.name))?;
            if key {
                ensure!(cell.value.is_some(), "主键 {} 为空，无法定位记录", col.name);
                keys.push(format!("{name} = {value}"));
            } else if action == RowSql::Insert {
                fields.push(name);
                values.push(value);
            } else {
                fields.push(format!("{name} = {value}"));
            }
        }
        let table = table.sql(engine);
        match action {
            RowSql::Insert => {
                if fields.is_empty() {
                    return Ok(if engine.mysql() {
                        format!("INSERT INTO {table} () VALUES ();")
                    } else {
                        format!("INSERT INTO {table} DEFAULT VALUES;")
                    });
                }
                Ok(format!(
                    "INSERT INTO {table} ({}) VALUES ({});",
                    fields.join(", "),
                    values.join(", ")
                ))
            }
            RowSql::Update => {
                ensure!(!keys.is_empty(), "无主键，无法定位要更新的记录");
                ensure!(!fields.is_empty(), "没有可更新的非主键字段");
                Ok(format!(
                    "UPDATE {table} SET {} WHERE {};",
                    fields.join(", "),
                    keys.join(" AND ")
                ))
            }
        }
    }
}

fn binary(engine: Engine, v: &str) -> Result<String> {
    let hex = v.strip_prefix("0x").context("二进制格式错误")?;
    ensure!(
        hex.len() % 2 == 0 && hex.bytes().all(|b| b.is_ascii_hexdigit()),
        "二进制格式错误"
    );
    Ok(if engine == Engine::SqlServer {
        v.to_owned()
    } else {
        format!("X'{hex}'")
    })
}

fn literal(engine: Engine, col: &Column, cell: &Cell) -> Result<String> {
    let Some(v) = cell.value.as_deref() else {
        return Ok("NULL".into());
    };
    let kind = col.kind.to_ascii_lowercase();
    let ty = kind.as_str();
    if engine == Engine::Sqlite {
        match cell.sqlite_type.context("缺少 SQLite 存储类型")? {
            Type::Integer => return Ok(v.parse::<i64>()?.to_string()),
            Type::Real => {
                let n = v.parse::<f64>()?;
                ensure!(n.is_finite(), "不支持无限值");
                return Ok(format!("{n:?}"));
            }
            Type::Blob => return binary(engine, v),
            Type::Text if v.contains('\0') => {
                return Ok(format!("CAST(X'{}' AS TEXT)", hex::encode(v)));
            }
            Type::Text => return Ok(design::quoted(v)),
            Type::Null => bail!("存储类型与值不匹配"),
        }
    }
    if engine == Engine::SqlServer && ty == "bit" {
        return Ok(match v {
            "true" | "1" => "1",
            "false" | "0" => "0",
            _ => bail!("bit 格式错误"),
        }
        .into());
    }
    if engine == Engine::PostgreSql && ty == "bool" {
        return Ok(match v {
            "t" | "true" => "TRUE",
            "f" | "false" => "FALSE",
            _ => bail!("布尔格式错误"),
        }
        .into());
    }
    if engine.mysql()
        && matches!(
            ty,
            "geometry"
                | "point"
                | "linestring"
                | "polygon"
                | "multipoint"
                | "multilinestring"
                | "multipolygon"
                | "geometrycollection"
        )
    {
        bail!("不支持空间字段");
    }
    if (engine.mysql()
        && matches!(
            ty,
            "bit" | "blob" | "longblob" | "mediumblob" | "tinyblob" | "binary" | "varbinary"
        ))
        || (engine == Engine::SqlServer
            && matches!(
                ty,
                "binary" | "varbinary" | "image" | "timestamp" | "rowversion"
            ))
    {
        return binary(engine, v);
    }
    if col.integer() {
        ensure!(
            v.parse::<i64>().is_ok() || v.parse::<u64>().is_ok(),
            "整数格式错误"
        );
        return Ok(v.to_owned());
    }
    if matches!(
        ty,
        "float" | "float4" | "float8" | "double" | "real" | "numeric" | "decimal"
    ) && v.parse::<f64>().is_ok_and(f64::is_finite)
    {
        // Validate the token but preserve the original precision and scale.
        return Ok(v.to_owned());
    }
    if engine.mysql() && v.contains(['\\', '\0']) {
        // Valid with or without NO_BACKSLASH_ESCAPES.
        return Ok(format!("CONVERT(X'{}' USING utf8mb4)", hex::encode(v)));
    }
    ensure!(!v.contains('\0'), "不支持空字符");
    Ok(match engine {
        Engine::SqlServer => format!("N{}", design::quoted(v)),
        Engine::PostgreSql if v.contains('\\') => {
            format!("E{}", design::quoted(&v.replace('\\', "\\\\")))
        }
        _ => design::quoted(v),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (Grid, Table, Vec<Column>) {
        let mut grid = Grid::default();
        let mut row = Vec::new();
        let mut columns = Vec::new();
        for (name, kind, pk, managed, value) in [
            ("id", "int", true, true, Some("51")),
            ("site", "varchar", true, false, Some("A'B")),
            ("note", "nvarchar", false, false, Some("中文'NULL")),
            (
                "amount",
                "decimal",
                false,
                false,
                Some("123456789012345678.0120"),
            ),
            ("valid", "bit", false, false, Some("true")),
            ("extra", "varchar", false, false, None),
            ("stamp", "timestamp", false, true, Some("0xff")),
        ] {
            grid.headers.push(name.into());
            row.push(Cell {
                value: value.map(String::from),
                ..Default::default()
            });
            columns.push(Column {
                name: name.into(),
                kind: kind.into(),
                pk,
                managed,
                base: true,
                editable: false,
                nullable: !pk,
                comment: None,
            });
        }
        grid.rows.push(row);
        (
            grid,
            Table {
                schema: "dbo".into(),
                name: "order]s".into(),
                view: false,
            },
            columns,
        )
    }

    #[test]
    fn sql_server_identity_used_only_in_composite_predicate() {
        let (g, t, c) = fixture();
        assert_eq!(
            g.row_sql(Engine::SqlServer, &t, &c, 0, RowSql::Insert)
                .unwrap(),
            "INSERT INTO [dbo].[order]]s] ([site], [note], [amount], [valid], [extra]) VALUES (N'A''B', N'中文''NULL', 123456789012345678.0120, 1, NULL);"
        );
        assert_eq!(
            g.row_sql(Engine::SqlServer, &t, &c, 0, RowSql::Update)
                .unwrap(),
            "UPDATE [dbo].[order]]s] SET [note] = N'中文''NULL', [amount] = 123456789012345678.0120, [valid] = 1, [extra] = NULL WHERE [id] = 51 AND [site] = N'A''B';"
        );
    }

    #[test]
    fn refuse_missing_key_truncation_stale_metadata_and_views() {
        let (mut g, mut t, mut c) = fixture();
        let update = |g: &Grid, t: &Table, c: &[Column]| {
            g.row_sql(Engine::SqlServer, t, c, 0, RowSql::Update)
        };
        g.rows[0][2].truncated = true;
        assert!(update(&g, &t, &c).is_err());
        assert!(
            g.row_sql(Engine::SqlServer, &t, &c, 0, RowSql::Insert)
                .is_err()
        );
        g.rows[0][2].truncated = false;
        g.rows[0][0].value = None;
        assert!(update(&g, &t, &c).is_err());
        g.rows[0][0].value = Some("1 OR 1=1".into());
        assert!(update(&g, &t, &c).is_err());
        g.rows[0][0].value = Some("51".into());
        t.view = true;
        assert!(update(&g, &t, &c).is_err());
        t.view = false;
        c.swap(0, 1);
        assert!(update(&g, &t, &c).is_err());
        c.swap(0, 1);
        c.iter_mut().for_each(|col| col.pk = false);
        assert!(update(&g, &t, &c).is_err());
        assert!(
            g.row_sql(Engine::SqlServer, &t, &c, 0, RowSql::Insert)
                .is_ok()
        );
    }

    #[test]
    fn literal_handles_quotes_backslashes_and_binary_by_dialect() {
        let (g, _, c) = fixture();
        let mut cell = g.rows[0][2].clone();
        cell.value = Some("a\\'b".into());
        for engine in [Engine::MySql, Engine::MariaDb] {
            assert_eq!(
                literal(engine, &c[2], &cell).unwrap(),
                "CONVERT(X'615c2762' USING utf8mb4)"
            );
            assert_eq!(
                literal(
                    engine,
                    &c[4],
                    &Cell {
                        value: Some("0x01".into()),
                        ..Default::default()
                    }
                )
                .unwrap(),
                "X'01'"
            );
        }
        assert_eq!(
            literal(Engine::PostgreSql, &c[2], &cell).unwrap(),
            r"E'a\\''b'"
        );
        assert_eq!(
            literal(Engine::SqlServer, &c[6], &g.rows[0][6]).unwrap(),
            "0xff"
        );
    }
}
