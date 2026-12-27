use super::*;
use rusqlite::{
    Batch, Connection, OpenFlags, TransactionBehavior, fallible_iterator::FallibleIterator,
    params_from_iter, types::ValueRef,
};
use std::sync::Arc;

pub(super) async fn run(p: Profile, job: Query) -> Result<Reply> {
    ensure!(!p.ssh.enabled, "SQLite 只支持本地文件");
    // Dropping a timed-out future must also stop its blocking SQLite worker.
    let running = Arc::new(());
    let active = Arc::downgrade(&running);
    let result=tokio::task::spawn_blocking(move || {
        let mut db=open(&p,active)?;
        match job{
            Query::Test=>Ok(Reply::Message("连接成功".into())),
            Query::Databases=>Ok(Reply::Databases(vec!["main".into()])),
            Query::Tables=>{
                let mut list=TableList::default();
                let mut stmt=db.prepare("SELECT name,type FROM pragma_table_list WHERE schema='main' AND type IN ('table','view','virtual') AND name NOT GLOB 'sqlite_*' ORDER BY name")?;
                let mut rows=stmt.query([])?;
                while let Some(r)=rows.next()? {
                    list.push(Table{name:r.get(0)?,schema:"main".into(),view:r.get::<_,String>(1)?!="table"},String::new());
                }
                Ok(Reply::Tables(list))
            }
            Query::Columns(t)=>Ok(Reply::Columns(columns(&db,&t)?)),
            Query::Stream(sql,mut out,args)=>{
                let mut batch=Batch::new(&db,&sql);
                let before=db.total_changes();
                while let Some(mut stmt)=batch.next()? {
                    if stmt.column_count()==0 {
                        stmt.execute(params_from_iter(&args))?;
                        continue;
                    }
                    out.headers(stmt.column_names().into_iter().map(String::from).collect())?;
                    let mut rows=stmt.query(params_from_iter(&args))?;
                    while let Some(r)=rows.next()? {
                        let index = out.grid.rows.len();
                        out.row(decode(r)?)?;
                        if out.page && let Some(row) = out.grid.rows.get_mut(index) {
                            for (i, cell) in row.iter_mut().enumerate() {
                                cell.sqlite_type = Some(r.get_ref(i)?.data_type());
                            }
                        }
                    }
                }
                out.grid.affected=db.total_changes()-before;
                out.finish()
            }
            Query::Modify(edit)=>{
                let tx=db.transaction_with_behavior(TransactionBehavior::Immediate)?;
                ensure!(columns(&tx,&edit.table)?==edit.columns,CHANGED);
                if let Some((sql,expected))=edit.lock{
                    let mut stmt=tx.prepare(&sql)?;
                    let mut rows=stmt.query(params_from_iter(&edit.args))?;
                    let values=decode(rows.next()?.context(CONFLICT)?)?;
                    ensure!(rows.next()?.is_none() && values.iter().eq(expected.iter().map(|c|&c.value)),CONFLICT);
                }
                ensure!(tx.execute(&edit.sql,params_from_iter(edit.args))?==1,CONFLICT);
                tx.commit()?;
                Ok(Reply::Message(edit.message.into()))
            }
        }
    }).await?;
    drop(running);
    result
}

fn columns(db: &Connection, t: &Table) -> Result<Vec<Column>> {
    ensure!(t.schema == "main", "未知 SQLite 数据库");
    let base = !t.view
        && !db.is_readonly(rusqlite::MAIN_DB)?
        && db.query_row(
            "SELECT type='table' FROM pragma_table_list WHERE schema='main' AND name=?1",
            [&t.name],
            |r| r.get::<_, bool>(0),
        )?;
    let mut stmt=db.prepare("SELECT name,type,[notnull],pk,hidden FROM pragma_table_xinfo(?1,'main') WHERE hidden<>1 ORDER BY cid")?;
    let mut rows = stmt.query([&t.name])?;
    let mut cols = vec![];
    while let Some(r) = rows.next()? {
        let ty: String = r.get(1)?;
        let kind = ty
            .split('(')
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        let mut c = Column {
            name: r.get(0)?,
            kind,
            pk: r.get::<_, i64>(3)? > 0,
            managed: r.get::<_, i64>(4)? != 0,
            nullable: !r.get::<_, bool>(2)?,
            base,
            comment: None,
            editable: false,
        };
        c.editable = base && !c.pk && !c.managed && c.supported(Engine::Sqlite);
        cols.push(c);
    }
    ensure!(!cols.is_empty(), "没有可读取的字段");
    Ok(cols)
}
fn decode(row: &rusqlite::Row<'_>) -> Result<Vec<Option<String>>> {
    (0..row.as_ref().column_count())
        .map(|i| {
            Ok(match row.get_ref(i)? {
                ValueRef::Null => None,
                ValueRef::Integer(n) => Some(n.to_string()),
                ValueRef::Real(n) => Some(n.to_string()),
                ValueRef::Text(s) => Some(std::str::from_utf8(s)?.to_owned()),
                ValueRef::Blob(b) => Some(format!("0x{}", hex::encode(b))),
            })
        })
        .collect()
}

mod structure;
pub(super) use structure::{copy, structure};
fn open(p: &Profile, active: std::sync::Weak<()>) -> Result<Connection> {
    ensure!(!p.ssh.enabled, "SQLite 只支持本地文件");
    let path = std::path::Path::new(&p.host);
    ensure!(
        path.is_absolute() && path.is_file(),
        "请选择已存在的 SQLite 数据库文件（绝对路径）"
    );
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    db.progress_handler(1000, Some(move || active.upgrade().is_none()));
    db.pragma_update(None, "foreign_keys", true)?;
    db.pragma_update(None, "trusted_schema", false)?;
    db.query_row("SELECT count(*) FROM main.sqlite_schema", [], |r| {
        r.get::<_, i64>(0)
    })?;
    Ok(db)
}
