use super::*;

fn dialog(count: usize) -> CopyDialog {
    let source = Profile {
        database: "shop".into(),
        ..Default::default()
    };
    let target = Profile {
        database: "test".into(),
        ..Default::default()
    };
    let tables = (0..count)
        .map(|i| Table {
            schema: "shop".into(),
            name: format!("item_{i}"),
            view: false,
        })
        .collect::<Vec<_>>();
    CopyDialog::new(source, target, &tables, &[])
}
#[test]
fn validation_catches_duplicate_names_and_existing_views_before_any_write() {
    let mut d = dialog(3);
    d.items[1].to.name = "ITEM_0".into();
    d.check();
    assert!(d.items[0].issue.is_some() && d.items[1].issue.is_some());
    d.items[1].include = false;
    d.check();
    assert!(d.valid());
    let mut conflict = d.items[2].to.clone();
    conflict.view = true;
    d.set_catalog(&[conflict]);
    assert!(!d.valid() && d.items[2].issue.is_some());
    assert!(d.waiting.is_none());
}
#[test]
fn preflight_stops_the_whole_batch_when_one_target_has_appeared() {
    let mut d = dialog(4);
    d.phase = Phase::Checking;
    d.waiting = Some(5);
    let mut b = Browser::default();
    let mut worker = Worker::default();
    let response = crate::runtime::Response {
        id: 5,
        result: Ok(Reply::Tables({
            let mut list = TableList::default();
            list.push(d.items[3].to.clone(), String::new());
            list
        })),
        ms: 1,
    };
    d.receive(response, &mut b, &mut worker, &Context::default());
    assert_eq!(worker.pending, 0);
    assert_eq!(d.phase, Phase::Edit);
    assert!(!d.valid());
}
#[test]
fn cancelling_does_not_schedule_the_next_table_or_lose_completed_items() {
    let mut d = dialog(3);
    d.items[0].rows = Some(42);
    d.phase = Phase::Running(1);
    d.waiting = Some(5);
    d.progress.cancel();
    let mut w = Worker::default();
    d.receive(
        crate::runtime::Response {
            id: 5,
            result: Err("已取消复制".into()),
            ms: 5,
        },
        &mut Browser::default(),
        &mut w,
        &Context::default(),
    );
    assert_eq!(d.phase, Phase::Finished);
    assert_eq!(w.pending, 0);
    assert!(d.error.contains("取消"));
    d.edit_remaining();
    assert_eq!(d.next(0), Some(1));
    assert_eq!(d.items[0].rows, Some(42));
}
#[test]
fn collisions_are_renamed_even_if_suggested_suffix_also_exists() {
    let d = dialog(2);
    let mut existing = d.items[0].to.clone();
    let mut copy = existing.clone();
    copy.name.push_str("_copy");
    existing.view = true;
    let plan = CopyDialog::new(
        d.source,
        d.target,
        &[d.items[0].from.clone(), d.items[1].from.clone()],
        &[existing, copy],
    );
    assert_eq!(plan.items[0].to.name, "item_0_copy2");
    assert!(plan.valid());
}

#[test]
#[ignore = "Requires two disposable localhost MySQL instances with independent qd_test databases"]
fn live_batch_transfer() -> anyhow::Result<()> {
    use crate::db::run;
    use std::{
        env,
        time::{Duration, Instant},
    };
    let mut src = Profile {
        name: "A".into(),
        host: "127.0.0.1".into(),
        port: env::var("QD_TEST_PORT")?.parse()?,
        user: "qd".into(),
        password: env::var("QD_TEST_PASSWORD")?,
        insecure: true,
        database: "qd_test".into(),
        ..Default::default()
    };
    if let Ok(port) = env::var("QD_SSH_PORT") {
        src.host = "db.test".into();
        src.ssh = Ssh {
            enabled: true,
            host: "127.0.0.1".into(),
            port: port.parse()?,
            user: "tester".into(),
            fingerprint: env::var("QD_SSH_PIN")?,
            ..Default::default()
        };
        src.ssh_secret = env::var("QD_SSH_PASSWORD")?;
    }
    let dst = Profile {
        name: "B".into(),
        port: env::var("QD_COPY_PORT")?.parse()?,
        ..src.clone()
    };
    assert_ne!(src.port, dst.port);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let sql = |p: &Profile, s: String| runtime.block_on(run(p.clone(), Job::Sql(s)));
    let mut tables = vec![];
    for j in 0..3 {
        let name = format!("batch_{}_{}", std::process::id(), j);
        let generated = if j == 1 {
            ",unsupported int AS (id+1) STORED"
        } else {
            ""
        };
        sql(
            &src,
            format!("CREATE TABLE {name}(id int PRIMARY KEY{generated}) ENGINE=InnoDB"),
        )?;
        sql(&src, format!("INSERT INTO {name}(id) VALUES (1),(2),(3)"))?;
        tables.push(Table {
            schema: "qd_test".into(),
            name,
            view: false,
        });
    }
    let mut w = Worker::default();
    let mut b = Browser::default();
    b.sessions.insert(
        dst.name.clone(),
        tree::Server {
            profile: dst.clone(),
            databases: Some(vec![dst.database.clone()]),
            ..Default::default()
        },
    );
    let ctx = Context::default();
    let mut execute = |d: &mut CopyDialog| {
        d.start(&mut w, &ctx);
        let begin = Instant::now();
        while w.pending > 0 {
            assert_eq!(w.pending, 1);
            assert!(begin.elapsed() < Duration::from_secs(30));
            if let Some(r) = w.poll() {
                if b.expects(r.id) {
                    b.receive(r, &mut w, &ctx);
                } else {
                    d.receive(r, &mut b, &mut w, &ctx);
                }
            } else {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        assert_eq!(d.phase, Phase::Finished, "{}", d.error);
    };
    let mut d = CopyDialog::new(src.clone(), dst.clone(), &tables, &[]);
    execute(&mut d);
    assert_eq!(d.items[0].rows, Some(3), "{}", d.error);
    assert!(d.items[1].issue.is_some() && d.items[2].rows.is_none());
    let Reply::Tables(partial) = runtime.block_on(run(dst.clone(), Job::Tables))? else {
        panic!()
    };
    assert!(
        partial.as_slice().contains(&tables[0])
            && !partial.as_slice().contains(&tables[1])
            && !partial.as_slice().contains(&tables[2])
    );
    sql(
        &src,
        format!("ALTER TABLE {} DROP COLUMN unsupported", tables[1].name),
    )?;
    d.edit_remaining();
    execute(&mut d);
    assert!(d.error.is_empty(), "{}", d.error);
    assert!(d.items.iter().all(|x| x.rows == Some(3)));
    let mut empty = CopyDialog::new(src, dst.clone(), &tables, &tables);
    empty.data = false;
    empty.items[1].include = false;
    empty.items[2].to.name = format!("{}_custom", tables[2].name);
    empty.check();
    execute(&mut empty);
    assert!(empty.error.is_empty(), "{}", empty.error);
    assert_eq!(empty.items[1].rows, None);
    for i in [0, 2] {
        let Reply::Grid(g) = sql(
            &dst,
            format!("SELECT COUNT(*) FROM {}", empty.items[i].to.name),
        )?
        else {
            panic!()
        };
        assert_eq!(g.rows[0][0].value.as_deref(), Some("0"));
    }
    let refreshed = b.sessions["B"].tables[&dst.database].as_slice();
    assert!(!refreshed.contains(&empty.items[1].to));
    assert!(refreshed.contains(&empty.items[2].to));
    Ok(())
}

#[test]
fn sql_server_keeps_equal_names_in_separate_schemas_and_detects_remapping() {
    let p = Profile {
        engine: Engine::SqlServer,
        database: "source".into(),
        ..Default::default()
    };
    let tables = ["sales", "archive"].map(|schema| Table {
        schema: schema.into(),
        name: "orders".into(),
        view: false,
    });
    let mut d = CopyDialog::new(
        p.clone(),
        Profile {
            database: "other".into(),
            ..p
        },
        &tables,
        &[],
    );
    assert!(d.valid());
    d.items[1].to.schema = "sales".into();
    d.check();
    assert!(!d.valid());
    d.items[1].to.name = "orders_history".into();
    d.check();
    assert!(d.valid());
    assert_eq!(suggested_name(&"a".repeat(64), 2, Engine::MySql).len(), 64);
    assert!(
        suggested_name(&"🚀".repeat(64), 1, Engine::SqlServer)
            .encode_utf16()
            .count()
            <= 128
    );
}

#[test]
fn large_batch_keeps_actions_on_screen_and_only_renders_visible_rows() {
    let mut d = dialog(1000);
    let ctx = Context::default();
    let mut w = Worker::default();
    for size in [vec2(890., 540.), vec2(1150., 730.)] {
        for error in ["", "This is a problem. ".repeat(100).as_str()] {
            d.error = error.into();
            let mut positions = vec![];
            let screen = Rect::from_min_size(Pos2::ZERO, size);
            for _ in 0..4 {
                let out = ctx.run(
                    RawInput {
                        screen_rect: Some(screen),
                        ..Default::default()
                    },
                    |ctx| {
                        d.show(ctx, &mut w);
                    },
                );
                positions = out
                    .shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        epaint::Shape::Text(t) => Some((t.galley.text().to_owned(), t.pos)),
                        _ => None,
                    })
                    .collect();
            }
            let (_, start) = positions.iter().find(|(v, _)| v == "开始复制").unwrap();
            assert!(screen.shrink(10.).contains(*start), "{size:?} {start:?}");
            assert!(!positions.iter().any(|(v, _)| v == "item_999"));
            assert!(positions.iter().any(|(v, _)| v == "item_0"));
        }
    }
    assert_eq!(w.pending, 0);
}

#[test]
fn new_engines_plan_multiple_tables_and_handle_schema_and_name_limits() {
    for engine in [Engine::Sqlite, Engine::MariaDb, Engine::PostgreSql] {
        let p = Profile {
            engine,
            host: "source".into(),
            database: if engine == Engine::Sqlite {
                "main"
            } else {
                "warehouse"
            }
            .into(),
            ..Default::default()
        };
        let mut target = p.clone();
        target.host = "dest".into();
        if engine != Engine::Sqlite {
            target.database = "archive".into();
        }
        let schema = if engine == Engine::PostgreSql {
            "sales"
        } else {
            &p.database
        };
        let tables = ["客".repeat(21), "payments".into()].map(|name| Table {
            name,
            schema: schema.into(),
            view: false,
        });
        let mut existing = tables[0].clone();
        if engine == Engine::MariaDb {
            existing.schema = "archive".into();
        }
        let plan = CopyDialog::new(p, target, &tables, &[existing.clone()]);
        assert!(plan.valid());
        assert_eq!(plan.items[1].to.schema, existing.schema);
        assert!(plan.items[0].to.name.ends_with("_copy"));
        if engine == Engine::PostgreSql {
            assert!(plan.items[0].to.name.len() <= 63);
        }
    }
}

#[test]
fn sqlite_batch_copies_two_tables_then_refreshes_target() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let profile = |name: &str| {
        let path = dir.path().join(name);
        let db = rusqlite::Connection::open(&path).unwrap();
        let p = Profile {
            name: name.into(),
            engine: Engine::Sqlite,
            database: "main".into(),
            host: path.display().to_string(),
            ..Default::default()
        };
        (p, db)
    };
    let (src, from) = profile("源.db");
    let (dst, to) = profile("目标.db");
    from.execute_batch("CREATE TABLE a(id INTEGER PRIMARY KEY); INSERT INTO a VALUES (1),(2); CREATE TABLE b(msg TEXT); INSERT INTO b VALUES ('测试');")?;
    let tables = ["a", "b"].map(|s| Table {
        schema: "main".into(),
        name: s.into(),
        view: false,
    });
    let mut d = CopyDialog::new(src, dst.clone(), &tables, &[]);
    let mut w = Worker::default();
    let mut b = Browser::default();
    let ctx = Context::default();
    b.sessions.insert(
        dst.name.clone(),
        tree::Server {
            profile: dst.clone(),
            databases: Some(vec!["main".into()]),
            ..Default::default()
        },
    );
    d.start(&mut w, &ctx);
    let start = std::time::Instant::now();
    while w.pending > 0 {
        assert!(start.elapsed().as_secs() < 20);
        if let Some(r) = w.poll() {
            if b.expects(r.id) {
                b.receive(r, &mut w, &ctx);
            } else {
                d.receive(r, &mut b, &mut w, &ctx);
            }
        } else {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
    assert_eq!(d.phase, Phase::Finished, "{}", d.error);
    assert_eq!(d.items[0].rows, Some(2));
    assert_eq!(d.items[1].rows, Some(1));
    assert_eq!(
        to.query_row("SELECT msg FROM b", [], |r| r.get::<_, String>(0))?,
        "测试"
    );
    assert_eq!(b.sessions[&dst.name].tables["main"].as_slice().len(), 2);
    Ok(())
}
