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
                    truncated: false,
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
                    truncated: false,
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
