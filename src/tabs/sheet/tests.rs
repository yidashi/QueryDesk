use super::*;
use crate::model::Grid;
struct Sheet {
    ctx: Context,
    worker: Worker,
    tab: Tab,
    labels: Vec<(String, Pos2)>,
}
impl Sheet {
    fn new() -> Self {
        let rows = [
            ["11", "keep first", "100"],
            ["12", "hidden", "200"],
            ["13", "keep last", "300"],
        ]
        .into_iter()
        .map(|r| {
            r.into_iter()
                .map(|s| Cell {
                    value: Some(s.into()),
                    ..Default::default()
                })
                .collect()
        })
        .collect();
        let grid = Grid {
            headers: vec!["id".into(), "label".into(), "total".into()],
            rows,
            ..Default::default()
        };
        let mut tab = Tab {
            grid: Some(grid.into()),
            filter: Some("keep".into()),
            ..Default::default()
        };
        tab.filter_rows();
        let mut s = Self {
            ctx: Default::default(),
            worker: Default::default(),
            tab,
            labels: vec![],
        };
        s.frame(vec![], Modifiers::NONE);
        s.frame(vec![], Modifiers::NONE);
        s
    }
    fn frame(&mut self, events: Vec<Event>, modifiers: Modifiers) -> Option<String> {
        let frame = self.ctx.run(
            RawInput {
                events,
                modifiers,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(920., 610.))),
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    self.tab
                        .sheet(ui, &mut self.worker, self.tab.dialog.is_none(), false)
                });
                self.tab.dialog_ui(ctx, &mut self.worker);
            },
        );
        self.labels = frame
            .shapes
            .into_iter()
            .filter_map(|s| match s.shape {
                epaint::Shape::Text(t) => {
                    Some((t.galley.text().into(), t.pos + t.galley.size() * 0.5))
                }
                _ => None,
            })
            .collect();
        frame.platform_output.commands.into_iter().find_map(|c| {
            if let OutputCommand::CopyText(s) = c {
                Some(s)
            } else {
                None
            }
        })
    }
    fn point(&self, text: &str) -> Pos2 {
        self.labels
            .iter()
            .find(|(t, _)| t == text)
            .unwrap_or_else(|| panic!("missing {text}, {:?}", self.labels))
            .1
    }
    fn drag(&mut self, from: Pos2, to: Pos2, modifiers: Modifiers) {
        self.frame(vec![Event::PointerMoved(from)], modifiers);
        for (pressed, pos) in [(true, from), (false, to)] {
            self.frame(
                vec![Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers,
                }],
                modifiers,
            );
            if pressed && from != to {
                self.frame(vec![Event::PointerMoved(to)], modifiers);
            }
        }
        self.frame(vec![], Modifiers::NONE);
    }
    fn click(&mut self, label: &str, mods: Modifiers) {
        let p = self.point(label);
        self.drag(p, p, mods);
    }
    fn key(&mut self, key: Key, modifiers: Modifiers) -> Option<String> {
        let event = |pressed| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        };
        self.frame(vec![event(true), event(false)], modifiers)
    }
    fn copy(&mut self) -> String {
        self.frame(vec![Event::Copy], Modifiers::COMMAND)
            .unwrap_or_default()
    }
}

#[test]
fn reverse_drag_skips_hidden_rows_and_copies_headers() {
    let mut s = Sheet::new();
    s.drag(s.point("keep last"), s.point("11"), Modifiers::NONE);
    assert_eq!(s.copy(), "11\tkeep first\r\n13\tkeep last");
    assert_eq!(
        s.key(Key::C, Modifiers::COMMAND | Modifiers::SHIFT)
            .unwrap(),
        "id\tlabel\r\n11\tkeep first\r\n13\tkeep last"
    );
    assert_eq!(s.worker.pending, 0);
}
#[test]
fn row_gutter_shift_click_and_keys_select_only_visible_values() {
    let mut s = Sheet::new();
    s.click("1", Modifiers::NONE);
    assert_eq!(s.copy(), "11\tkeep first\t100");
    s.click("keep first", Modifiers::NONE);
    s.click("300", Modifiers::SHIFT);
    assert_eq!(s.copy(), "keep first\t100\r\nkeep last\t300");
    s.key(Key::ArrowLeft, Modifiers::NONE);
    assert_eq!(s.copy(), "keep last");
    s.key(Key::ArrowUp, Modifiers::SHIFT);
    assert_eq!(s.copy(), "keep first\r\nkeep last");
    s.key(Key::A, Modifiers::COMMAND);
    assert_eq!(s.copy(), "11\tkeep first\t100\r\n13\tkeep last\t300");
    s.key(Key::Escape, Modifiers::NONE);
    assert!(s.tab.selected.is_none());
    assert_eq!(s.worker.pending, 0);
}
#[test]
fn divider_drag_changes_only_the_intended_width_without_querying() {
    let mut s = Sheet::new();
    let original = s.point("label");
    let edge = pos2(8. + NUM + CW, original.y);
    s.drag(edge, edge + vec2(88., 0.), Modifiers::NONE);
    assert!((s.point("label").x - original.x - 88.).abs() < 2.);
    assert_eq!(s.worker.pending, 0);
}
#[test]
fn details_respects_local_filter_and_never_submits_a_job() {
    let mut s = Sheet::new();
    s.click("keep first", Modifiers::NONE);
    s.click("记录详情", Modifiers::NONE);
    assert!(s.tab.dialog.is_some());
    for _ in 0..3 {
        s.frame(vec![], Modifiers::NONE);
    }
    s.click("下一条", Modifiers::NONE);
    assert!(matches!(
        s.tab.dialog,
        Some(Dialog::Details { index: 1, .. })
    ));
    assert_eq!(s.tab.selected.unwrap().0, 2);
    s.click("关闭详情", Modifiers::NONE);
    assert!(s.tab.dialog.is_none());
    assert_eq!(s.worker.pending, 0);
}

#[test]
fn escaped_cells_copy_as_tsv_but_single_cell_is_verbatim() {
    let mut s = Sheet::new();
    let grid = std::sync::Arc::make_mut(s.tab.grid.as_mut().unwrap());
    grid.rows[0][0] = Cell::default();
    grid.rows[0][1].value = Some("a\t\"b\"\nc".into());
    grid.rows[0][2].value = Some(String::new());
    s.click("1", Modifiers::NONE);
    assert_eq!(s.copy(), "NULL\t\"a\t\"\"b\"\"\nc\"\t");
    s.key(Key::ArrowLeft, Modifiers::NONE);
    assert_eq!(s.copy(), "a\t\"b\"\nc");
}

#[test]
fn multi_row_selection_is_not_a_delete_target_and_filter_change_clears_anchor() {
    let mut s = Sheet::new();
    s.click("11", Modifiers::NONE);
    s.key(Key::ArrowDown, Modifiers::SHIFT);
    assert!(s.tab.single_row().is_none());
    s.tab.filter = None;
    s.tab.filter_rows();
    assert!(s.tab.selected.is_none() && s.tab.view.anchor.is_none());
}

#[test]
fn dragging_divider_on_base_table_does_not_sort() {
    let mut s = Sheet::new();
    s.tab.table = Some(Table {
        schema: "shop".into(),
        name: "products".into(),
        view: false,
    });
    s.frame(vec![], Modifiers::NONE);
    let edge = pos2(8. + NUM + CW, s.point("label").y);
    s.drag(edge, edge + vec2(36., 0.), Modifiers::NONE);
    assert_eq!(s.worker.pending, 0);
    assert!(s.tab.browse.sort.is_none());
    assert_eq!(s.tab.view.widths.get(&(0, 0)), Some(&(CW + 36.)));
}

#[test]
fn detail_rows_keep_height_and_search_does_not_change_underlying_selection() {
    let mut s = Sheet::new();
    s.click("11", Modifiers::NONE);
    s.click("记录详情", Modifiers::NONE);
    for _ in 0..3 {
        s.frame(vec![], Modifiers::NONE);
    }
    let buttons: Vec<_> = s
        .labels
        .iter()
        .filter(|(text, _)| text == "复制")
        .map(|(_, p)| p.y)
        .collect();
    assert_eq!(buttons.len(), 3);
    assert!(
        buttons.windows(2).all(|p| (p[1] - p[0] - 50.).abs() < 1.),
        "{buttons:?}"
    );
    if let Some(Dialog::Details { search, .. }) = &mut s.tab.dialog {
        *search = "LAB".into();
    }
    s.frame(vec![], Modifiers::NONE);
    assert_eq!(s.labels.iter().filter(|(t, _)| t == "复制").count(), 1);
    assert_eq!(s.tab.selected, Some((0, 0)));
    assert_eq!(s.worker.pending, 0);
}
#[test]
fn editor_divider_drag_only_resizes_the_current_query() {
    let mut s = Sheet::new();
    s.tab.filter = None;
    s.tab.sql = "SELECT * FROM orders".into();
    let mut hist = history::History::default();
    let mut frame = |events: Vec<Event>| {
        let out = s.ctx.run(
            RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(920., 610.))),
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    s.tab
                        .content(ui, &mut s.worker, true, Default::default(), &mut hist)
                });
            },
        );
        out.shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                epaint::Shape::Text(t) if t.galley.text() == "结果" => Some(t.pos.y),
                _ => None,
            })
            .unwrap()
    };
    frame(vec![]);
    let before = frame(vec![]);
    let from = pos2(460., before - 12.);
    let to = from + vec2(0., 52.);
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    frame(vec![Event::PointerMoved(from)]);
    frame(vec![button(from, true)]);
    frame(vec![Event::PointerMoved(to)]);
    frame(vec![button(to, false)]);
    let after = frame(vec![]);
    assert!((after - before - 52.).abs() < 3., "{before} -> {after}");
    assert!(!s.tab.dirty && s.worker.pending == 0);
}

#[test]
fn keyboard_reveals_far_corner_and_keeps_row_number_visible() {
    let mut s = Sheet::new();
    let g = std::sync::Arc::make_mut(s.tab.grid.as_mut().unwrap());
    g.headers = (0..25).map(|c| format!("c{c}")).collect();
    g.rows = (0..80)
        .map(|r| {
            (0..25)
                .map(|c| Cell {
                    value: Some(format!("r{r}:{c}")),
                    ..Default::default()
                })
                .collect()
        })
        .collect();
    s.tab.filter = None;
    s.tab.filter_rows();
    for _ in 0..3 {
        s.frame(vec![], Modifiers::NONE);
    }
    s.click("r0:0", Modifiers::NONE);
    s.key(Key::End, Modifiers::COMMAND);
    for _ in 0..3 {
        s.frame(vec![], Modifiers::NONE);
    }
    assert_eq!(s.copy(), "r79:24");
    assert!(s.point("r79:24").y < 610. && s.point("80").x < NUM);
    s.key(Key::Home, Modifiers::COMMAND);
    s.frame(vec![], Modifiers::NONE);
    assert_eq!(s.copy(), "r0:0");
    assert!(s.point("r0:0").x < 200.);
}
#[test]
fn typing_in_find_does_not_move_grid_selection_or_copy_old_grid_value() {
    let mut s = Sheet::new();
    s.click("11", Modifiers::NONE);
    s.click("keep", Modifiers::NONE);
    s.key(Key::ArrowDown, Modifiers::NONE);
    s.key(Key::A, Modifiers::COMMAND);
    assert_eq!(s.copy(), "keep");
    assert_eq!(s.tab.selected, Some((0, 0)));
}
#[test]
fn rapid_clicks_across_cells_do_not_open_dialog_and_double_click_still_works() {
    let mut s = Sheet::new();
    s.click("11", Modifiers::NONE);
    s.click("keep last", Modifiers::NONE);
    assert!(s.tab.dialog.is_none());
    for _ in 0..38 {
        s.frame(vec![], Modifiers::NONE);
    }
    s.click("100", Modifiers::NONE);
    s.click("100", Modifiers::NONE);
    assert!(matches!(
        s.tab.dialog,
        Some(Dialog::Cell { i: 0, j: 2, .. })
    ));
    assert_eq!(s.worker.pending, 0);
}

fn wide_sheet() -> Sheet {
    let mut s = Sheet::new();
    s.ctx.set_pixels_per_point(1.75);
    s.ctx.style_mut(|style| style.animation_time = 0.001);
    let grid = std::sync::Arc::make_mut(s.tab.grid.as_mut().unwrap());
    grid.headers = (0..20).map(|j| format!("field_{j}")).collect();
    grid.rows = (0..200)
        .map(|i| {
            (0..20)
                .map(|j| Cell {
                    value: Some(format!("row{i}_{j}")),
                    ..Default::default()
                })
                .collect()
        })
        .collect();
    s.tab.filter = None;
    s.tab.filter_rows();
    for _ in 0..4 {
        s.wide_frame(vec![]);
    }
    s
}

impl Sheet {
    fn wide_frame(&mut self, events: Vec<Event>) -> FullOutput {
        self.ctx.run(
            RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1546., 940.))),
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default()
                    .show(ctx, |ui| self.tab.sheet(ui, &mut self.worker, true, false));
            },
        )
    }
}

#[test]
fn wide_sheet_batches_visible_cells() {
    let mut s = wide_sheet();
    let out = s.wide_frame(vec![]);
    let labels = out
        .shapes
        .iter()
        .filter(
            |shape| matches!(&shape.shape, Shape::Text(t) if t.galley.text().starts_with("row")),
        )
        .count();
    assert!(labels > 300, "visible cells: {labels}");
    let meshes = s.ctx.tessellate(out.shapes, out.pixels_per_point);
    assert!(
        meshes.len() < 32,
        "{} meshes for {labels} visible cells",
        meshes.len()
    );
}

fn label_pos(out: &FullOutput, label: &str) -> Pos2 {
    out.shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            Shape::Text(t) if t.galley.text() == label => Some(t.pos),
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing label {label}"))
}

fn button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

#[test]
fn horizontal_thumb_moves_header_and_cells_in_the_same_frame() {
    let mut s = wide_sheet();
    s.tab.table = Some(Table {
        schema: "shop".into(),
        name: "products".into(),
        view: false,
    });
    s.wide_frame(vec![]);
    let out = s.wide_frame(vec![]);
    let track = out
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            Shape::Rect(r)
                if r.rect.width() > 1400. && r.rect.height() < 16. && r.rect.bottom() > 860. =>
            {
                Some(r.rect)
            }
            _ => None,
        })
        .expect("horizontal scrollbar");
    let start = track.left_center() + vec2(100., 0.);
    let x = |out: &FullOutput, label: &str| label_pos(out, label).x;
    s.wide_frame(vec![Event::PointerMoved(start)]);
    let before = s.wide_frame(vec![button(start, true)]);
    let mut to = start;
    for dx in [20., 60., 30.] {
        to = start + vec2(dx, 0.);
        let moved = s.wide_frame(vec![Event::PointerMoved(to)]);
        let expected = dx * (NUM + 20. * CW) / track.width();
        for label in ["field_2", "row0_2"] {
            let delta = x(&before, label) - x(&moved, label);
            assert!(
                (delta - expected).abs() < 1.,
                "{label}: expected {expected}, got {delta}"
            );
        }
        assert_eq!(x(&before, "1"), x(&moved, "1"));
    }
    s.wide_frame(vec![button(to, false)]);
    assert_eq!(s.tab.selected, None);
    assert_eq!(s.worker.pending, 0);
}

#[test]
fn vertical_drag_and_wheel_move_cells_and_row_numbers_together() {
    let mut s = wide_sheet();
    let out = s.wide_frame(vec![]);
    let track = out
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            Shape::Rect(r)
                if r.rect.height() > 800. && r.rect.width() < 16. && r.rect.right() > 1510. =>
            {
                Some(r.rect)
            }
            _ => None,
        })
        .expect("vertical scrollbar");
    let start = track.center_top() + vec2(0., 50.);
    let y = |out: &FullOutput, label: &str| label_pos(out, label).y;
    s.wide_frame(vec![Event::PointerMoved(start)]);
    let before = s.wide_frame(vec![button(start, true)]);
    let to = start + vec2(0., 25.);
    let moved = s.wide_frame(vec![Event::PointerMoved(to)]);
    let expected = 25. * 201. * RH / track.height();
    for label in ["row15_2", "16"] {
        let delta = y(&before, label) - y(&moved, label);
        assert!(
            (delta - expected).abs() < 1.,
            "{label}: expected {expected}, got {delta}"
        );
    }
    assert_eq!(y(&before, "field_2"), y(&moved, "field_2"));
    s.wide_frame(vec![button(to, false)]);
    let wheel = s.wide_frame(vec![
        Event::PointerMoved(pos2(300., 300.)),
        Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: vec2(0., -36.),
            modifiers: Modifiers::NONE,
        },
    ]);
    assert!(y(&wheel, "row15_2") < y(&moved, "row15_2"));
    assert_eq!(y(&wheel, "row15_2"), y(&wheel, "16"));
    assert_eq!(y(&wheel, "field_2"), y(&moved, "field_2"));
    assert_eq!(s.tab.selected, None);
    assert_eq!(s.worker.pending, 0);
}

#[test]
fn long_value_stays_inside_its_column_but_copies_in_full() {
    let mut s = Sheet::new();
    let full = "keep ".to_owned() + &"very long ".repeat(80);
    let g = std::sync::Arc::make_mut(s.tab.grid.as_mut().unwrap());
    g.rows[0][1].value = Some(full.clone());
    s.tab.view.widths.insert((0, 1), 74.);
    s.tab.filter_rows();
    let frame = s.wide_frame(vec![]);
    let text = frame
        .shapes
        .iter()
        .find_map(|item| match &item.shape {
            Shape::Text(t) if t.galley.text().starts_with("keep very") => Some(t),
            _ => None,
        })
        .unwrap();
    assert!(text.galley.elided && text.galley.size().x <= 74. - 14.);
    s.tab.pick((0, 1), false);
    assert_eq!(s.copy(), full);
}

fn sql_sheet() -> Sheet {
    let mut s = Sheet::new();
    s.tab.table = Some(Table {
        schema: "sales".into(),
        name: "orders".into(),
        view: false,
    });
    s.tab.columns = ["id", "label", "total"]
        .into_iter()
        .map(|name| crate::model::Column {
            name: name.into(),
            kind: if name == "label" { "varchar" } else { "int" }.into(),
            pk: name == "id",
            base: true,
            editable: false,
            managed: false,
            nullable: false,
            comment: None,
        })
        .collect();
    s.frame(vec![], Modifiers::NONE);
    s
}

impl Sheet {
    fn copy_menu(&mut self, target: &str, menu: &str) -> Option<String> {
        let pos = self.point(target);
        self.frame(vec![Event::PointerMoved(pos)], Modifiers::NONE);
        for pressed in [true, false] {
            self.frame(
                vec![Event::PointerButton {
                    pos,
                    button: PointerButton::Secondary,
                    pressed,
                    modifiers: Modifiers::NONE,
                }],
                Modifiers::NONE,
            );
        }
        self.frame(vec![], Modifiers::NONE);
        let pos = self.point(menu);
        self.frame(vec![Event::PointerMoved(pos)], Modifiers::NONE);
        let mut copied = None;
        for pressed in [true, false] {
            copied = self
                .frame(
                    vec![Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    }],
                    Modifiers::NONE,
                )
                .or(copied);
        }
        self.frame(vec![], Modifiers::NONE);
        assert_eq!(self.worker.pending, 0);
        copied
    }
}

#[test]
fn copy_sql_from_row_number_and_cell_uses_filtered_source_row() {
    let mut s = sql_sheet();
    s.click("3", Modifiers::NONE);
    for (target, menu, sql) in [
        (
            "3",
            "复制为 INSERT",
            "INSERT INTO `sales`.`orders` (`id`, `label`, `total`) VALUES (13, 'keep last', 300);",
        ),
        (
            "keep first",
            "复制为 UPDATE",
            "UPDATE `sales`.`orders` SET `label` = 'keep first', `total` = 100 WHERE `id` = 11;",
        ),
    ] {
        assert_eq!(s.copy_menu(target, menu).as_deref(), Some(sql));
    }
}

#[test]
fn copy_sql_shift_selected_rows_keeps_selection_on_gutter_right_click() {
    let mut s = sql_sheet();
    s.click("3", Modifiers::NONE);
    s.click("1", Modifiers::SHIFT);
    assert_eq!(
        s.copy_menu("3", "复制为 INSERT（2 行）").unwrap(),
        concat!(
            "INSERT INTO `sales`.`orders` (`id`, `label`, `total`) VALUES (11, 'keep first', 100);\r\n",
            "INSERT INTO `sales`.`orders` (`id`, `label`, `total`) VALUES (13, 'keep last', 300);"
        )
    );
    assert_eq!(s.tab.single_row(), None);
}

#[test]
fn copy_sql_reverse_drag_uses_full_rows_and_individual_keys() {
    let mut s = sql_sheet();
    s.drag(s.point("keep last"), s.point("keep first"), Modifiers::NONE);
    assert_eq!(
        s.copy_menu("keep first", "复制为 UPDATE（2 行）").unwrap(),
        concat!(
            "UPDATE `sales`.`orders` SET `label` = 'keep first', `total` = 100 WHERE `id` = 11;\r\n",
            "UPDATE `sales`.`orders` SET `label` = 'keep last', `total` = 300 WHERE `id` = 13;"
        )
    );
}

#[test]
fn copy_sql_select_all_rejects_incomplete_batch_without_copying() {
    let mut s = sql_sheet();
    std::sync::Arc::make_mut(s.tab.grid.as_mut().unwrap()).rows[2][1].truncated = true;
    s.click("11", Modifiers::NONE);
    s.key(Key::A, Modifiers::COMMAND);
    assert_eq!(s.copy_menu("11", "复制为 INSERT（2 行）"), None);
    assert!(s.tab.error.contains("第 3 行") && s.tab.error.contains("截断"));
}

#[test]
fn copy_sql_command_click_toggles_nonadjacent_rows_in_display_order() {
    let mut s = sql_sheet();
    s.tab.filter = None;
    s.tab.filter_rows();
    s.frame(vec![], Modifiers::NONE);
    s.click("3", Modifiers::NONE);
    s.click("1", Modifiers::COMMAND);
    assert_eq!(s.copy(), "11\tkeep first\t100\r\n13\tkeep last\t300");
    assert!(s.tab.single_row().is_none());
    let sql = s.copy_menu("keep last", "复制为 UPDATE（2 行）").unwrap();
    assert_eq!(sql.lines().count(), 2);
    assert!(sql.lines().next().unwrap().ends_with("WHERE `id` = 11;"));
    assert!(sql.ends_with("WHERE `id` = 13;"));
    s.click("1", Modifiers::COMMAND);
    assert_eq!(s.tab.single_row(), Some(2));
    assert_eq!(s.copy(), "13\tkeep last\t300");
    s.click("3", Modifiers::COMMAND);
    assert!(s.tab.selected.is_none());
}
