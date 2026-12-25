//! Run only against a disposable schema. Each run creates a uniquely named table.
use anyhow::Result;
use querydesk::{db::run, model::*};

#[tokio::test]
#[ignore = "Requires QD_TEST_PASSWORD and a disposable qd_test database"]
async fn live_round_trip() -> Result<()> {
    let sqlserver = std::env::var("QD_TEST_ENGINE").as_deref() == Ok("sqlserver");
    let p = Profile {
        host: "127.0.0.1".into(),
        port: std::env::var("QD_TEST_PORT")
            .unwrap_or_else(|_| {
                if sqlserver {
                    "1433".into()
                } else {
                    "33987".into()
                }
            })
            .parse()?,
        database: "qd_test".into(),
        user: std::env::var("QD_TEST_USER").unwrap_or_else(|_| "root".into()),
        password: std::env::var("QD_TEST_PASSWORD")?,
        insecure: true,
        engine: if sqlserver {
            Engine::SqlServer
        } else {
            Engine::MySql
        },
        ..Default::default()
    };
    let call = |job| run(p.clone(), job);
    call(Job::Test).await?;
    let Reply::Databases(dbs) = call(Job::Databases).await? else {
        panic!()
    };
    assert!(dbs.contains(&p.database));
    // Empty intermediate sets must keep their own column headers.
    let multi = call(Job::Sql(
        "SELECT 1 AS qd_first; SELECT 2 AS qd_middle WHERE 1=0; SELECT 3 AS qd_last".into(),
    ))
    .await?;
    assert!(
        matches!(multi,Reply::Results(ref g) if g.len()==3 && g[0].rows.len()==1 && g[1].headers==["qd_middle"] && g[1].rows.is_empty() && g[2].rows[0][0].value.as_deref()==Some("3"))
    );
    let name = format!("qd_test_{}", std::process::id());
    let text = if sqlserver { "nvarchar" } else { "varchar" };
    call(Job::Sql(format!("CREATE TABLE {name}(a int NOT NULL, b int NOT NULL, title {text}(128) NULL, PRIMARY KEY(a,b))"))).await?;
    if sqlserver {
        // Also run against qd_test at compatibility level 100. Error 195 used
        // to prevent even listing tables when reading MS_Description.
        call(Job::Sql(format!(
            "DECLARE @s sysname = OBJECT_SCHEMA_NAME(OBJECT_ID(N'{name}'));
             EXEC sys.sp_addextendedproperty N'MS_Description',N'客户订单',N'SCHEMA',@s,N'TABLE',N'{name}';
             EXEC sys.sp_addextendedproperty N'MS_Description',N'订单标题',N'SCHEMA',@s,N'TABLE',N'{name}',N'COLUMN',N'title';"
        ))).await?;
    } else {
        call(Job::Sql(format!("ALTER TABLE {name} COMMENT = '客户订单'"))).await?;
    }
    let Reply::Tables(tables) = call(Job::Tables).await? else {
        panic!()
    };
    let index = tables
        .as_slice()
        .iter()
        .position(|t| t.name == name)
        .unwrap();
    assert_eq!(tables.comment(index), "客户订单");
    let table = tables.as_slice()[index].clone();
    let Reply::Columns(cols) = call(Job::Columns(table.clone())).await? else {
        panic!()
    };
    assert_eq!(cols.iter().filter(|c| c.pk).count(), 2);
    assert!(cols[2].editable);
    if sqlserver {
        assert_eq!(cols[0].comment, None);
        assert_eq!(cols[2].comment.as_deref(), Some("订单标题"));
        let Reply::Structure(defs, _) = call(Job::Structure(table.clone())).await? else {
            panic!()
        };
        assert_eq!(defs[0].column.comment, None);
        assert_eq!(defs[2].column.comment.as_deref(), Some("订单标题"));
    }
    for batch in 0..3 {
        let rows = (0..500)
            .map(|i| format!("({batch},{i},NULL)"))
            .collect::<Vec<_>>()
            .join(",");
        let Reply::Grid(g) = call(Job::Sql(format!(
            "INSERT INTO {name}(a,b,title) VALUES {rows}"
        )))
        .await?
        else {
            panic!()
        };
        assert_eq!(g.affected, 500);
    }
    let browse = |rules| {
        call(Job::Browse(
            table.clone(),
            cols.clone(),
            Browse {
                rules,
                sort: Some(("b".into(), true)),
            },
            0,
        ))
    };
    let exact = |col: &str, v: &str| Rule {
        column: col.into(),
        op: Op::Eq,
        value: v.into(),
    };
    let Reply::Grid(sorted) = browse(vec![exact("a", "2")]).await? else {
        panic!()
    };
    assert!(sorted.more);
    assert_eq!(sorted.rows[0][1].value.as_deref(), Some("499"));
    let change = |action| call(Job::Change(table.clone(), cols.clone(), action));
    let inserted = "中文 %_! O'Brien";
    change(Change::Insert(vec![
        Input::Value("7".into()),
        Input::Value("6".into()),
        Input::Value(inserted.into()),
    ]))
    .await?;
    let Reply::Grid(found) = browse(vec![
        exact("a", "7"),
        Rule {
            column: "title".into(),
            op: Op::Contains,
            value: "%_! O'".into(),
        },
    ])
    .await?
    else {
        panic!()
    };
    assert_eq!(found.rows.len(), 1);
    assert_eq!(found.rows[0][2].value.as_deref(), Some(inserted));
    let original = found.rows[0].clone();
    call(Job::Update(Edit {
        table: table.clone(),
        columns: cols.clone(),
        row: original.clone(),
        index: 2,
        new: Some("changed".into()),
    }))
    .await?;
    let conflict = change(Change::Delete(original)).await.unwrap_err();
    assert!(conflict.to_string().contains("刷新"));
    let Reply::Grid(changed) = browse(vec![exact("a", "7")]).await? else {
        panic!()
    };
    assert_eq!(changed.rows.len(), 1);
    change(Change::Delete(changed.rows[0].clone())).await?;
    let Reply::Grid(empty) = browse(vec![exact("a", "7")]).await? else {
        panic!()
    };
    assert!(empty.rows.is_empty());
    let sql = format!("SELECT * FROM {name} ORDER BY a,b");
    let Reply::Grid(grid) = call(Job::Sql(sql.clone())).await? else {
        panic!()
    };
    assert_eq!(grid.rows.len(), 1000);
    assert!(grid.more);
    let page = |i| call(Job::Page(table.clone(), cols.clone(), i));
    let Reply::Grid(first) = page(0).await? else {
        panic!()
    };
    assert_eq!(first.rows.len(), 200);
    assert!(first.more);
    let Reply::Grid(last) = page(7).await? else {
        panic!()
    };
    assert_eq!(last.rows.len(), 100);
    assert!(!last.more);
    assert_eq!(last.rows[0][1].value.as_deref(), Some("400"));
    let edit = Edit {
        table: table.clone(),
        columns: cols.clone(),
        row: first.rows[0].clone(),
        index: 2,
        new: Some("中文, O'Brien".into()),
    };
    call(Job::Update(edit.clone())).await?;
    assert!(
        call(Job::Update(Edit {
            new: Some("conflict".into()),
            ..edit.clone()
        }))
        .await
        .is_err()
    );
    let Reply::Grid(changed) = page(0).await? else {
        panic!()
    };
    assert_eq!(changed.rows[0][2].value, edit.new);
    assert_eq!(changed.rows[1][2].value, None);
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("数据.csv");
    call(Job::Export(sql, path.clone())).await?;
    let mut csv = csv::Reader::from_path(path)?;
    let records = csv.records().collect::<Result<Vec<_>, _>>()?;
    assert_eq!(records.len(), 1500);
    assert_eq!(&records[0][2], "中文, O'Brien");
    call(Job::Update(Edit {
        row: changed.rows[0].clone(),
        new: None,
        ..edit
    }))
    .await?;
    let Reply::Grid(after) = page(0).await? else {
        panic!()
    };
    assert!(after.rows[0][2].value.is_none());
    call(Job::Sql(format!("DROP TABLE {name}"))).await?;
    use querydesk::model::design::{Design, Field, Index, Kind};
    let mut design = Design::new(&p, None);
    design.target.name = format!("qd_design_{}", std::process::id());
    design.fields.push(Field {
        name: "title".into(),
        nullable: false,
        ..Default::default()
    });
    design.fields.push(Field {
        name: "amount".into(),
        kind: Kind::Decimal,
        ..Default::default()
    });
    design.indexes.push(Index {
        name: "ix_title".into(),
        columns: vec!["title".into()],
        unique: true,
    });
    call(Job::Sql(design.sql(p.engine, &[])?)).await?;
    let table = design.target;
    let Reply::Columns(cols) = call(Job::Columns(table.clone())).await? else {
        panic!()
    };
    assert!(cols[0].pk && cols[0].managed && cols[0].base);
    let mut alter = Design::new(&p, Some(table.clone()));
    alter.fields.push(Field {
        name: "memo".into(),
        ..Default::default()
    });
    call(Job::Sql(alter.sql(p.engine, &cols)?)).await?;
    let Reply::Columns(cols) = call(Job::Columns(table.clone())).await? else {
        panic!()
    };
    assert_eq!(cols.len(), 4);
    let insert = Job::Change(
        table.clone(),
        cols.clone(),
        Change::Insert(vec![
            Input::Default,
            Input::Value("订单".into()),
            Input::Value("123.45".into()),
            Input::Null,
        ]),
    );
    call(insert.clone()).await?;
    assert!(call(insert).await.is_err());
    let Reply::Grid(grid) = call(Job::Page(table.clone(), cols.clone(), 0)).await? else {
        panic!()
    };
    assert_eq!(grid.rows.len(), 1);
    assert_eq!(grid.rows[0][2].value.as_deref(), Some("123.45"));
    assert_eq!(grid.rows[0][3].value, None);
    call(Job::Change(
        table.clone(),
        cols,
        Change::Delete(grid.rows[0].clone()),
    ))
    .await?;
    call(Job::Sql(format!("DROP TABLE {}", table.sql(p.engine)))).await?;
    Ok(())
}

#[tokio::test]
#[ignore = "Requires disposable source and destination MySQL instances"]
async fn cross_connection_copy() -> Result<()> {
    let Ok(dst_port) = std::env::var("QD_COPY_PORT") else {
        return Ok(());
    };
    let src = Profile {
        name: "source".into(),
        host: "127.0.0.1".into(),
        port: std::env::var("QD_TEST_PORT")?.parse()?,
        user: "qd".into(),
        password: std::env::var("QD_TEST_PASSWORD")?,
        database: "qd_test".into(),
        insecure: true,
        ..Default::default()
    };
    let dst = Profile {
        name: "target".into(),
        port: dst_port.parse()?,
        ..src.clone()
    };
    assert_ne!(src.port, dst.port);
    let name = format!("orders_{}", std::process::id());
    let from = Table {
        schema: "qd_test".into(),
        name: name.clone(),
        view: false,
    };
    let sql = |s: String| run(src.clone(), Job::Sql(s));
    sql(format!("CREATE TABLE {name} (id bigint unsigned NOT NULL AUTO_INCREMENT PRIMARY KEY, label varchar(128) DEFAULT 'hi''s', amount decimal(24,6), created_at datetime(6) DEFAULT CURRENT_TIMESTAMP(6), b longblob, UNIQUE KEY ux (label,amount), KEY ix(amount DESC)) ENGINE=InnoDB COMMENT='测试表'")).await?;
    for batch in 0..11 {
        let tuples = (0..101)
            .map(|i| format!("('中文_{batch}_{i}',1234567890123456.123456,NULL,X'00FF')"))
            .collect::<Vec<_>>()
            .join(",");
        sql(format!(
            "INSERT INTO {name}(label,amount,created_at,b) VALUES {tuples}"
        ))
        .await?;
    }
    sql(format!(
        "INSERT INTO {name}(label,amount,b) VALUES(NULL,NULL,REPEAT(X'01',100000))"
    ))
    .await?;
    let transfer = |table: &str, data| Transfer {
        from: from.clone(),
        to: Table {
            schema: "qd_test".into(),
            name: table.into(),
            view: false,
        },
        target: dst.clone(),
        data,
        progress: Default::default(),
    };
    let copy = |job: Transfer| run(src.clone(), Job::Transfer(Box::new(job)));
    let query = |s: String| run(dst.clone(), Job::Sql(s));
    let dest = format!("{name}_copy");
    let empty = format!("{name}_empty");
    copy(transfer(&empty, false)).await?;
    let Reply::Grid(g) = query(format!("SELECT COUNT(*) FROM {empty}")).await? else {
        panic!()
    };
    assert_eq!(g.rows[0][0].value.as_deref(), Some("0"));
    let job = transfer(&dest, true);
    let progress = job.progress.clone();
    copy(job).await?;
    assert_eq!(progress.rows(), 1112);
    assert!(copy(transfer(&dest, true)).await.is_err());
    let Reply::Grid(g)=query(format!("SELECT COUNT(*),MAX(id),MAX(amount),MAX(LENGTH(b)),MIN(HEX(LEFT(b,2))),SUM(label IS NULL),SUM(created_at IS NULL) FROM {dest}")).await? else{panic!()};
    assert_eq!(
        g.rows[0]
            .iter()
            .map(|c| c.value.as_deref().unwrap())
            .collect::<Vec<_>>(),
        [
            "1112",
            "1112",
            "1234567890123456.123456",
            "100000",
            "00FF",
            "1",
            "1111"
        ]
    );
    let Reply::Grid(g) = query(format!("SHOW CREATE TABLE {dest}")).await? else {
        panic!()
    };
    let ddl = g.rows[0][1].value.as_ref().unwrap();
    for expected in [
        "AUTO_INCREMENT",
        "UNIQUE KEY `ux`",
        "KEY `ix`",
        "DEFAULT 'hi''s'",
        "测试表",
        "CURRENT_TIMESTAMP(6)",
    ] {
        assert!(ddl.contains(expected), "{expected} missing from {ddl}");
    }
    let cancelled = transfer(&format!("{dest}_cancel"), true);
    cancelled.progress.cancel();
    assert!(copy(cancelled).await.is_err());
    // Cancel after at least one real batch, before publishing the staging table.
    let midflight = transfer(&format!("{dest}_partial"), true);
    let state = midflight.progress.clone();
    let stop = tokio::spawn(async move {
        while state.rows() == 0 {
            tokio::task::yield_now().await;
        }
        state.cancel();
    });
    let err = copy(midflight).await.unwrap_err();
    stop.abort();
    assert!(err.to_string().contains("取消"), "{err:#}");
    let Reply::Tables(tables) = run(dst.clone(), Job::Tables).await? else {
        panic!()
    };
    assert_eq!(
        tables
            .as_slice()
            .iter()
            .filter(|t| t.name.starts_with(&name))
            .count(),
        2
    );
    assert!(
        !tables
            .as_slice()
            .iter()
            .any(|t| t.name.starts_with("_qd_copy_"))
    );
    let extra = format!("{name}_types");
    sql(format!("CREATE TABLE {extra}(k int primary key, state enum('Paid','a,b','b''s'), flags bit(8), j json, payload varbinary(10)) ENGINE=InnoDB")).await?;
    sql(format!(
        "INSERT INTO {extra} VALUES(1,'Paid',b'10000001',JSON_OBJECT('id',123),X'FF0001')"
    ))
    .await?;
    let mut job = transfer(&extra, true);
    job.from.name = extra.clone();
    copy(job).await?;
    let Reply::Grid(g) = query(format!(
        "SELECT state,flags+0,JSON_EXTRACT(j,'$.id'),HEX(payload) FROM {extra}"
    ))
    .await?
    else {
        panic!()
    };
    assert_eq!(
        g.rows[0]
            .iter()
            .map(|c| c.value.as_deref().unwrap())
            .collect::<Vec<_>>(),
        ["Paid", "129", "123", "FF0001"]
    );
    Ok(())
}
