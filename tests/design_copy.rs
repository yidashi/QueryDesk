use anyhow::Result;
use querydesk::{
    db::run,
    model::{design::*, *},
};

fn file(dir: &std::path::Path, name: &str) -> Profile {
    let path = dir.join(name);
    drop(rusqlite::Connection::open(&path).unwrap());
    Profile {
        engine: Engine::Sqlite,
        host: path.display().to_string(),
        database: "main".into(),
        ..Default::default()
    }
}
async fn sql(p: &Profile, s: &str) -> Result<()> {
    run(p.clone(), Job::Sql(s.into())).await?;
    Ok(())
}
async fn value(p: &Profile, s: &str) -> Result<String> {
    let Reply::Grid(g) = run(p.clone(), Job::Sql(s.into())).await? else {
        panic!()
    };
    Ok(g.rows[0][0].value.clone().unwrap())
}
async fn load(p: &Profile, t: &Table) -> Result<Design> {
    let Reply::Structure(defs, idx) = run(p.clone(), Job::Structure(t.clone())).await? else {
        panic!()
    };
    let mut d = Design::new(p, Some(t.clone()));
    d.original = defs.into();
    d.original_indexes = idx.into();
    Ok(d)
}
async fn apply(p: &Profile, d: Design) -> Result<()> {
    run(p.clone(), Job::ApplyDesign(Box::new(d))).await?;
    Ok(())
}
fn transfer(from: &Table, target: &Profile, name: &str, data: bool) -> Transfer {
    let mut to = from.clone();
    to.name = name.into();
    if target.engine.mysql() {
        to.schema = target.database.clone();
    }
    Transfer {
        from: from.clone(),
        target: target.clone(),
        to,
        data,
        progress: Default::default(),
    }
}
async fn exercise(p: Profile, dst: Profile) -> Result<()> {
    let e = p.engine;
    check_keys(&p).await?;
    let mut create = Design::new(&p, None);
    create.target.name = "orders".into();
    create.fields.push(Field {
        name: "title".into(),
        default: DefaultValue::Literal("O'Brien".into()),
        ..Default::default()
    });
    create.indexes.push(Index {
        name: "idx_title".into(),
        unique: false,
        columns: vec!["title".into()],
    });
    let t = create.target.clone();
    sql(&p, &create.sql(e, &[])?).await?;
    sql(&p, "INSERT INTO orders(title) VALUES ('中文'),('before')").await?;
    let mut d = load(&p, &t).await?;
    assert!(d.original[0].auto() && d.original[0].column.pk);
    let mut f = d.original[1].draft();
    f.name = "label".into();
    f.size = "150".into();
    if e != Engine::Sqlite {
        f.comment = "名'称".into();
    }
    d.edits.insert(1, f);
    d.fields.push(Field {
        name: "qty".into(),
        kind: Kind::Int,
        default: DefaultValue::Literal("7".into()),
        ..Default::default()
    });
    let i = d
        .original_indexes
        .iter()
        .position(|x| x.key.name == "idx_title")
        .unwrap();
    d.index_edits.insert(
        i,
        Some(Index {
            name: "idx_label".into(),
            unique: true,
            columns: vec!["label".into()],
        }),
    );
    let stale = d.clone();
    apply(&p, d).await?;
    assert!(apply(&p, stale).await.is_err());
    assert_eq!(
        value(&p, "SELECT label FROM orders WHERE id=1").await?,
        "中文"
    );
    sql(&p, "INSERT INTO orders(qty) VALUES (9)").await?;
    assert_eq!(
        value(&p, "SELECT label FROM orders WHERE id=3").await?,
        "O'Brien"
    );
    let mut d = load(&p, &t).await?;
    assert!(
        d.original_indexes
            .iter()
            .any(|x| x.key.name == "idx_label" && x.key.unique)
    );
    let mut f = d.original[1].draft();
    f.default = DefaultValue::Literal("新'值".into());
    d.edits.insert(1, f);
    d.removed.insert(2);
    apply(&p, d).await?;
    for data in [true, false] {
        let name = if data { "copied" } else { "empty_copy" };
        let x = transfer(&t, &dst, name, data);
        let copy = || run(p.clone(), Job::Transfer(Box::new(x.clone())));
        copy().await?;
        assert!(copy().await.is_err());
        assert_eq!(x.progress.rows(), if data { 3 } else { 0 });
        let c = load(&dst, &x.to).await?;
        assert_eq!(c.original.len(), 2);
        assert!(c.original[0].auto() && c.original[0].column.pk);
        assert!(
            c.original_indexes
                .iter()
                .any(|x| x.key.unique && x.key.columns == ["label"])
        );
        if e != Engine::Sqlite {
            assert_eq!(c.original[1].comment, "名'称");
        }
        assert_eq!(
            value(&dst, &format!("SELECT count(*) FROM {name}")).await?,
            if data { "3" } else { "0" }
        );
        if data {
            sql(
                &dst,
                if e.mysql() {
                    "INSERT INTO copied () VALUES ()"
                } else {
                    "INSERT INTO copied DEFAULT VALUES"
                },
            )
            .await?;
            assert_eq!(
                value(&dst, "SELECT label FROM copied WHERE id=4").await?,
                "新'值"
            );
            assert!(
                sql(&dst, "INSERT INTO copied(label) VALUES ('中文')")
                    .await
                    .is_err()
            );
        }
    }
    Ok(())
}
#[tokio::test]
async fn sqlite_design_and_copy_between_files() -> Result<()> {
    let dir = tempfile::tempdir()?;
    exercise(file(dir.path(), "原.db"), file(dir.path(), "备份.db")).await
}
#[tokio::test]
#[ignore = "disposable loopback instances only"]
async fn live_design_and_copy() -> Result<()> {
    for (engine, var) in [
        (Engine::MariaDb, "QD_MARIA_PORT"),
        (Engine::PostgreSql, "QD_PG_PORT"),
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
        let mut dst = p.clone();
        dst.database = "qd_copy".into();
        exercise(p.clone(), dst.clone()).await?;
        payload(&p, &dst).await?;
    }
    Ok(())
}

async fn payload(p: &Profile, dst: &Profile) -> Result<()> {
    let schema = Design::new(p, None).target.schema;
    let table = Table {
        schema,
        name: "payload".into(),
        view: false,
    };
    let (ddl, insert) = match p.engine {
        Engine::PostgreSql => (
            "id bigserial primary key, raw bytea, note text",
            "INSERT INTO payload(raw,note) SELECT CASE WHEN n=1 THEN decode(repeat('00ff',60000),'hex') END, 'a'||chr(10)||'b' FROM generate_series(1,1201) n",
        ),
        Engine::MariaDb => (
            "id bigint primary key auto_increment, raw mediumblob, note text",
            "INSERT INTO payload(raw,note) SELECT IF(seq=1,UNHEX(REPEAT('00ff',60000)),NULL),CONCAT('a',CHAR(10),'b') FROM seq_1_to_1201",
        ),
        _ => (
            "id INTEGER PRIMARY KEY AUTOINCREMENT, raw blob, note TEXT",
            "WITH RECURSIVE s(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM s WHERE n<1201) INSERT INTO payload(raw,note) SELECT CASE WHEN n=1 THEN zeroblob(120000) END,'a'||char(10)||'b' FROM s",
        ),
    };
    sql(p, &format!("CREATE TABLE payload ({ddl})")).await?;
    sql(p, insert).await?;
    let x = transfer(&table, dst, "all_rows", true);
    run(p.clone(), Job::Transfer(Box::new(x.clone()))).await?;
    assert_eq!(x.progress.rows(), 1201);
    assert_eq!(
        value(dst, "SELECT length(raw) FROM all_rows WHERE id=1").await?,
        "120000"
    );
    assert_eq!(
        value(dst, "SELECT count(*) FROM all_rows WHERE raw IS NULL").await?,
        "1200"
    );
    assert_eq!(
        value(dst, "SELECT note FROM all_rows WHERE id=1201").await?,
        "a\nb"
    );
    sql(dst, "INSERT INTO all_rows(note) VALUES ('尾行')").await?;
    assert_eq!(
        value(dst, "SELECT id FROM all_rows WHERE note='尾行'").await?,
        "1202"
    );
    Ok(())
}

#[tokio::test]
async fn sqlite_preserves_payload_and_rolls_back_failed_rebuild() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let p = file(dir.path(), "原.db");
    payload(&p, &file(dir.path(), "目标.db")).await?;
    let t = Table {
        schema: "main".into(),
        name: "payload".into(),
        view: false,
    };
    sql(
        &p,
        "CREATE INDEX idx ON payload(note); DELETE FROM payload WHERE id=1201",
    )
    .await?;
    let mut d = load(&p, &t).await?;
    d.move_row(3, 2, 1);
    d.indexes.push(Index {
        name: "dup".into(),
        unique: true,
        columns: vec!["note".into()],
    });
    assert!(apply(&p, d.clone()).await.is_err());
    assert_eq!(load(&p, &t).await?.original[1].column.name, "raw");
    d.indexes.clear();
    apply(&p, d).await?;
    assert_eq!(load(&p, &t).await?.original[1].column.name, "note");
    sql(&p, "INSERT INTO payload(note) VALUES ('next')").await?;
    assert_eq!(
        value(&p, "SELECT id FROM payload WHERE note='next'").await?,
        "1202"
    );
    let x = transfer(&t, &p, "same_file", true);
    run(p.clone(), Job::Transfer(Box::new(x))).await?;
    assert_eq!(value(&p, "SELECT count(*) FROM same_file").await?, "1201");
    Ok(())
}

#[tokio::test]
async fn sqlite_rejects_cascading_rebuild_but_can_rename_in_place() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let p = file(dir.path(), "external.db");
    sql(&p,"CREATE TABLE parent(id INTEGER PRIMARY KEY,name TEXT); CREATE TABLE child(pid INTEGER REFERENCES parent(id) ON DELETE CASCADE); INSERT INTO parent VALUES(1,'中文'); INSERT INTO child VALUES(1);").await?;
    let t = Table {
        schema: "main".into(),
        name: "parent".into(),
        view: false,
    };
    let mut d = load(&p, &t).await?;
    let mut f = d.original[1].draft();
    f.default = DefaultValue::Literal("a".into());
    d.edits.insert(1, f);
    assert!(apply(&p, d.clone()).await.is_err());
    assert_eq!(value(&p, "SELECT count(*) FROM child").await?, "1");
    let mut f = d.original[1].draft();
    f.name = "title".into();
    d.edits.insert(1, f);
    apply(&p, d).await?;
    assert_eq!(value(&p, "SELECT title FROM parent").await?, "中文");
    Ok(())
}

#[tokio::test]
async fn sqlite_keywords_in_literals_and_quoted_names_are_not_constraints() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let p = file(dir.path(), "中文.db");
    let t = Table {
        schema: "main".into(),
        name: "as".into(),
        view: false,
    };
    sql(&p,r#"CREATE TABLE "as" (id INTEGER PRIMARY KEY, "check" TEXT DEFAULT 'AUTOINCREMENT'); INSERT INTO "as"(id) VALUES (3)"#).await?;
    let d = load(&p, &t).await?;
    assert!(!d.original[0].auto());
    let x = transfer(&t, &p, "copied", true);
    run(p.clone(), Job::Transfer(Box::new(x))).await?;
    assert_eq!(
        value(&p, r#"SELECT "check" FROM copied"#).await?,
        "AUTOINCREMENT"
    );
    Ok(())
}

#[tokio::test]
async fn sqlite_copy_preserves_implicit_rowid_and_nullable_keys() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let p = file(dir.path(), "source.db");
    let t = Table {
        schema: "main".into(),
        name: "pairs".into(),
        view: false,
    };
    sql(&p,"CREATE TABLE pairs(a TEXT,b TEXT,PRIMARY KEY(b,a)); INSERT INTO pairs(rowid,a,b) VALUES (15,'x',NULL)").await?;
    let x = transfer(&t, &p, "copied", true);
    run(p.clone(), Job::Transfer(Box::new(x))).await?;
    assert_eq!(
        value(&p, "SELECT rowid FROM copied WHERE b IS NULL").await?,
        "15"
    );
    Ok(())
}

async fn check_keys(p: &Profile) -> Result<()> {
    let t = Table {
        schema: Design::new(p, None).target.schema,
        name: "key_changes".into(),
        view: false,
    };
    sql(
        p,
        "CREATE TABLE key_changes(code INTEGER NOT NULL, label VARCHAR(20))",
    )
    .await?;
    sql(p, "INSERT INTO key_changes VALUES(14,'original')").await?;
    for enable in [true, false] {
        let mut d = load(p, &t).await?;
        let mut f = d.original[0].draft();
        f.auto = enable;
        f.pk = enable;
        d.edits.insert(0, f);
        apply(p, d).await?;
        let d = load(p, &t).await?;
        assert_eq!(d.original[0].auto(), enable);
        assert_eq!(d.original[0].column.pk, enable);
        if enable {
            sql(p, "INSERT INTO key_changes(label) VALUES('next')").await?;
            assert_eq!(
                value(p, "SELECT code FROM key_changes WHERE label='next'").await?,
                "15"
            );
        }
    }
    Ok(())
}

#[test]
fn postgres_and_sqlite_allow_new_text_keys_and_indexes() {
    for engine in [Engine::PostgreSql, Engine::Sqlite] {
        let mut d = Design::new(
            &Profile {
                engine,
                ..Default::default()
            },
            None,
        );
        d.target.name = "messages".into();
        d.fields = vec![
            Field {
                name: "code".into(),
                kind: Kind::LongText,
                nullable: false,
                pk: true,
                ..Default::default()
            },
            Field {
                name: "body".into(),
                kind: Kind::LongText,
                ..Default::default()
            },
        ];
        d.indexes.push(Index {
            name: "by_body".into(),
            unique: false,
            columns: vec!["body".into()],
        });
        assert!(
            d.sql(engine, &[])
                .unwrap()
                .contains("PRIMARY KEY (\"code\")")
        );
    }
}
