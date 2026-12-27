use anyhow::Result;
use querydesk::{db::run, model::*};

#[tokio::test]
async fn sqlite_file_tables_views_browse_and_conflicts() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("中文 data.db");
    let p = Profile {
        engine: Engine::Sqlite,
        host: path.display().to_string(),
        database: "main".into(),
        ..Default::default()
    };
    assert!(run(p.clone(), Job::Test).await.is_err());
    assert!(!path.exists());
    drop(rusqlite::Connection::open(&path)?);
    round_trip(p).await
}

#[tokio::test]
#[ignore = "Temporary loopback databases only"]
async fn live_postgres_and_mariadb() -> Result<()> {
    for (engine, var) in [
        (Engine::PostgreSql, "QD_PG_PORT"),
        (Engine::MariaDb, "QD_MARIA_PORT"),
    ] {
        let p = Profile {
            engine,
            host: "127.0.0.1".into(),
            port: std::env::var(var)?.parse()?,
            user: "qd".into(),
            password: std::env::var("QD_TEST_PASSWORD")?,
            database: "qd_test".into(),
            insecure: true,
            ..Default::default()
        };
        round_trip(p).await?;
    }
    Ok(())
}

async fn round_trip(p: Profile) -> Result<()> {
    let call = |job| run(p.clone(), job);
    call(Job::Test).await?;
    let Reply::Databases(dbs) = call(Job::Databases).await? else {
        panic!()
    };
    assert!(dbs.contains(&p.database));
    let title = p.engine.quote("订单 title");
    let sql = |s: &str| call(Job::Sql(s.to_owned()));
    sql(&format!(
        "CREATE TABLE qd_items(id int PRIMARY KEY, {title} varchar(80), qty int)"
    ))
    .await?;
    sql("INSERT INTO qd_items VALUES(2,'第二行',NULL),(1,'O''Brien_1%',7)").await?;
    sql("CREATE VIEW qd_list AS SELECT * FROM qd_items").await?;
    if p.engine == Engine::PostgreSql {
        sql("COMMENT ON TABLE qd_items IS '订单'").await?;
        sql(&format!("COMMENT ON COLUMN qd_items.{title} IS '标题'")).await?;
    }
    let Reply::Tables(list) = call(Job::Tables).await? else {
        panic!()
    };
    assert!(
        list.as_slice()
            .iter()
            .any(|t| t.view && t.name == "qd_list")
    );
    let i = list
        .as_slice()
        .iter()
        .position(|t| t.name == "qd_items")
        .unwrap();
    let table = list.as_slice()[i].clone();
    let Reply::Columns(cols) = call(Job::Columns(table.clone())).await? else {
        panic!()
    };
    assert!(cols[0].pk && cols[1].editable);
    if p.engine == Engine::PostgreSql {
        assert_eq!(list.comment(i), "订单");
        assert_eq!(cols[1].comment.as_deref(), Some("标题"));
    }
    let page = || call(Job::Page(table.clone(), cols.clone(), 0));
    let Reply::Grid(g) = page().await? else {
        panic!()
    };
    assert_eq!(g.rows.len(), 2);
    assert_eq!(g.rows[0][0].value.as_deref(), Some("1"));
    assert!(g.rows[1][2].value.is_none());
    // Replay both clipboard statements only in this disposable database.
    let insert = g.row_sql(p.engine, &table, &cols, 1, RowSql::Insert)?;
    let update = g.row_sql(p.engine, &table, &cols, 0, RowSql::Update)?;
    sql("DELETE FROM qd_items WHERE id=2").await?;
    sql("UPDATE qd_items SET qty=99 WHERE id=1").await?;
    sql(&insert).await?;
    sql(&update).await?;
    let Reply::Grid(restored) = page().await? else {
        panic!()
    };
    assert_eq!(restored.rows, g.rows);
    let b = Browse {
        rules: vec![Rule {
            column: "订单 title".into(),
            op: Op::Contains,
            value: "'Brien_1%".into(),
        }],
        sort: Some(("qty".into(), true)),
    };
    let Reply::Grid(filtered) = call(Job::Browse(table.clone(), cols.clone(), b, 0)).await? else {
        panic!()
    };
    assert_eq!(filtered.rows.len(), 1);
    let edit = Edit {
        table: table.clone(),
        columns: cols.clone(),
        row: g.rows[0].clone(),
        index: 1,
        new: Some("新值".into()),
    };
    call(Job::Update(edit.clone())).await?;
    assert!(call(Job::Update(edit)).await.is_err());
    let change = |c| call(Job::Change(table.clone(), cols.clone(), c));
    assert!(change(Change::Delete(g.rows[0].clone())).await.is_err());
    change(Change::Delete(g.rows[1].clone())).await?;
    change(Change::Insert(vec![
        Input::Value("3".into()),
        Input::Value("添加".into()),
        Input::Null,
    ]))
    .await?;
    let Reply::Grid(g) = page().await? else {
        panic!()
    };
    assert_eq!(g.rows[0][1].value.as_deref(), Some("新值"));
    assert_eq!(g.rows[1][1].value.as_deref(), Some("添加"));
    let tmp = tempfile::tempdir()?;
    let csv = tmp.path().join("items.csv");
    call(Job::Export("SELECT * FROM qd_items".into(), csv.clone())).await?;
    assert!(std::fs::read_to_string(csv)?.contains("添加"));
    let Reply::Results(sets) = sql("SELECT 1 AS empty_set WHERE 1=0; SELECT 2 AS value").await?
    else {
        panic!()
    };
    assert_eq!(sets.len(), 2);
    assert_eq!(sets[0].headers, ["empty_set"]);
    assert_eq!(sets[1].rows[0][0].value.as_deref(), Some("2"));
    Ok(())
}

#[tokio::test]
async fn sqlite_copy_sql_preserves_storage_classes_and_skips_generated_columns() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("local.db");
    let db = rusqlite::Connection::open(&path)?;
    db.execute_batch("CREATE TABLE fixture (id INTEGER PRIMARY KEY, a, b, c, d, e, n, x GENERATED ALWAYS AS (id+1));
        INSERT INTO fixture VALUES(1,'0xff',X'00ff',1.0,'001','O''Brien'||char(0)||'中文',NULL);")?;
    let p = Profile {
        engine: Engine::Sqlite,
        host: path.display().to_string(),
        database: "main".into(),
        ..Default::default()
    };
    let table = Table {
        schema: "main".into(),
        name: "fixture".into(),
        view: false,
    };
    let Reply::Columns(cols) = run(p.clone(), Job::Columns(table.clone())).await? else {
        panic!()
    };
    let page = || run(p.clone(), Job::Page(table.clone(), cols.clone(), 0));
    let Reply::Grid(g) = page().await? else {
        panic!()
    };
    let insert = g.row_sql(p.engine, &table, &cols, 0, RowSql::Insert)?;
    let update = g.row_sql(p.engine, &table, &cols, 0, RowSql::Update)?;
    db.execute("DELETE FROM fixture", [])?;
    db.execute(&insert, [])?;
    let Reply::Grid(restored) = page().await? else {
        panic!()
    };
    assert_eq!(restored.rows, g.rows);
    db.execute(
        "UPDATE fixture SET a=123,b='0x00ff',c=1,d=1,e='other',n='NULL'",
        [],
    )?;
    assert_eq!(db.execute(&update, [])?, 1);
    let Reply::Grid(restored) = page().await? else {
        panic!()
    };
    assert_eq!(restored.rows, g.rows);
    Ok(())
}
