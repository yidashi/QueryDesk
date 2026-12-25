use super::*;
use design::{Definition, Design, Index, Primary, StoredIndex};
use std::sync::Weak;
const E: Engine = Engine::Sqlite;
type Schema = (Vec<Definition>, Vec<StoredIndex>);

// Only inspect unquoted tokens. A comment, column name or literal may
// contain words like CHECK or AUTOINCREMENT with no structural meaning.
fn keywords(sql: &str) -> Vec<String> {
    let mut it = sql.chars().peekable();
    let mut out = Vec::new();
    while let Some(ch) = it.next() {
        match ch {
            '-' if it.peek() == Some(&'-') => {
                it.by_ref().find(|c| *c == '\n');
            }
            '/' if it.peek() == Some(&'*') => {
                it.next();
                while let Some(c) = it.next() {
                    if c == '*' && it.peek() == Some(&'/') {
                        it.next();
                        break;
                    }
                }
            }
            '\'' | '"' | '[' | '\x60' => {
                let end = if ch == '[' { ']' } else { ch };
                while let Some(c) = it.next() {
                    if c == end {
                        if end != ']' && it.peek() == Some(&end) {
                            it.next();
                        } else {
                            break;
                        }
                    }
                }
            }
            c if c.is_alphanumeric() || c == '_' => {
                let mut word = c.to_string();
                while it.peek().is_some_and(|c| c.is_alphanumeric() || *c == '_') {
                    word.push(it.next().unwrap());
                }
                out.push(word.to_ascii_uppercase());
            }
            _ => (),
        }
    }
    out
}
fn inspect(db: &Connection, t: &Table) -> Result<Schema> {
    ensure!(t.schema == "main" && !t.view, "仅支持 main 中的普通表");
    let create:String=db.query_row("SELECT sql FROM main.sqlite_schema WHERE name=? AND type='table' AND name NOT GLOB 'sqlite_*'",[&t.name],|r|r.get(0))?;
    let cols = columns(db, t)?;
    ensure!(cols.iter().all(|c| c.base), "只支持可写普通表");
    let words = keywords(&create);
    let auto = words.iter().any(|w| w == "AUTOINCREMENT");
    // Conservative gate: PRAGMA metadata alone cannot reproduce these clauses.
    let mut complex = words.iter().any(|w| {
        matches!(
            w.as_str(),
            "CHECK"
                | "COLLATE"
                | "REFERENCES"
                | "CONFLICT"
                | "CONSTRAINT"
                | "WITHOUT"
                | "STRICT"
                | "DESC"
                | "GENERATED"
                | "AS"
        )
    });
    let mut pk = vec![];
    let mut defs = vec![];
    let mut stmt = db.prepare(
        "SELECT type,dflt_value,pk FROM pragma_table_xinfo(?1,'main') WHERE hidden<>1 ORDER BY cid",
    )?;
    let mut rows = stmt.query([&t.name])?;
    for mut c in cols {
        let r = rows.next()?.context("字段已变化")?;
        let ty: String = r.get(0)?;
        let implicit_null = c.pk && c.nullable;
        if c.pk {
            pk.push((r.get::<_, i64>(2)?, c.name.clone()));
            c.nullable = false;
        }
        let mut d = Definition::new(c);
        d.sqlite_implicit_null = implicit_null;
        if d.column.pk && auto && d.column.kind == "integer" {
            d.extra = "identity".into();
        }
        d.default = r.get(1)?;
        if let Some((_, size)) = ty.trim().strip_suffix(')').and_then(|s| s.split_once('(')) {
            d.size = size.trim().into();
        }
        d.special = d.column.managed || ty.contains('(') && d.size.is_empty();
        defs.push(d);
    }
    let mut keys = vec![];
    if !pk.is_empty() {
        pk.sort();
        keys.push(StoredIndex {
            primary: Some(Primary::Standard),
            locked: true,
            key: Index {
                name: "PRIMARY".into(),
                unique: true,
                columns: pk.into_iter().map(|p| p.1).collect(),
            },
        });
    }
    let mut stmt=db.prepare("SELECT name,[unique],origin,partial FROM pragma_index_list(?1,'main') WHERE origin!='pk' ORDER BY name")?;
    let mut rows = stmt.query([&t.name])?;
    while let Some(r) = rows.next()? {
        let name: String = r.get(0)?;
        let unique: bool = r.get(1)?;
        let constraint = r.get::<_, String>(2)? == "u";
        let mut special = r.get::<_, bool>(3)?;
        let mut names = vec![];
        let mut parts=db.prepare("SELECT name,[desc],coll FROM pragma_index_xinfo(?1,'main') WHERE [key]=1 ORDER BY seqno")?;
        let mut parts = parts.query([&name])?;
        while let Some(part) = parts.next()? {
            let col = part.get::<_, Option<String>>(0)?;
            special |= col.is_none()
                || part.get::<_, bool>(1)?
                || !part.get::<_, String>(2)?.eq_ignore_ascii_case("BINARY");
            names.push(col.unwrap_or_else(|| "〈表达式〉".into()));
        }
        complex |= special;
        keys.push(StoredIndex {
            primary: None,
            locked: constraint || special,
            key: Index {
                name,
                unique,
                columns: names,
            },
        });
    }
    if complex {
        defs[0].constraint = Some(create);
    }
    Ok((defs, keys))
}

fn sequence(db: &Connection, t: &Table, defs: &[Definition]) -> Result<Option<i64>> {
    if !defs.iter().any(Definition::auto) {
        return Ok(None);
    }
    Ok(db.query_row(
        "SELECT max(seq) FROM main.sqlite_sequence WHERE name=?",
        [&t.name],
        |r| r.get(0),
    )?)
}
fn restore_sequence(db: &Connection, t: &Table, seq: Option<i64>) -> Result<()> {
    if let Some(n) = seq
        && db.execute(
            "UPDATE main.sqlite_sequence SET seq=max(seq,?2) WHERE name=?1",
            (&t.name, n),
        )? == 0
    {
        db.execute(
            "INSERT INTO main.sqlite_sequence(name,seq) VALUES (?,?)",
            (&t.name, n),
        )?;
    }
    Ok(())
}
async fn blocking<T: Send + 'static>(
    work: impl FnOnce(Weak<()>) -> Result<T> + Send + 'static,
) -> Result<T> {
    let running = Arc::new(());
    let active = Arc::downgrade(&running);
    let result = tokio::task::spawn_blocking(move || work(active)).await?;
    drop(running);
    result
}
pub(in crate::db) async fn structure(p: Profile, t: Table, apply: Option<Design>) -> Result<Reply> {
    blocking(move |active| apply_sync(&p, &t, apply, active)).await
}
fn apply_sync(p: &Profile, t: &Table, apply: Option<Design>, active: Weak<()>) -> Result<Reply> {
    let mut db = open(p, active.clone())?;
    let tx = db.transaction_with_behavior(if apply.is_some() {
        TransactionBehavior::Immediate
    } else {
        TransactionBehavior::Deferred
    })?;
    let (mut defs, mut indexes) = inspect(&tx, t)?;
    if let Some(d) = apply {
        let steps = d.checked_steps(E, &defs, &indexes)?;
        let rebuild = d.rebuild(E);
        let mut seq = None;
        if rebuild {
            // DROP TABLE with foreign_keys enabled can cascade deletes into other tables.
            let dependent:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM main.sqlite_schema WHERE type='trigger' AND tbl_name=?1 COLLATE NOCASE)
 OR EXISTS(SELECT 1 FROM main.sqlite_schema AS s,pragma_foreign_key_list(s.name,'main') AS fk WHERE s.type='table' AND fk.[table]=?1 COLLATE NOCASE)",[&t.name],|r|r.get(0))?;
            ensure!(!dependent, "此表有触发器或被外键引用，已停止重建");
            seq = sequence(&tx, t, &defs)?;
        }
        for step in steps {
            tx.execute_batch(&step)?;
        }
        (defs, indexes) = inspect(&tx, t)?;
        if rebuild && defs.iter().any(Definition::auto) {
            restore_sequence(&tx, t, seq)?;
        }
        ensure!(active.upgrade().is_some(), "操作已取消");
    }
    tx.commit()?;
    Ok(Reply::Structure(defs, indexes))
}

pub(in crate::db) async fn copy(source: Profile, t: Transfer) -> Result<()> {
    blocking(move |active| {
        let mut src = open(&source, active.clone())?;
        let mut dst = open(&t.target, active.clone())?;
        let read = src.transaction()?;
        let (defs, keys) = inspect(&read, &t.from)?;
        ensure!(
            defs[0].constraint.is_none(),
            "此表含特殊约束或索引，无法安全复制"
        );
        let mut fields = defs
            .iter()
            .map(|d| design::sqlite_column(d, &d.draft()))
            .collect::<Result<Vec<_>>>()?;
        let tx = dst.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let exists = |name: &str| -> Result<bool> {
            Ok(tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM main.sqlite_schema WHERE name=? COLLATE NOCASE)",
                [name],
                |r| r.get(0),
            )?)
        };
        ensure!(!exists(&t.to.name)?, "目标表已存在，请更改表名");
        let mut indexes = vec![];
        for k in keys {
            let parts = k
                .key
                .columns
                .iter()
                .map(|n| E.quote(n))
                .collect::<Vec<_>>()
                .join(", ");
            if k.primary.is_some() {
                if !defs.iter().any(Definition::auto) {
                    fields.push(format!("PRIMARY KEY ({parts})"));
                }
            } else if k.locked {
                fields.push(format!("UNIQUE ({parts})"));
            } else {
                indexes.push((k.key, parts));
            }
        }
        let to = t.to.sql(E);
        tx.execute_batch(&format!("CREATE TABLE {to} ({})", fields.join(", ")))?;
        if t.data {
            let mut names = defs
                .iter()
                .map(|d| E.quote(&d.column.name))
                .collect::<Vec<_>>();
            let mut pk = defs.iter().filter(|d| d.column.pk);
            let explicit =
                pk.next().is_some_and(|d| d.column.kind == "integer") && pk.next().is_none();
            if !explicit
                && let Some(alias) = ["rowid", "oid", "_rowid_"].into_iter().find(|alias| {
                    !defs
                        .iter()
                        .any(|d| d.column.name.eq_ignore_ascii_case(alias))
                })
            {
                names.push(alias.to_owned());
            }
            let columns = names.join(", ");
            let mut select = read.prepare(&format!("SELECT {columns} FROM {}", t.from.sql(E)))?;
            let mut rows = select.query([])?;
            let mut insert = tx.prepare(&format!(
                "INSERT INTO {to} ({columns}) VALUES ({})",
                vec!["?"; names.len()].join(",")
            ))?;
            while let Some(r) = rows.next()? {
                t.progress.check()?;
                let n = insert
                    .execute(params_from_iter((0..names.len()).map(|i| {
                        rusqlite::types::ToSqlOutput::Borrowed(r.get_ref_unwrap(i))
                    })))?;
                ensure!(n == 1, "写入行数不符");
                t.progress.add(1);
            }
            restore_sequence(&tx, &t.to, sequence(&read, &t.from, &defs)?)?;
        }
        read.commit()?;
        for (idx, parts) in indexes {
            t.progress.check()?;
            let mut name = idx.name.clone();
            let mut i = 0;
            while exists(&name)? {
                i += 1;
                name = format!("{}_{}_{}", t.to.name, idx.name, i);
            }
            let unique = if idx.unique { "UNIQUE " } else { "" };
            tx.execute_batch(&format!(
                "CREATE {unique}INDEX main.{} ON {} ({parts})",
                E.quote(&name),
                E.quote(&t.to.name)
            ))?;
        }
        let count: u64 = tx.query_row(&format!("SELECT count(*) FROM {to}"), [], |r| r.get(0))?;
        ensure!(count == t.progress.rows(), "目标行数校验失败");
        t.progress.check()?;
        ensure!(active.upgrade().is_some(), "操作已取消");
        tx.commit()?;
        Ok(())
    })
    .await
}
