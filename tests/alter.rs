use querydesk::model::{
    design::{Definition, Design, Index},
    *,
};
fn setup(engine: Engine) -> (Design, Vec<Column>) {
    let p = Profile {
        engine,
        database: "shop".into(),
        ..Default::default()
    };
    let table = Table {
        schema: if engine == Engine::MySql {
            "shop"
        } else {
            "dbo"
        }
        .into(),
        name: "orders".into(),
        view: false,
    };
    let mut d = Design::new(&p, Some(table));
    let column = Column {
        comment: None,
        name: "title".into(),
        kind: "varchar".into(),
        nullable: true,
        base: true,
        pk: false,
        managed: false,
        editable: false,
    };
    let mut def = Definition::new(column.clone());
    def.size = "30".into();
    if engine == Engine::MySql {
        def.charset = Some("utf8mb4".into());
        def.collation = Some("utf8mb4_bin".into());
        def.default = Some("a'b".into());
        def.comment = "备注".into();
    }
    d.original = vec![def].into();
    (d, vec![column])
}
#[test]
fn mysql_alter_keeps_attributes_and_indexes_use_the_new_name() {
    let (mut d, cols) = setup(Engine::MySql);
    let mut field = d.original[0].draft();
    field.name = "new`title".into();
    field.size = "160".into();
    field.nullable = false;
    d.edits.insert(0, field);
    d.indexes.push(Index {
        name: "ix".into(),
        columns: vec!["new`title".into()],
        unique: false,
    });
    let sql = d.sql(Engine::MySql, &cols).unwrap();
    assert!(sql.contains("CHANGE COLUMN `title` `new``title` VARCHAR(160) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin NOT NULL DEFAULT 'a''b' COMMENT '备注'"),"{sql}");
    assert!(sql.contains("ADD INDEX `ix` (`new``title`)"));
    assert_eq!(sql.matches("ALTER TABLE").count(), 1);
}

#[test]
fn sql_server_alters_before_renaming_and_quotes_names() {
    let (mut d, cols) = setup(Engine::SqlServer);
    let mut field = d.original[0].draft();
    field.name = "agent's name".into();
    field.kind = "nvarchar".into();
    field.size = "250".into();
    d.edits.insert(0, field);
    let sql = d.sql(Engine::SqlServer, &cols).unwrap();
    assert!(
        sql.starts_with("ALTER TABLE [dbo].[orders] ALTER COLUMN [title] NVARCHAR(250) NULL;"),
        "{sql}"
    );
    assert!(sql.contains("sys.sp_rename N'[dbo].[orders].[title]', N'agent''s name', N'COLUMN'"));
}

#[test]
fn rejects_invalid_type_size_duplicate_name_and_stale_metadata() {
    let (mut d, cols) = setup(Engine::MySql);
    let mut field = d.original[0].draft();
    field.size = "8) DEFAULT 1".into();
    d.edits.insert(0, field.clone());
    assert!(d.sql(Engine::MySql, &cols).is_err());
    field.size = "80".into();
    field.kind = "int;".into();
    d.edits.insert(0, field.clone());
    assert!(d.sql(Engine::MySql, &cols).is_err());
    field.kind = "varchar".into();
    d.edits.insert(0, field);
    let mut fresh = d.original.to_vec();
    fresh[0].size = "50".into();
    assert!(d.checked_steps(Engine::MySql, &fresh, &[]).is_err());
    assert!(d.checked_steps(Engine::MySql, &d.original, &[]).is_ok());
    d.fields.push(design::Field {
        name: "TITLE".into(),
        ..Default::default()
    });
    assert!(d.sql(Engine::MySql, &cols).is_err());
}

#[tokio::test]
#[ignore = "Only for a disposable loopback MySQL qd_test database"]
async fn live_alter_preserves_data_and_rejects_a_stale_designer() -> anyhow::Result<()> {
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
    let table = Table {
        schema: p.database.clone(),
        name: format!("qd_alter_{}", std::process::id()),
        view: false,
    };
    let t = table.sql(p.engine);
    let call = |j| run(p.clone(), j);
    call(Job::Sql(format!("CREATE TABLE {t} (id bigint unsigned auto_increment primary key, title varchar(32) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin DEFAULT 'it''s' COMMENT '标题', amount decimal(12,2) unsigned not null, ts datetime(6) DEFAULT CURRENT_TIMESTAMP(6) ON UPDATE CURRENT_TIMESTAMP(6)) ENGINE=InnoDB"))).await?;
    call(Job::Sql(format!("INSERT INTO {t}(amount) VALUES (22.65)"))).await?;
    let Reply::Structure(defs, keys) = call(Job::Structure(table.clone())).await? else {
        panic!()
    };
    assert!(defs[0].auto() && defs[0].locked(p.engine).is_none());
    let mut d = Design::new(&p, Some(table.clone()));
    d.original = defs.into();
    d.original_indexes = keys.into();
    for (i, size) in [(1, "160"), (2, "18,3"), (3, "6")] {
        let mut f = d.original[i].draft();
        f.size = size.into();
        if i == 1 {
            f.name = "caption".into();
            f.nullable = false;
        }
        if i == 3 {
            f.comment = "更新时间".into();
        }
        d.edits.insert(i, f);
    }
    d.indexes.push(Index {
        name: "ix_caption".into(),
        columns: vec!["caption".into()],
        unique: false,
    });
    let Reply::Structure(result, keys) = call(Job::ApplyDesign(Box::new(d.clone()))).await? else {
        panic!()
    };
    assert_eq!(result[1].size, "160");
    assert_eq!(result[1].column.name, "caption");
    assert!(!result[1].column.nullable);
    assert_eq!(result[1].comment, "标题");
    assert_eq!(result[1].collation, d.original[1].collation);
    assert_eq!(result[1].default, d.original[1].default);
    assert_eq!(result[2].modifier, "unsigned");
    assert_eq!(result[3].extra, d.original[3].extra);
    let err = call(Job::ApplyDesign(Box::new(d))).await.unwrap_err();
    assert!(err.to_string().contains("已变化"));
    let Reply::Grid(grid) = call(Job::Sql(format!("SELECT caption,amount FROM {t}"))).await? else {
        panic!()
    };
    assert_eq!(grid.rows[0][0].value.as_deref(), Some("it's"));
    assert_eq!(grid.rows[0][1].value.as_deref(), Some("22.650"));
    let mut d = Design::new(&p, Some(table.clone()));
    d.original = result.into();
    d.original_indexes = keys.into();
    let ix = d
        .original_indexes
        .iter()
        .position(|x| x.key.name == "ix_caption")
        .unwrap();
    assert!(!d.original_indexes[ix].locked);
    assert!(
        d.original_indexes
            .iter()
            .any(|x| x.key.name == "PRIMARY" && x.locked)
    );
    d.index_edits.insert(
        ix,
        Some(Index {
            name: "ix_both".into(),
            unique: true,
            columns: vec!["amount".into(), "caption".into()],
        }),
    );
    let mut field = d.original[1].draft();
    field.default = design::DefaultValue::Literal("O'Brien".into());
    d.edits.insert(1, field);
    d.removed.insert(3);
    let Reply::Structure(result, keys) = call(Job::ApplyDesign(Box::new(d))).await? else {
        panic!()
    };
    assert_eq!(result.len(), 3);
    assert_eq!(result[1].default.as_deref(), Some("O'Brien"));
    assert!(keys.iter().any(|k| k.key.name == "ix_both"
        && k.key.unique
        && k.key.columns == ["amount", "caption"]));
    call(Job::Sql(format!("INSERT INTO {t}(amount) VALUES (1)"))).await?;
    let Reply::Grid(g) = call(Job::Sql(format!("SELECT caption FROM {t} ORDER BY id"))).await?
    else {
        panic!()
    };
    assert_eq!(g.rows[0][0].value.as_deref(), Some("it's"));
    assert_eq!(g.rows[1][0].value.as_deref(), Some("O'Brien"));
    let mut d = Design::new(&p, Some(table.clone()));
    d.original = result.into();
    d.original_indexes = keys.into();
    let ix = d
        .original_indexes
        .iter()
        .position(|x| x.key.name == "ix_both")
        .unwrap();
    let mut key = d.original_indexes[ix].key.clone();
    key.name = "ix_renamed".into();
    d.index_edits.insert(ix, Some(key));
    let Reply::Structure(result, keys) = call(Job::ApplyDesign(Box::new(d))).await? else {
        panic!()
    };
    let mut d = Design::new(&p, Some(table.clone()));
    d.original = result.into();
    d.original_indexes = keys.into();
    let ix = d
        .original_indexes
        .iter()
        .position(|x| x.key.name == "ix_renamed")
        .unwrap();
    d.index_edits.insert(ix, None);
    let mut field = d.original[1].draft();
    field.default = design::DefaultValue::Absent;
    d.edits.insert(1, field);
    call(Job::Sql(format!("CREATE INDEX other ON {t}(amount)"))).await?;
    assert!(
        call(Job::ApplyDesign(Box::new(d.clone())))
            .await
            .unwrap_err()
            .to_string()
            .contains("已变化")
    );
    call(Job::Sql(format!("DROP INDEX other ON {t}"))).await?;
    let Reply::Structure(result, keys) = call(Job::ApplyDesign(Box::new(d))).await? else {
        panic!()
    };
    assert_eq!(result[1].default, None);
    assert_eq!(keys.len(), 1);
    call(Job::Sql(format!("DROP TABLE {t}"))).await?;
    Ok(())
}

#[test]
fn generated_columns_special_defaults_and_direct_key_deletion_are_guarded() {
    for e in [Engine::MySql, Engine::SqlServer] {
        for managed in [true, false] {
            let (mut d, mut cols) = setup(e);
            cols[0].managed = managed;
            cols[0].pk = !managed;
            cols[0].nullable = false;
            let mut original = d.original[0].clone();
            original.column = cols[0].clone();
            let locked = managed || e == Engine::SqlServer;
            assert_eq!(original.locked(e).is_some(), locked);
            let other = Column {
                comment: None,
                name: "extra".into(),
                managed: false,
                pk: false,
                ..cols[0].clone()
            };
            cols.push(other.clone());
            d.original = vec![original, Definition::new(other)].into();
            d.removed.insert(0);
            assert!(
                d.sql(e, &cols)
                    .unwrap_err()
                    .to_string()
                    .contains("字段不可删除")
            );
            d.removed.clear();
            let mut f = d.original[0].draft();
            f.size = "180".into();
            d.edits.insert(0, f);
            assert_eq!(d.sql(e, &cols).is_err(), locked);
        }
    }
    let (mut d, cols) = setup(Engine::MySql);
    let mut original = d.original[0].clone();
    original.extra = "DEFAULT_GENERATED".into();
    original.default = Some("uuid()".into());
    d.original = vec![original].into();
    let mut f = d.original[0].draft();
    f.comment = "说明".into();
    d.edits.insert(0, f);
    assert!(d.sql(Engine::MySql, &cols).is_err());
}

fn indexed(e: Engine) -> (Design, Vec<Column>) {
    let (mut d, mut cols) = setup(e);
    let mut defs = d.original.to_vec();
    let mut second = defs[0].clone();
    second.column.name = "code".into();
    second.default = None;
    cols.push(second.column.clone());
    defs.push(second);
    d.original = defs.into();
    d.original_indexes = vec![design::StoredIndex {
        primary: None,
        key: Index {
            name: "ix_old".into(),
            unique: false,
            columns: vec!["title".into(), "code".into()],
        },
        locked: false,
    }]
    .into();
    (d, cols)
}
#[test]
fn drop_requires_resolving_indexes_and_preserves_one_column() {
    for e in [Engine::MySql, Engine::SqlServer] {
        let (mut d, cols) = indexed(e);
        d.removed.insert(0);
        assert!(d.sql(e, &cols).is_err());
        d.index_edits.insert(
            0,
            Some(Index {
                name: "ix_new".into(),
                unique: true,
                columns: vec!["code".into()],
            }),
        );
        let sql = d.sql(e, &cols).unwrap();
        assert!(sql.find("DROP INDEX").unwrap() < sql.find("DROP COLUMN").unwrap());
        assert!(sql.contains("UNIQUE INDEX") && sql.contains("ix_new"));
        assert!(d.checked_steps(e, &d.original, &[]).is_err());
        d.index_edits.insert(0, None);
        assert!(!d.sql(e, &cols).unwrap().contains("CREATE"));
        d.removed.insert(1);
        assert!(d.sql(e, &cols).is_err());
        d.removed.clear();
        std::sync::Arc::make_mut(&mut d.original_indexes)[0].locked = true;
        assert!(d.sql(e, &cols).is_err());
    }
}
#[test]
fn sqlserver_default_constraint_is_dropped_before_rename_or_delete() {
    let e = Engine::SqlServer;
    let (mut d, cols) = indexed(e);
    let def = &mut std::sync::Arc::make_mut(&mut d.original)[0];
    def.default = Some("(N'old')".into());
    def.constraint = Some("df]old".into());
    let mut f = def.draft();
    f.name = "caption".into();
    f.default = design::DefaultValue::Literal("书'名".into());
    d.edits.insert(0, f);
    let sql = d.sql(e, &cols).unwrap();
    assert!(sql.starts_with("ALTER TABLE [dbo].[orders] DROP CONSTRAINT [df]]old];"));
    assert!(sql.contains("ADD CONSTRAINT [df]]old] DEFAULT N'书''名' FOR [caption]"));
    d.edits.clear();
    d.index_edits.insert(0, None);
    d.removed.insert(0);
    let sql = d.sql(e, &cols).unwrap();
    assert!(sql.find("DROP CONSTRAINT").unwrap() < sql.find("DROP COLUMN [title]").unwrap());
}
#[test]
fn distinct_defaults_and_new_fields() {
    use design::DefaultValue::*;
    let e = Engine::MySql;
    let (mut d, cols) = setup(e);
    for (value, expected) in [
        (Literal("".into()), "DEFAULT ''"),
        (Literal("NULL".into()), "DEFAULT 'NULL'"),
        (Null, "DEFAULT NULL"),
        (Literal("O'Brien".into()), "DEFAULT 'O''Brien'"),
    ] {
        let mut f = d.original[0].draft();
        f.default = value;
        d.edits.insert(0, f);
        assert!(d.sql(e, &cols).unwrap().contains(expected));
    }
    let f = d.edits.get_mut(&0).unwrap();
    f.default = Null;
    f.nullable = false;
    assert!(d.sql(e, &cols).is_err());
    d.edits.get_mut(&0).unwrap().default = Absent;
    assert!(!d.sql(e, &cols).unwrap().contains(" DEFAULT "));
    d.fields.push(design::Field {
        name: "ts".into(),
        kind: design::Kind::DateTime,
        default: CurrentTimestamp,
        ..Default::default()
    });
    assert!(
        d.sql(e, &cols)
            .unwrap()
            .contains("DEFAULT CURRENT_TIMESTAMP")
    );
    d.fields[0].kind = design::Kind::Int;
    assert!(d.sql(e, &cols).is_err());
}

#[test]
fn rename_only_does_not_drop_the_index() {
    for e in [Engine::MySql, Engine::SqlServer] {
        let (mut d, cols) = indexed(e);
        let mut idx = d.original_indexes[0].key.clone();
        idx.name = "ix'new".into();
        d.index_edits.insert(0, Some(idx));
        let s = d.sql(e, &cols).unwrap();
        assert!(!s.contains("DROP") && !s.contains("CREATE"), "{s}");
        if e == Engine::MySql {
            assert!(s.contains("RENAME INDEX `ix_old` TO `ix'new`"));
        } else {
            assert!(s.contains("sp_rename N'[dbo].[orders].[ix_old]', N'ix''new', N'INDEX'"));
        }
    }
}

#[test]
fn default_only_does_not_restate_the_mysql_column() {
    let (mut d, cols) = setup(Engine::MySql);
    let mut f = d.original[0].draft();
    f.default = design::DefaultValue::Literal("pending".into());
    d.edits.insert(0, f);
    let sql = d.sql(Engine::MySql, &cols).unwrap();
    assert!(
        sql.contains("ALTER COLUMN `title` SET DEFAULT 'pending'")
            && !sql.contains("MODIFY COLUMN"),
        "{sql}"
    );
    d.edits.get_mut(&0).unwrap().default = design::DefaultValue::Absent;
    assert!(
        d.sql(Engine::MySql, &cols)
            .unwrap()
            .contains("ALTER COLUMN `title` DROP DEFAULT")
    );
}

#[tokio::test]
#[ignore = "Only for a disposable loopback MySQL qd_test database"]
async fn live_mysql_design_is_independent_of_grid_engine() -> anyhow::Result<()> {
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
    let call = |j| run(p.clone(), j);
    for engine in ["MyISAM", "MEMORY", "InnoDB"] {
        let table = Table {
            schema: p.database.clone(),
            name: format!(
                "qd_readonly_{}_{}",
                engine.to_lowercase(),
                std::process::id()
            ),
            view: false,
        };
        let sql = table.sql(p.engine);
        call(Job::Sql(format!("CREATE TABLE {sql} (id INT UNSIGNED NOT NULL AUTO_INCREMENT PRIMARY KEY, title VARCHAR(32) NOT NULL, qty INT DEFAULT 7) ENGINE={engine}"))).await?;
        call(Job::Sql(format!(
            "INSERT INTO {sql} (title) VALUES ('测试')"
        )))
        .await?;
        let Reply::Structure(defs, keys) = call(Job::Structure(table.clone())).await? else {
            panic!()
        };
        for i in [1, 2, 0] {
            assert_eq!(
                defs[i].locked(p.engine),
                None,
                "{engine} {}",
                defs[i].column.name
            );
        }
        let mut d = Design::new(&p, Some(table.clone()));
        d.original = defs.into();
        d.original_indexes = keys.into();
        let mut id = d.original[0].draft();
        id.name = "item_id".into();
        id.kind = "bigint".into();
        id.comment = "编号".into();
        d.edits.insert(0, id);
        let mut f = d.original[1].draft();
        f.size = "80".into();
        d.edits.insert(1, f);
        d.move_row(3, 2, 1);
        let Reply::Structure(result, _) = call(Job::ApplyDesign(Box::new(d))).await? else {
            panic!()
        };
        assert_eq!(result[0].column.name, "item_id");
        assert!(result[0].column.pk && result[0].auto());
        assert_eq!(result[0].modifier, "unsigned");
        assert_eq!(result[0].comment, "编号");
        assert_eq!(result[0].column.comment.as_deref(), Some("编号"));
        assert_eq!(result[2].size, "80");
        let Reply::Columns(cols) = call(Job::Columns(table.clone())).await? else {
            panic!()
        };
        assert_eq!(cols[0].comment.as_deref(), Some("编号"));
        assert_eq!(cols[2].editable, engine == "InnoDB");
        let Reply::Grid(g) = call(Job::Sql(format!("SELECT * FROM {sql}"))).await? else {
            panic!()
        };
        assert_eq!(g.headers, ["item_id", "qty", "title"]);
        assert_eq!(
            g.rows[0]
                .iter()
                .map(|c| c.value.as_deref().unwrap())
                .collect::<Vec<_>>(),
            ["1", "7", "测试"]
        );
        call(Job::Sql(format!("DROP TABLE {sql}"))).await?;
    }
    Ok(())
}
