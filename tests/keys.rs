use querydesk::model::{design::*, *};

fn fixture(e: Engine) -> (Design, Vec<Column>) {
    let t = Table {
        schema: if e == Engine::MySql { "shop" } else { "dbo" }.into(),
        name: "items".into(),
        view: false,
    };
    let mut d = Design::new(&Profile::default(), Some(t));
    let cols: Vec<_> = ["id", "part", "amount"]
        .into_iter()
        .map(|name| Column {
            comment: None,
            name: name.into(),
            kind: "int".into(),
            nullable: false,
            pk: name == "id",
            base: true,
            managed: false,
            editable: false,
        })
        .collect();
    d.original = cols
        .iter()
        .cloned()
        .map(Definition::new)
        .collect::<Vec<_>>()
        .into();
    d.original_indexes = vec![StoredIndex {
        primary: Some(if e == Engine::MySql {
            Primary::MySql
        } else {
            Primary::Clustered
        }),
        key: Index {
            name: if e == Engine::MySql {
                "PRIMARY"
            } else {
                "PK]id"
            }
            .into(),
            unique: true,
            columns: vec!["id".into()],
        },
        locked: true,
    }]
    .into();
    (d, cols)
}
#[test]
fn replacing_primary_and_enabling_auto_increment_is_one_alter() {
    let (mut d, cols) = fixture(Engine::MySql);
    let mut old = d.original[0].draft();
    old.pk = false;
    d.edits.insert(0, old);
    let mut next = d.original[1].draft();
    next.pk = true;
    next.auto = true;
    d.edits.insert(1, next);
    let sql = d.sql(Engine::MySql, &cols).unwrap();
    assert!(
        sql.contains("DROP PRIMARY KEY")
            && sql.contains("ADD PRIMARY KEY (`part`)")
            && sql.contains("MODIFY COLUMN `part` INT NOT NULL AUTO_INCREMENT"),
        "{sql}"
    );
    assert_eq!(sql.matches("ALTER TABLE").count(), 1);
    let mut third = d.original[2].draft();
    third.auto = true;
    d.edits.insert(2, third);
    assert!(d.sql(Engine::MySql, &cols).is_err());
}
#[test]
fn reorder_stays_attached_to_original_and_includes_new_fields() {
    let (mut d, cols) = fixture(Engine::MySql);
    let mut f = d.original[2].draft();
    f.name = "count".into();
    d.edits.insert(2, f);
    d.fields.push(Field {
        name: "sku".into(),
        ..Default::default()
    });
    d.move_row(3, 2, 0);
    d.move_row(3, 3, 1);
    let sql = d.sql(Engine::MySql, &cols).unwrap();
    assert!(
        sql.contains("CHANGE COLUMN `amount` `count` INT NOT NULL FIRST")
            && sql.contains("ADD COLUMN `sku` VARCHAR(100) NULL AFTER `count`"),
        "{sql}"
    );
    assert!(!sql.contains("PRIMARY KEY"));
    d.remove_field(3, 0);
    d.move_row(3, 0, 2);
    assert!(d.order.is_empty());
    assert!(!d.sql(Engine::MySql, &cols).unwrap().contains("FIRST"));
}
#[test]
fn sqlserver_uses_the_actual_constraint_and_adds_new_identity_in_place() {
    let (mut d, cols) = fixture(Engine::SqlServer);
    let mut id = d.original[0].draft();
    id.pk = false;
    d.edits.insert(0, id);
    d.fields.push(Field {
        name: "number".into(),
        kind: Kind::BigInt,
        pk: true,
        auto: true,
        nullable: false,
        ..Default::default()
    });
    let sql = d.sql(Engine::SqlServer, &cols).unwrap();
    assert!(
        sql.contains("DROP CONSTRAINT [PK]]id]")
            && sql.contains("ADD [number] BIGINT IDENTITY(1,1) NOT NULL")
            && sql.contains("ADD CONSTRAINT [PK]]id] PRIMARY KEY CLUSTERED ([number])"),
        "{sql}"
    );
    assert!(!sql.contains("DROP TABLE"));
}
#[test]
fn sqlserver_rebuild_is_guarded_and_copies_by_name() {
    let (mut d, cols) = fixture(Engine::SqlServer);
    let mut f = d.original[0].draft();
    f.auto = true;
    d.edits.insert(0, f);
    d.move_row(3, 2, 1);
    let sql = d.sql(Engine::SqlServer, &cols).unwrap();
    for part in [
        "@@TRANCOUNT",
        "sys.foreign_keys",
        "sys.triggers",
        "sys.database_permissions",
        "IDENTITY_INSERT",
        "[id], [amount], [part]",
        "COUNT_BIG",
        "PK]]id",
        "sp_rename",
    ] {
        assert!(sql.contains(part), "{part} {sql}");
    }
    assert!(sql.find("INSERT INTO").unwrap() < sql.find("DROP TABLE").unwrap());
    std::sync::Arc::make_mut(&mut d.original)[1].special = true;
    assert!(d.sql(Engine::SqlServer, &cols).is_err());
}

#[tokio::test]
#[ignore = "Only for the disposable loopback MySQL qd_test database"]
async fn live_mysql_swap_primary_auto_order_and_undo() -> anyhow::Result<()> {
    use querydesk::db::run;
    let p = Profile {
        name: "test".into(),
        host: "127.0.0.1".into(),
        port: std::env::var("QD_TEST_PORT")?.parse()?,
        user: "qd".into(),
        password: std::env::var("QD_TEST_PASSWORD")?,
        database: "qd_test".into(),
        insecure: true,
        ..Default::default()
    };
    let t = Table {
        schema: p.database.clone(),
        name: format!("qd_keys_{}", std::process::id()),
        view: false,
    };
    let table = t.sql(p.engine);
    let call = |j| run(p.clone(), j);
    call(Job::Sql(format!("CREATE TABLE {table} (id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT PRIMARY KEY, title VARCHAR(48) COLLATE utf8mb4_bin DEFAULT 'A' COMMENT '中文',part INT NOT NULL, batch INT NOT NULL, KEY ix_pair(batch,title)) ENGINE=InnoDB CHARSET=utf8mb4"))).await?;
    call(Job::Sql(format!(
        "INSERT INTO {table} (part,batch) VALUES (10,7),(20,7)"
    )))
    .await?;
    let draft = |r: Reply| {
        let Reply::Structure(defs, keys) = r else {
            panic!()
        };
        let mut d = Design::new(&p, Some(t.clone()));
        d.original = defs.into();
        d.original_indexes = keys.into();
        d
    };
    let mut d = draft(call(Job::Structure(t.clone())).await?);
    assert!(d.original[0].auto());
    let mut old = d.original[0].draft();
    old.auto = false;
    old.pk = false;
    d.edits.insert(0, old);
    let mut part = d.original[2].draft();
    part.auto = true;
    part.pk = true;
    d.edits.insert(2, part);
    d.move_row(4, 2, 0);
    d.move_row(4, 2, 1);
    let mut d = draft(call(Job::ApplyDesign(Box::new(d))).await?);
    assert!(d.original[0].auto() && d.original[0].column.pk);
    assert_eq!(d.original[0].column.name, "part");
    assert_eq!(d.original[1].comment, "中文");
    assert_eq!(d.original[1].default.as_deref(), Some("A"));
    assert_eq!(d.original[2].modifier, "unsigned");
    assert!(!d.original[2].auto() && !d.original[2].column.pk);
    assert!(
        d.original_indexes
            .iter()
            .any(|idx| idx.key.columns == ["batch", "title"])
    );
    call(Job::Sql(format!(
        "INSERT INTO {table}(id,batch) VALUES (3,9)"
    )))
    .await?;
    let Reply::Grid(g) = call(Job::Sql(format!("SELECT * FROM {table} ORDER BY id"))).await? else {
        panic!()
    };
    assert_eq!(g.headers, ["part", "title", "id", "batch"]);
    assert_eq!(g.rows[0][0].value.as_deref(), Some("10"));
    assert_eq!(g.rows[2][0].value.as_deref(), Some("21"));
    let mut part = d.original[0].draft();
    part.auto = false;
    part.pk = false;
    d.edits.insert(0, part);
    let mut d = draft(call(Job::ApplyDesign(Box::new(d))).await?);
    assert!(!d.original.iter().any(|c| c.auto() || c.column.pk));
    for i in [2, 3] {
        let mut f = d.original[i].draft();
        f.pk = true;
        d.edits.insert(i, f);
    }
    let mut d = draft(call(Job::ApplyDesign(Box::new(d))).await?);
    d.move_row(4, 3, 0);
    d.fields.push(Field {
        name: "tag".into(),
        ..Default::default()
    });
    d.move_row(4, 4, 1);
    let d = draft(call(Job::ApplyDesign(Box::new(d))).await?);
    assert!(
        d.original_indexes
            .iter()
            .any(|idx| idx.primary.is_some() && idx.key.columns == ["id", "batch"])
    );
    assert_eq!(
        d.original
            .iter()
            .map(|d| d.column.name.as_str())
            .collect::<Vec<_>>(),
        ["batch", "tag", "part", "title", "id"]
    );
    call(Job::Sql(format!("UPDATE {table} SET part=0 WHERE id=1"))).await?;
    let mut d = d;
    let mut part = d.original[2].draft();
    part.auto = true;
    d.edits.insert(2, part);
    d.indexes.push(Index {
        name: "ix_part".into(),
        unique: true,
        columns: vec!["part".into()],
    });
    let error = call(Job::ApplyDesign(Box::new(d))).await.unwrap_err();
    assert!(error.to_string().contains("NULL 或 0"), "{error:#}");
    let Reply::Grid(g) = call(Job::Sql(format!("SELECT part FROM {table} WHERE id=1"))).await?
    else {
        panic!()
    };
    assert_eq!(g.rows[0][0].value.as_deref(), Some("0"));
    call(Job::Sql(format!("DROP TABLE {table}"))).await?;
    Ok(())
}

#[test]
fn reject_changed_or_incomplete_rebuild_before_commit() {
    let (mut d, _) = fixture(Engine::SqlServer);
    d.move_row(3, 2, 0);
    let mut after = vec![
        d.original[2].clone(),
        d.original[0].clone(),
        d.original[1].clone(),
    ];
    assert!(d.verify_rebuild(&after, &d.original_indexes).is_ok());
    assert!(d.verify_rebuild(&after, &[]).is_err());
    assert!(d.verify_rebuild(&d.original, &d.original_indexes).is_err());
    after[2].column.nullable = true;
    assert!(d.verify_rebuild(&after, &d.original_indexes).is_err());
}

#[test]
fn existing_mysql_auto_needs_an_index_and_cannot_lose_auto_on_reorder() {
    let (mut d, mut cols) = fixture(Engine::MySql);
    cols[0].managed = true;
    let original = &mut std::sync::Arc::make_mut(&mut d.original)[0];
    original.column = cols[0].clone();
    original.extra = "auto_increment".into();
    let mut f = original.draft();
    f.pk = false;
    d.edits.insert(0, f);
    assert!(d.sql(Engine::MySql, &cols).is_err());
    d.indexes.push(Index {
        name: "ix_id".into(),
        columns: vec!["id".into()],
        unique: true,
    });
    let s = d.sql(Engine::MySql, &cols).unwrap();
    assert!(
        s.contains("DROP PRIMARY KEY") && s.contains("ADD UNIQUE INDEX") && !s.contains("MODIFY")
    );
    d.edits.clear();
    d.indexes.clear();
    d.move_row(3, 0, 2);
    assert!(
        !d.sql(Engine::MySql, &cols)
            .unwrap()
            .contains("DROP PRIMARY")
    );
}

#[test]
fn new_mysql_table_auto_needs_key_at_create_time() {
    let mut d = Design::new(
        &Profile {
            database: "shop".into(),
            ..Default::default()
        },
        None,
    );
    d.target.name = "orders".into();
    d.fields[0].pk = false;
    d.indexes.push(Index {
        name: "ix".into(),
        columns: vec!["id".into()],
        unique: false,
    });
    assert!(d.sql(Engine::MySql, &[]).is_err());
}
