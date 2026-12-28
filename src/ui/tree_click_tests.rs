use super::*;

// Exercise hit testing with pointer events against the painted navigation rows.
struct Window {
    app: App,
    ctx: Context,
    time: f64,
    labels: Vec<(String, Rect)>,
    objects: Vec<(String, Rect)>,
}
impl Window {
    fn new() -> Self {
        let mut app = App::new();
        app.objects = true;
        let p = Profile {
            name: "Server-A".into(),
            database: "sales".into(),
            ..Default::default()
        };
        app.items.push(p.clone());
        app.browser.p = p.clone();
        let mut server = tree::Server {
            profile: p,
            databases: Some(vec!["sales".into(), "archive".into()]),
            ..Default::default()
        };
        server.tables.entry("sales".into()).or_default().push(
            Table {
                schema: "sales".into(),
                name: "orders".into(),
                view: false,
            },
            "客户订单".into(),
        );
        app.browser.sessions.insert("Server-A".into(), server);
        app.browser.set_open(&Node::Server("Server-A".into()), true);
        app.browser
            .set_open(&Node::Database("Server-A".into(), "sales".into()), true);
        let mut w = Self {
            app,
            ctx: Context::default(),
            time: 0.,
            labels: vec![],
            objects: vec![],
        };
        w.ctx.style_mut(|s| s.animation_time = 0.);
        w.frame(vec![]);
        w.frame(vec![]);
        w
    }
    fn draw(&mut self, events: Vec<Event>) -> FullOutput {
        self.time += 0.03;
        self.ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1150., 730.))),
                modifiers: events
                    .iter()
                    .find_map(|e| match e {
                        Event::PointerButton { modifiers, .. } | Event::Key { modifiers, .. } => {
                            Some(*modifiers)
                        }
                        _ => None,
                    })
                    .unwrap_or_default(),
                events,
                time: Some(self.time),
                ..Default::default()
            },
            |ctx| self.app.draw(ctx),
        )
    }
    fn frame(&mut self, events: Vec<Event>) {
        let frame = self.draw(events);
        self.labels.clear();
        self.objects.clear();
        for s in frame.shapes {
            if let epaint::Shape::Text(t) = s.shape
                && t.pos.y > 90.
                && t.pos.y < 695.
            {
                let labels = if t.pos.x < 240. {
                    &mut self.labels
                } else if t.pos.x > 260. {
                    &mut self.objects
                } else {
                    continue;
                };
                labels.push((
                    t.galley.text().to_owned(),
                    Rect::from_min_size(t.pos, t.galley.size()),
                ));
            }
        }
    }
    fn find(&self, name: &str) -> Option<Rect> {
        self.labels
            .iter()
            .find(|(label, _)| label == name)
            .map(|(_, r)| *r)
    }
    fn click(&mut self, name: &str, arrow: bool) {
        let row = self
            .find(name)
            .unwrap_or_else(|| panic!("missing {name}, {:?}", self.labels));
        let pos = if arrow {
            row.left_center() - vec2(30., 0.)
        } else {
            row.center()
        };
        self.frame(vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            self.frame(vec![Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            }])
        }
        self.frame(vec![]);
    }
}
#[test]
fn collapse_database_and_restore_children() {
    let mut w = Window::new();
    assert!(w.find("orders").is_some());
    w.click("sales", true);
    assert!(
        w.find("orders").is_none(),
        "arrow did not collapse the database"
    );
    w.click("sales", true);
    assert!(w.find("orders").is_some());
    assert_eq!(w.app.w.pending, 0);
}
#[test]
fn collapse_server_without_closing_tabs() {
    let mut w = Window::new();
    w.app
        .tabs
        .open_query(w.app.browser.p.clone(), "SELECT 1".into());
    w.click("Server-A", true);
    assert!(w.find("sales").is_none(), "server did not collapse");
    assert!(!w.app.tabs.is_empty());
    w.click("Server-A", true);
    assert!(w.find("orders").is_some());
    assert_eq!(w.app.w.pending, 0);
}
#[test]
fn single_click_only_selects() {
    let mut w = Window::new();
    w.click("archive", false);
    assert_eq!(
        w.app.w.pending, 0,
        "selecting a name must not query the database"
    );
    assert!(w.find("orders").is_some());
}
#[test]
fn selecting_unloaded_database_hides_previous_tables() {
    let mut w = Window::new();
    w.click("archive", false);
    assert_eq!(
        w.app.browser.selected,
        Some(Node::Database("Server-A".into(), "archive".into()))
    );
    assert!(w.objects.is_empty());
    assert_eq!(w.app.w.pending, 0);
}
#[test]
fn two_fast_clicks_on_different_names_are_not_a_double_click() {
    let mut w = Window::new();
    w.click("Server-A", false);
    w.click("sales", false);
    assert!(w.find("orders").is_some());
    w.click("sales", false);
    assert!(w.find("orders").is_none());
    w.click("sales", false);
    w.click("sales", false);
    assert!(w.find("orders").is_some());
}
#[test]
fn group_and_folder_remember_their_children() {
    let mut w = Window::new();
    w.click("表", true);
    assert!(w.find("orders").is_none());
    w.click("未分组  (1)", true);
    assert!(w.find("Server-A").is_none());
    w.click("未分组  (1)", false);
    assert!(w.find("Server-A").is_none());
    w.click("未分组  (1)", false);
    assert!(w.find("表").is_some());
    assert!(w.find("orders").is_none());
    w.click("表", true);
    assert!(w.find("orders").is_some());
}
#[test]
fn same_database_name_on_another_connection_is_independent() {
    let mut w = Window::new();
    let p = Profile {
        name: "Server-B".into(),
        ..Default::default()
    };
    w.app.items.push(p.clone());
    let mut server = tree::Server {
        profile: p,
        databases: Some(vec!["sales".into()]),
        ..Default::default()
    };
    server.tables.entry("sales".into()).or_default().push(
        Table {
            schema: "sales".into(),
            name: "customers".into(),
            view: false,
        },
        String::new(),
    );
    w.app.browser.sessions.insert("Server-B".into(), server);
    w.app
        .browser
        .set_open(&Node::Server("Server-B".into()), true);
    w.app
        .browser
        .set_open(&Node::Database("Server-B".into(), "sales".into()), true);
    w.frame(vec![]);
    w.click("sales", true);
    assert!(w.find("orders").is_none());
    assert!(w.find("customers").is_some());
    w.click("Server-A", true);
    assert!(w.find("customers").is_some());
    w.click("Server-A", true);
    assert!(w.find("orders").is_none());
}
#[test]
fn tables_keep_separate_fields_and_double_click_opens_data() {
    let mut w = Window::new();
    let server = w.app.browser.sessions.get_mut("Server-A").unwrap();
    let tables = server.tables.get_mut("sales").unwrap();
    tables.push(
        Table {
            name: "lines".into(),
            ..tables.as_slice()[0].clone()
        },
        String::new(),
    );
    for table in tables.as_slice() {
        server.columns.insert(
            ("sales".into(), table.clone()),
            vec![Column {
                comment: None,
                name: format!("{}_id", table.name),
                kind: "int".into(),
                editable: false,
                pk: false,
                nullable: false,
                base: true,
                managed: false,
            }],
        );
    }
    w.frame(vec![]);
    w.click("orders", true);
    w.click("lines", true);
    assert!(w.find("orders_id   int").is_some());
    assert!(w.find("lines_id   int").is_some());
    w.click("orders", true);
    assert!(w.find("orders_id   int").is_none());
    assert!(w.find("lines_id   int").is_some());
    assert_eq!(w.app.w.pending, 0);
    w.app.w.pending = 4; // Force offline operation when the table tab requests its first page.
    w.click("orders", false);
    assert!(w.app.tabs.is_empty());
    w.click("orders", false);
    let (p, table) = w.app.tabs.active().unwrap();
    assert_eq!(p.database, "sales");
    assert_eq!(table.unwrap().name, "orders");
}
#[test]
fn late_reply_cannot_reopen_a_branch_or_replace_a_new_session() {
    let mut w = Window::new();
    let key = Node::Database("Server-A".into(), "archive".into());
    w.app.browser.set_open(&key, true);
    w.app.browser.pending.insert(key.clone(), 42);
    w.click("archive", true);
    let reply = |id| Response {
        id,
        ms: 1,
        result: Ok(Reply::Tables(TableList::default())),
    };
    w.app.browser.receive(reply(42), &mut w.app.w, &w.ctx);
    assert!(!w.app.browser.expanded(&key));
    assert_eq!(w.app.browser.p.database, "sales");
    w.click("archive", true);
    assert_eq!(w.app.w.pending, 0);
    w.app.browser.pending.insert(key.clone(), 43);
    w.app.browser.disconnect("Server-A");
    w.app
        .browser
        .sessions
        .insert("Server-A".into(), tree::Server::default());
    w.app.browser.receive(reply(43), &mut w.app.w, &w.ctx);
    assert!(w.app.browser.sessions["Server-A"].tables.is_empty());
}
#[test]
fn connecting_does_not_move_the_row_under_the_pointer() {
    let mut w = Window::new();
    let before = w.find("Server-A").unwrap();
    w.app.browser.disconnect("Server-A");
    w.frame(vec![]);
    assert_eq!(before.center().y, w.find("Server-A").unwrap().center().y);
}
#[test]
fn refreshing_one_database_drops_only_its_stale_field_requests() {
    let mut w = Window::new();
    let b = &mut w.app.browser;
    let t = b.tables()[0].clone();
    let table = Node::Table("Server-A".into(), "sales".into(), t.clone());
    b.pending.insert(table.clone(), 11);
    b.pending.insert(
        Node::Table("Server-A".into(), "archive".into(), t.clone()),
        12,
    );
    b.pending
        .insert(Node::Database("Server-A".into(), "sales".into()), 13);
    b.receive(
        Response {
            id: 13,
            ms: 0,
            result: Ok(Reply::Tables({
                let mut list = TableList::default();
                list.push(t, String::new());
                list
            })),
        },
        &mut w.app.w,
        &w.ctx,
    );
    assert!(!b.expects(11));
    assert!(b.expects(12));
    b.receive(
        Response {
            id: 11,
            ms: 0,
            result: Ok(Reply::Columns(vec![])),
        },
        &mut w.app.w,
        &w.ctx,
    );
    assert!(b.sessions["Server-A"].columns.is_empty());
}

#[test]
fn f6_does_not_replace_the_current_query() {
    let mut w = Window::new();
    w.app
        .tabs
        .open_query(w.app.browser.p.clone(), "SELECT 1".into());
    w.app.objects = false;
    w.press(Key::F6, Modifiers::NONE);
    assert!(!w.app.objects);
    assert_eq!(w.app.tabs.active().unwrap().0.database, "sales");
    assert_eq!(w.app.w.pending, 0);
}

#[test]
fn query_on_selected_server_does_not_target_previous_server() {
    let mut w = Window::new();
    let p = Profile {
        name: "Server-B".into(),
        database: "sales2".into(),
        ..Default::default()
    };
    w.app.items.push(p.clone());
    w.app.browser.sessions.insert(
        p.name.clone(),
        tree::Server {
            profile: p.clone(),
            databases: Some(vec![p.database.clone()]),
            ..Default::default()
        },
    );
    w.app.browser.selected = Some(Node::Server(p.name.clone()));
    w.app.action(Action::Query(None), &w.ctx);
    let target = w.app.tabs.active().unwrap().0;
    assert_eq!(target.name, "Server-B");
    assert_eq!(target.database, "sales2");
    assert_eq!(w.app.w.pending, 0);
}

#[test]
fn empty_workspace_after_disconnect_and_without_any_profiles() {
    let mut w = Window::new();
    w.app.action(Action::Disconnect("Server-A".into()), &w.ctx);
    w.frame(vec![]);
    assert!(w.find("Server-A").is_some());
    assert!(w.objects.is_empty(), "{:?}", w.objects);
    w.app.items.clear();
    w.frame(vec![]);
    assert!(w.objects.is_empty(), "{:?}", w.objects);
    assert_eq!(w.app.w.pending, 0);
}

#[test]
fn only_an_open_database_shows_the_object_list() {
    let mut w = Window::new();
    assert!(w.object("orders").is_some());
    w.click("Server-A", false);
    assert!(w.objects.is_empty(), "{:?}", w.objects);
    w.click("sales", false);
    assert!(w.object("orders").is_some());
    w.click("未分组  (1)", false);
    assert!(w.objects.is_empty());
    w.click("sales", false);
    assert!(w.object("orders").is_some());
    w.app.items.push(Profile {
        name: "Offline".into(),
        ..Default::default()
    });
    w.frame(vec![]);
    w.click("Offline", false);
    assert!(w.objects.is_empty());
    assert_eq!(w.app.w.pending, 0);
}

#[test]
fn connected_without_a_database_has_no_central_database_list() {
    let mut w = Window::new();
    w.app.browser.p.database.clear();
    w.frame(vec![]);
    assert!(w.find("sales").is_some());
    assert!(w.objects.is_empty(), "{:?}", w.objects);
}

#[test]
fn database_object_list_exposes_new_table_without_writing() {
    let mut w = Window::new();
    let frame = w.ctx.run(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1150., 730.))),
            ..Default::default()
        },
        |ctx| w.app.draw(ctx),
    );
    let pos = frame
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            epaint::Shape::Text(t) if t.galley.text().contains("新建表") => {
                Some(t.pos + t.galley.size() * 0.5)
            }
            _ => None,
        })
        .expect("missing create table action");
    w.frame(vec![Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        w.frame(vec![Event::PointerButton {
            pos,
            pressed,
            button: PointerButton::Primary,
            modifiers: Modifiers::NONE,
        }]);
    }
    assert_eq!(w.app.tabs.active().unwrap().0.database, "sales");
    assert_eq!(w.app.w.pending, 0);
}
#[test]
fn destructive_prompt_keeps_actions_right_aligned_on_small_windows() {
    let mut w = Window::new();
    w.app.delete = Some(0);
    for _ in 0..3 {
        w.frame(vec![]);
    }
    let frame = w.ctx.run(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1150., 730.))),
            ..Default::default()
        },
        |ctx| w.app.draw(ctx),
    );
    let xy = |s: &str| {
        frame
            .shapes
            .iter()
            .rev()
            .find_map(|shape| match &shape.shape {
                epaint::Shape::Text(t) if t.galley.text() == s => Some(t.pos),
                _ => None,
            })
            .unwrap()
    };
    let cancel = xy("取消");
    let delete = xy("删除连接");
    assert!(cancel.x > 575. && delete.x > cancel.x && (delete.y - cancel.y).abs() < 3.);
    assert_eq!(w.app.items.len(), 1);
}

#[test]
fn backdrop_keeps_connection_draft_and_escape_cancels_without_saving() {
    let mut w = Window::new();
    let draft = Profile {
        name: "draft".into(),
        ..Default::default()
    };
    w.app.form = Some(Form::new(draft, None));
    for _ in 0..3 {
        w.frame(vec![]);
    }
    let pos = pos2(20., 320.);
    w.frame(vec![Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        w.frame(vec![Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }]);
    }
    assert_eq!(w.app.form.as_ref().unwrap().p.name, "draft");
    w.frame(vec![Event::Key {
        key: Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }]);
    assert!(w.app.form.is_none());
    assert_eq!(w.app.items.len(), 1);
    assert_eq!(w.app.w.pending, 0);
}

#[test]
fn table_clipboard_preserves_source_when_pasting_on_an_unopened_database() {
    let mut w = Window::new();
    let t = w.app.browser.tables()[0].clone();
    let n = Node::Table("Server-A".into(), "sales".into(), t);
    w.app.action(Action::CopyTable(n), &w.ctx);
    w.app.action(
        Action::PasteTable(Node::Database("Server-A".into(), "archive".into())),
        &w.ctx,
    );
    let d = w.app.transfer.as_ref().unwrap();
    assert_eq!(d.source.database, "sales");
    assert_eq!(d.target.database, "archive");
    assert_eq!(d.items[0].to.name, "orders");
    assert_eq!(w.app.w.pending, 0);
}

#[test]
fn ctrl_copy_and_paste_on_another_connection_do_not_run_before_review() {
    let mut w = Window::new();
    let p = Profile {
        name: "Server-B".into(),
        host: "other.invalid".into(),
        ..Default::default()
    };
    w.app.items.push(p.clone());
    w.app.browser.sessions.insert(
        p.name.clone(),
        tree::Server {
            profile: p.clone(),
            databases: Some(vec!["sandbox".into()]),
            ..Default::default()
        },
    );
    w.app.browser.set_open(&Node::Server(p.name), true);
    w.frame(vec![]);
    w.click("orders", false);
    w.frame(vec![Event::Copy]);
    assert_eq!(w.app.browser.copied.as_ref().unwrap().text, "orders");
    w.click("sandbox", false);
    w.frame(vec![Event::Paste("different".into())]);
    assert!(w.app.transfer.is_none());
    w.frame(vec![Event::Paste("orders".into())]);
    let d = w.app.transfer.as_ref().unwrap();
    assert_eq!(d.target.name, "Server-B");
    assert_eq!(d.source.name, "Server-A");
    assert_eq!(d.items[0].to.schema, "sandbox");
    assert_eq!(w.app.w.pending, 0);
    w.app.transfer = None;
    w.app.browser.disconnect("Server-A");
    assert!(w.app.browser.copied.is_none());
}

#[test]
fn copy_to_same_database_suggests_new_name_without_changing_source() {
    let mut w = Window::new();
    w.click("orders", false);
    w.frame(vec![Event::Copy]);
    w.click("sales", false);
    w.frame(vec![Event::Paste("orders".into())]);
    assert_eq!(
        w.app.transfer.as_ref().unwrap().items[0].to.name,
        "orders_copy"
    );
    assert_eq!(w.app.w.pending, 0);
}

fn many_tables() -> Window {
    let mut w = Window::new();
    let tables = w
        .app
        .browser
        .sessions
        .get_mut("Server-A")
        .unwrap()
        .tables
        .get_mut("sales")
        .unwrap();
    for name in ["order_lines", "payments", "order_logs", "order_report"] {
        tables.push(
            Table {
                schema: "sales".into(),
                name: name.into(),
                view: name == "order_report",
            },
            String::new(),
        );
    }
    w.frame(vec![]);
    w.frame(vec![]);
    w
}
impl Window {
    fn modified(&mut self, name: &str, mods: Modifiers) {
        let pos = self.find(name).unwrap().center();
        self.frame(vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            self.frame(vec![Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: mods,
            }]);
        }
        self.frame(vec![]);
    }
}
#[test]
fn ctrl_shift_copy_in_tree_uses_visible_order_and_keeps_clipboard_when_target_changes() {
    let mut w = many_tables();
    w.click("order_logs", false);
    w.modified("orders", Modifiers::COMMAND);
    w.frame(vec![Event::Copy]);
    assert!(w.app.notice.contains("2 张表"), "{}", w.app.notice);
    w.modified("order_logs", Modifiers::SHIFT);
    w.modified("payments", Modifiers::COMMAND);
    w.frame(vec![Event::Copy]);
    w.click("archive", false);
    w.frame(vec![Event::Paste(
        "orders\r\norder_lines\r\norder_logs".into(),
    )]);
    assert!(w.app.transfer.is_some());
    assert_eq!(w.app.w.pending, 0);
}
#[test]
fn ctrl_a_copies_filtered_base_tables_only() {
    let mut w = many_tables();
    w.app.browser.filter = "order".into();
    w.frame(vec![]);
    w.frame(vec![]);
    w.click("orders", false);
    w.frame(vec![Event::Key {
        key: Key::A,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::COMMAND,
    }]);
    w.frame(vec![Event::Copy]);
    assert!(w.app.notice.contains("3 张表"), "{}", w.app.notice);
    assert_eq!(w.app.w.pending, 0);
}

#[test]
fn object_list_and_navigation_share_the_same_multi_selection() {
    let mut w = many_tables();
    w.click_object("orders", Modifiers::NONE);
    w.click_object("payments", Modifiers::COMMAND);
    w.modified("order_lines", Modifiers::COMMAND);
    w.frame(vec![Event::Copy]);
    assert_eq!(
        w.app.browser.copied.as_ref().unwrap().text,
        "orders\norder_lines\npayments"
    );
    w.modified("order_lines", Modifiers::COMMAND);
    w.frame(vec![Event::Copy]);
    assert_eq!(
        w.app.browser.copied.as_ref().unwrap().text,
        "orders\npayments"
    );
    assert!(w.app.tabs.is_empty());
    assert_eq!(w.app.w.pending, 0);
}

impl Window {
    fn object(&self, name: &str) -> Option<Rect> {
        self.objects
            .iter()
            .find(|(label, _)| label == name)
            .map(|(_, rect)| *rect)
    }
    fn click_object(&mut self, name: &str, mods: Modifiers) {
        let pos = self
            .object(name)
            .unwrap_or_else(|| panic!("missing {name}, {:?}", self.objects))
            .center();
        self.frame(vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            self.frame(vec![Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: mods,
            }]);
        }
        self.frame(vec![]);
    }
    fn press(&mut self, key: Key, modifiers: Modifiers) {
        for pressed in [true, false] {
            self.frame(vec![Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            }]);
        }
    }
}

#[test]
fn table_list_search_syncs_with_tree_counts_and_copy_selection() {
    let mut w = many_tables();
    w.click_object("payments", Modifiers::NONE);
    w.press(Key::F, Modifiers::COMMAND);
    w.frame(vec![Event::Text("OrDeR".into())]);
    w.frame(vec![]);
    assert_eq!(w.app.browser.filter, "OrDeR");
    assert!(w.app.browser.selected.is_none());
    assert!(w.find("payments").is_none() && w.object("payments").is_none());
    assert!(w.object("表  3/4").is_some() && w.object("视图  1/1").is_some());
    w.click_object("orders", Modifiers::NONE);
    w.press(Key::A, Modifiers::COMMAND);
    w.frame(vec![Event::Copy]);
    assert_eq!(
        w.app.browser.copied.as_ref().unwrap().text,
        "orders\norder_lines\norder_logs"
    );
    w.frame(vec![]);
    w.click_object("清除", Modifiers::NONE);
    assert!(w.app.browser.filter.is_empty());
    assert!(w.object("payments").is_some() && w.find("payments").is_some());
    assert_eq!(w.app.browser.copied.as_ref().unwrap().tables.len(), 3);
    assert_eq!(w.app.w.pending, 0);
}

#[test]
fn table_search_escape_restores_list_and_ctrl_f_skips_dialogs() {
    let mut w = many_tables();
    w.click_object("搜索表名或视图", Modifiers::NONE);
    w.frame(vec![Event::Text("absent".into())]);
    assert!(w.object("没有匹配的对象").is_some());
    w.press(Key::Escape, Modifiers::NONE);
    assert!(w.app.browser.filter.is_empty() && w.object("orders").is_some());
    w.app.form = Some(Form::new(Profile::default(), None));
    w.press(Key::F, Modifiers::COMMAND);
    w.frame(vec![Event::Text("secret".into())]);
    assert!(w.app.browser.filter.is_empty());
    assert_eq!(w.app.w.pending, 0);
}

#[test]
fn details_field_search_keeps_table_names_and_other_tables_independent() {
    let mut w = many_tables();
    let server = w.app.browser.sessions.get_mut("Server-A").unwrap();
    for t in server.tables["sales"].as_slice() {
        let cols = ["Name", "customer_id"].map(|name| Column {
            comment: (name == "customer_id").then(|| "客户编号".into()),
            name: name.into(),
            kind: "int".into(),
            editable: false,
            pk: false,
            nullable: true,
            base: true,
            managed: false,
        });
        server
            .columns
            .insert(("sales".into(), t.clone()), cols.to_vec());
    }
    w.click_object("orders", Modifiers::NONE);
    w.frame(vec![]);
    assert!(w.object("客户编号").is_some());
    w.click_object("搜索字段名", Modifiers::NONE);
    w.frame(vec![Event::Text("CUSTOMER".into())]);
    assert!(w.object("Name   int").is_none() && w.object("customer_id   int").is_some());
    assert!(w.app.browser.filter.is_empty());
    w.click_object("payments", Modifiers::NONE);
    w.frame(vec![]);
    assert!(w.object("Name   int").is_some());
    assert_eq!(w.app.w.pending, 0);
}

#[test]
fn single_table_inspection_loads_once_without_expanding_tree() {
    let mut w = many_tables();
    let profile = &mut w.app.browser.sessions.get_mut("Server-A").unwrap().profile;
    profile.host = "127.0.0.1".into();
    profile.port = 0;
    w.click_object("orders", Modifiers::NONE);
    w.frame(vec![]);
    let key = w.app.browser.selected.clone().unwrap();
    assert_eq!(w.app.w.pending, 0);
    w.time += 0.4;
    w.frame(vec![]);
    assert!(!w.app.browser.expanded(&key));
    assert!(w.object("加载字段").is_none());
    let id = w.app.browser.pending[&key];
    w.app.browser.receive(
        Response {
            id,
            ms: 1,
            result: Err("读取失败".into()),
        },
        &mut w.app.w,
        &w.ctx,
    );
    w.time += 1.;
    w.frame(vec![]);
    assert!(w.object("重新加载").is_some());
    assert!(!w.app.browser.pending.contains_key(&key));
}

#[test]
fn hidden_or_multi_selection_does_not_fetch_columns() {
    let mut w = many_tables();
    w.app.details = false;
    w.click_object("orders", Modifiers::NONE);
    w.time += 1.;
    w.frame(vec![]);
    assert_eq!(w.app.w.pending, 0);
    w.app.details = true;
    w.frame(vec![]);
    w.click_object("payments", Modifiers::COMMAND);
    w.time += 1.;
    w.frame(vec![]);
    assert_eq!(w.app.w.pending, 0);
}

#[test]
fn inspector_shares_tree_request_and_uses_its_result() {
    let mut w = many_tables();
    w.click_object("orders", Modifiers::NONE);
    let key = w.app.browser.selected.clone().unwrap();
    w.app.browser.pending.insert(key.clone(), 44);
    w.time += 1.;
    w.frame(vec![]);
    assert_eq!(w.app.w.pending, 0);
    assert!(w.object("正在读取字段…").is_some());
    let col = Column {
        name: "order_no".into(),
        kind: "varchar".into(),
        comment: Some("订单流水号".into()),
        pk: false,
        nullable: false,
        base: true,
        managed: false,
        editable: true,
    };
    w.app.browser.receive(
        Response {
            id: 44,
            ms: 1,
            result: Ok(Reply::Columns(vec![col])),
        },
        &mut w.app.w,
        &w.ctx,
    );
    w.frame(vec![]);
    assert!(w.object("order_no   varchar").is_some());
    assert!(w.object("订单流水号").is_some());
    assert!(!w.app.browser.expanded(&key));
    assert_eq!(w.app.w.pending, 0);
}

#[test]
fn pinned_objects_tab_switches_between_open_tables_and_keeps_list_state() {
    let mut w = many_tables();
    assert!(w.object("对象").is_some());
    w.app.browser.filter = "order".into();
    w.app.w.pending = 4; // Offline tabs.
    for i in [0, 1] {
        let t = w.app.browser.tables()[i].clone();
        w.app.action(Action::Open(t), &w.ctx);
    }
    w.frame(vec![]);
    w.frame(vec![]);
    assert!(w.object("对象").unwrap().left() < w.object("orders").unwrap().left());
    assert!(w.object("对象名称").is_none());
    w.click_object("对象", Modifiers::NONE);
    assert!(w.object("对象名称").is_some());
    assert_eq!(w.app.browser.filter, "order");
    w.press(Key::W, Modifiers::COMMAND);
    assert!(w.object("order_lines").is_some());
    w.click_object("orders", Modifiers::NONE);
    assert!(!w.app.objects);
    assert_eq!(w.app.tabs.active().unwrap().1.unwrap().name, "orders");
    w.click_object("order_lines", Modifiers::NONE);
    assert_eq!(w.app.tabs.active().unwrap().1.unwrap().name, "order_lines");
    w.press(Key::W, Modifiers::COMMAND);
    w.press(Key::W, Modifiers::COMMAND);
    w.frame(vec![]);
    assert!(w.app.tabs.is_empty());
    assert!(w.object("对象名称").is_some());
}

#[test]
fn object_list_has_a_comment_column() {
    let w = many_tables();
    assert!(w.object("注释").is_some());
    assert!(w.object("客户订单").is_some());
}

#[test]
fn object_tab_stays_pinned_with_overflow_and_shortcuts_cycle_through_it() {
    let mut w = Window::new();
    let first = w.object("对象").unwrap();
    for i in 0..24 {
        w.app
            .tabs
            .open_query(w.app.browser.p.clone(), format!("SELECT {i}"));
    }
    w.app.objects = false;
    for _ in 0..5 {
        w.frame(vec![]);
    }
    assert_eq!(w.object("对象").unwrap().left(), first.left());
    w.click_object("对象", Modifiers::NONE);
    assert!(w.object("对象名称").is_some());
    w.press(Key::F8, Modifiers::NONE);
    assert!(!w.app.objects);
    w.press(Key::Tab, Modifiers::COMMAND);
    assert!(w.app.objects);
    w.press(Key::Tab, Modifiers::COMMAND);
    assert!(!w.app.objects);
    w.press(Key::W, Modifiers::COMMAND);
    w.frame(vec![]);
    assert!(!w.app.tabs.is_empty());
}

#[test]
fn filtering_keeps_comments_paired_with_their_own_table() {
    let mut w = many_tables();
    w.app.browser.filter = "payments".into();
    w.frame(vec![]);
    assert!(w.object("客户订单").is_none());
    w.app.browser.filter = "orders".into();
    w.frame(vec![]);
    assert!(w.object("客户订单").is_some());
    assert_eq!(w.app.w.pending, 0);
}

#[test]
fn sqlite_opens_main_and_shows_tables_without_a_password_dialog() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("客户.db");
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch("CREATE TABLE customers(id INTEGER PRIMARY KEY, name TEXT);")
        .unwrap();
    let mut w = Window::new();
    w.app
        .action(Action::New(Engine::Sqlite, String::new()), &w.ctx);
    let mut form = w.app.form.take().unwrap();
    form.p.host = path.display().to_string();
    let p = form.resolved(&w.app.items).unwrap();
    assert_eq!(p.name, "客户.db");
    w.app.items.push(p);
    w.app
        .action(Action::OpenSaved(w.app.items.len() - 1), &w.ctx);
    for _ in 0..150 {
        w.frame(vec![]);
        if w.app.w.pending == 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(w.app.form.is_none());
    assert!(w.object("customers").is_some());
    assert!(w.object("＋ 新建表").is_some());
}

#[test]
fn query_shortcut_uses_selected_object_without_running_it() {
    let mut w = many_tables();
    w.click_object("orders", Modifiers::NONE);
    w.press(Key::Q, Modifiers::COMMAND);
    assert!(
        w.object("SELECT * FROM `sales`.`orders`;").is_some(),
        "{:?}",
        w.objects
    );
    assert_eq!(w.app.tabs.active().unwrap().0.database, "sales");
    assert_eq!(w.app.w.pending, 0);
    // Focus has moved to the editor. Another new query should start empty.
    w.press(Key::Q, Modifiers::COMMAND);
    assert!(w.object("在此输入 SQL，按 Ctrl+R 运行").is_some());
}

#[test]
fn query_shortcut_in_tree_uses_focused_table_over_old_query_tab() {
    let mut w = many_tables();
    w.app.tabs.open_query(
        Profile {
            name: "Server-B".into(),
            database: "archive".into(),
            ..Default::default()
        },
        "SELECT 1".into(),
    );
    w.app.objects = false;
    w.frame(vec![]);
    w.click("payments", false);
    w.press(Key::Q, Modifiers::COMMAND);
    assert_eq!(w.app.tabs.active().unwrap().0.name, "Server-A");
    assert!(w.object("SELECT * FROM `sales`.`payments`;").is_some());
    assert_eq!(w.app.w.pending, 0);
}

#[test]
fn query_shortcut_quotes_selected_sql_server_view_like_context_menu() {
    let mut w = many_tables();
    let profile = &mut w.app.browser.sessions.get_mut("Server-A").unwrap().profile;
    profile.engine = Engine::SqlServer;
    w.app.browser.p.engine = Engine::SqlServer;
    w.click("视图", true);
    w.click("sales.order_report", false);
    w.press(Key::Q, Modifiers::COMMAND);
    assert!(w.object("SELECT * FROM [sales].[order_report];").is_some());
    assert_eq!(w.app.w.pending, 0);
}

#[test]
fn query_shortcut_after_keyboard_tab_switch_uses_active_table() {
    let mut w = many_tables();
    w.app.w.pending = 4; // Offline tab.
    let t = w.app.browser.tables()[0].clone();
    w.app.action(Action::Open(t), &w.ctx);
    w.frame(vec![]);
    w.press(Key::F8, Modifiers::NONE);
    w.click_object("payments", Modifiers::NONE);
    w.press(Key::Tab, Modifiers::COMMAND);
    assert!(!w.app.objects);
    w.press(Key::Q, Modifiers::COMMAND);
    assert!(w.object("SELECT * FROM `sales`.`orders`;").is_some());
}

impl Window {
    fn click_painted(&mut self, label: &str, button: PointerButton) {
        self.frame(vec![]);
        let pos = self
            .draw(vec![])
            .shapes
            .into_iter()
            .rev()
            .find_map(|s| match s.shape {
                epaint::Shape::Text(t) if t.galley.text() == label => {
                    Some(t.pos + t.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing {label}"));
        self.click_at(pos, button);
    }

    fn click_at(&mut self, pos: Pos2, button: PointerButton) {
        self.frame(vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            self.frame(vec![Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers: Modifiers::NONE,
            }]);
        }
        self.frame(vec![]);
    }

    fn assert_locked_engine(&mut self, e: Engine, mode: &str) {
        // The details pane behind the modal also renders a database type.
        self.app.details = false;
        self.frame(vec![]);
        let f = self.app.form.as_ref().expect("connection dialog");
        assert_eq!(f.p.engine, e);
        assert!(self.object(&format!("{mode} {} 连接", engine(e))).is_some());
        for other in Engine::ALL {
            assert!(
                self.object(engine(other)).is_none(),
                "unexpected type button {other:?}"
            );
        }
        assert_eq!(self.object("SSH 隧道").is_some(), e != Engine::Sqlite);
        assert_eq!(
            self.object("SQLite 数据库文件").is_some(),
            e == Engine::Sqlite
        );
        assert_eq!(self.app.w.pending, 0);
    }
}

#[test]
fn new_connection_toolbar_locks_type_until_cancel() {
    let mut w = Window::new();
    for e in Engine::ALL {
        w.click_painted("新建连接", PointerButton::Primary);
        w.click_painted(engine(e), PointerButton::Primary);
        w.assert_locked_engine(e, "新建");
        assert_eq!(w.app.form.as_ref().unwrap().p.port, e.port());
        w.click_painted("取消", PointerButton::Primary);
        assert!(w.app.form.is_none());
        assert_eq!(w.app.items.len(), 1);
    }
}

#[test]
fn new_connection_from_navigation_and_empty_query_asks_for_type_first() {
    let mut w = Window::new();
    w.click_painted("＋", PointerButton::Primary);
    assert!(w.app.form.is_none());
    w.click_painted("PostgreSQL", PointerButton::Primary);
    w.assert_locked_engine(Engine::PostgreSql, "新建");
    w.press(Key::Escape, Modifiers::NONE);
    w.app.browser = Browser::default();
    w.press(Key::Q, Modifiers::COMMAND);
    assert!(w.app.form.is_none());
    w.click_painted("SQL Server", PointerButton::Primary);
    w.assert_locked_engine(Engine::SqlServer, "新建");
}

#[test]
fn new_connection_group_menu_retains_group_when_selecting_type() {
    let mut w = Window::new();
    w.app.groups.assign("Server-A", "Team");
    w.click_painted("Team  (1)", PointerButton::Secondary);
    w.click_painted("新建连接", PointerButton::Primary);
    assert!(w.app.form.is_none());
    w.click_painted("SQLite", PointerButton::Primary);
    w.assert_locked_engine(Engine::Sqlite, "新建");
    assert_eq!(w.app.form.as_ref().unwrap().group, "Team");
}

#[test]
fn new_connection_file_menu_locks_type() {
    let mut w = Window::new();
    w.click_painted("文件", PointerButton::Primary);
    w.click_painted("新建连接", PointerButton::Primary);
    w.click_painted("MariaDB", PointerButton::Primary);
    w.assert_locked_engine(Engine::MariaDb, "新建");
    w.press(Key::Escape, Modifiers::NONE);
    assert!(w.app.form.is_none());
}

#[test]
fn edit_connection_locks_type_and_preserves_custom_settings() {
    for e in Engine::ALL {
        let mut w = Window::new();
        let p = &mut w.app.items[0];
        p.engine = e;
        p.port = if e == Engine::Sqlite { 0 } else { 15433 };
        w.app.groups.assign("Server-A", "Team");
        w.frame(vec![]);
        let pos = w.find("Server-A").unwrap().center();
        w.click_at(pos, PointerButton::Secondary);
        w.click_painted("编辑连接", PointerButton::Primary);
        w.assert_locked_engine(e, "编辑");
        let f = w.app.form.as_ref().unwrap();
        assert_eq!(f.original, Some(0));
        assert_eq!(f.group, "Team");
        assert_eq!(f.p.port, w.app.items[0].port);
        if e != Engine::Sqlite {
            w.click_painted("SSH 隧道", PointerButton::Primary);
            assert!(w.app.form.as_ref().unwrap().ssh_tab);
            w.click_painted("常规", PointerButton::Primary);
            w.assert_locked_engine(e, "编辑");
        }
        w.press(Key::Escape, Modifiers::NONE);
        assert!(w.app.form.is_none());
        assert_eq!(w.app.items[0].engine, e);
    }
}

#[test]
fn edit_connection_rejects_engine_changes_but_allows_other_fields() {
    let original = Profile::default();
    let mut f = Form::new(original.clone(), Some(0));
    f.p.host = "example.invalid".into();
    f.p.port = 3310;
    f.p.user = "dev".into();
    let items = [original];
    let edited = f.resolved(&items).unwrap();
    assert_eq!(edited.port, 3310);
    assert_eq!(edited.host, "example.invalid");
    assert_eq!(edited.user, "dev");
    f.p.engine = Engine::MariaDb;
    assert!(f.resolved(&items).is_err());
}

#[test]
fn copy_connection_opens_independent_draft_and_skips_credentials() {
    let mut w = Window::new();
    let p = &mut w.app.items[0];
    p.port = 15433;
    p.user = "dev".into();
    p.insecure = true;
    p.ssh.enabled = true;
    p.ssh.host = "gateway.invalid".into();
    p.ssh.fingerprint = "test-pin".into();
    p.password = "test-only".into();
    p.ssh_secret = "test-only-ssh".into();
    w.app.groups.assign("Server-A", "Team");
    w.app.items.push(Profile {
        name: "Server-A - 副本".into(),
        ..Default::default()
    });
    w.frame(vec![]);
    let pos = w.find("Server-A").unwrap().center();
    w.click_at(pos, PointerButton::Secondary);
    w.click_painted("复制连接", PointerButton::Primary);
    w.assert_locked_engine(Engine::MySql, "新建");
    let f = w.app.form.as_mut().unwrap();
    assert!(f.original.is_none() && !f.remember && !f.has_saved);
    assert_eq!(f.group, "Team");
    assert_eq!(f.p.name, "Server-A - 副本 2");
    let mut expected = w.app.items[0].clone();
    expected.name = f.p.name.clone();
    expected.clear_secrets();
    assert!(f.p == expected);
    f.p.host = "other.invalid".into();
    w.press(Key::Escape, Modifiers::NONE);
    assert!(w.app.form.is_none());
    assert_eq!(w.app.items.len(), 2);
    assert_eq!(w.app.items[0].host, "localhost");
    assert!(!w.app.items[0].password.is_empty());
    assert_eq!(w.app.w.pending, 0);
}

#[test]
fn stale_connection_window_cannot_replace_restored_profiles() {
    #[cfg(windows)]
    let _guard = vault::TEST_STORE.lock().unwrap();
    let mut w = App::new();
    let restored = Profile {
        name: "restored".into(),
        ..Default::default()
    };
    save(std::slice::from_ref(&restored)).unwrap();
    let f = Form::new(
        Profile {
            name: format!("synthetic-{:?}", std::time::SystemTime::now()),
            ..Default::default()
        },
        None,
    );
    assert!(f.commit(&mut w.items, &mut w.groups).is_err());
    assert!(w.items.is_empty());
    assert!(load().unwrap() == [restored]);
}

#[test]
fn stale_connection_window_cannot_replace_new_groups() {
    let mut w = Window::new();
    save(&w.app.items).unwrap();
    let mut groups = Groups::default();
    groups.assign("Server-A", "updated");
    groups.write().unwrap();
    w.app.action(Action::Move(0, "other".into()), &w.ctx);
    assert!(w.app.browser.error.is_some());
    assert!(Groups::load().unwrap() == groups);
}

#[test]
fn empty_connection_list_can_reload_restored_files_without_restart() {
    let mut w = Window::new();
    w.app = App::new();
    save(&[Profile {
        name: "restored".into(),
        ..Default::default()
    }])
    .unwrap();
    let mut groups = Groups::default();
    groups.assign("restored", "Team");
    groups.write().unwrap();
    w.click_painted("重新加载连接", PointerButton::Primary);
    assert_eq!(w.app.items.len(), 1);
    assert!(w.find("restored").is_some());
    assert_eq!(w.app.groups.group("restored"), "Team");
    assert_eq!(w.app.w.pending, 0);
}

#[test]
fn copy_connection_saves_as_a_separate_profile_across_restarts() {
    #[cfg(windows)]
    let _guard = vault::TEST_STORE.lock().unwrap();
    let mut app = App::new();
    let original = Profile {
        name: format!("copy-test-{:?}", std::time::SystemTime::now()),
        password: "session-only".into(),
        ..Default::default()
    };
    app.items.push(original.clone());
    app.groups.assign(&original.name, "Team");
    save(&app.items).unwrap();
    app.groups.write().unwrap();
    let mut f = Form::duplicate(&app.items, 0, &app.groups);
    f.p.port = 3307;
    f.commit(&mut app.items, &mut app.groups).unwrap();
    let reopened = App::new();
    assert_eq!(reopened.items.len(), 2);
    assert_eq!(reopened.items[0].name, original.name);
    assert_eq!(reopened.items[0].port, original.port);
    assert_eq!(reopened.items[1].port, 3307);
    assert_eq!(reopened.groups.group(&f.p.name), "Team");
    assert!(reopened.items.iter().all(|p| p.password.is_empty()));
}
