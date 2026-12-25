use super::*;
use crate::model::Grid;

type Point = (usize, usize);

// Selection endpoints use source row numbers, as do cell edits. A block uses
// positions in the filtered list so copying never includes hidden rows.
#[derive(Clone, Copy)]
pub(super) struct Block {
    pub top: usize,
    pub bottom: usize,
    pub left: usize,
    pub right: usize,
}
impl Block {
    pub fn contains(&self, row: usize, col: usize) -> bool {
        (self.top..=self.bottom).contains(&row) && (self.left..=self.right).contains(&col)
    }
    pub fn row(row: usize, cols: usize) -> Self {
        Self {
            top: row,
            bottom: row,
            left: 0,
            right: cols - 1,
        }
    }
    pub fn caption(&self) -> String {
        format!(
            "{} 行 × {} 列",
            self.bottom - self.top + 1,
            self.right - self.left + 1
        )
    }
    pub fn text(&self, g: &Grid, visible: &[usize], headers: bool) -> String {
        if !headers && self.top == self.bottom && self.left == self.right {
            return g.rows[visible[self.top]][self.left]
                .value
                .clone()
                .unwrap_or_else(|| "NULL".to_owned());
        }
        let mut out = String::new();
        if headers {
            for col in self.left..=self.right {
                if col != self.left {
                    out.push('\t');
                }
                field(&mut out, &g.headers[col]);
            }
            out.push_str("\r\n");
        }
        for (n, &row) in visible[self.top..=self.bottom].iter().enumerate() {
            if n != 0 {
                out.push_str("\r\n");
            }
            for col in self.left..=self.right {
                if col != self.left {
                    out.push('\t');
                }
                field(
                    &mut out,
                    g.rows[row][col].value.as_deref().unwrap_or("NULL"),
                );
            }
        }
        out
    }
}
fn field(out: &mut String, s: &str) {
    if s.contains(['\t', '\n', '\r', '"']) {
        out.push('"');
        out.push_str(&s.replace('"', "\"\""));
        out.push('"');
    } else {
        out.push_str(s);
    }
}
#[derive(Default)]
pub(in crate::tabs) struct View {
    pub anchor: Option<Point>,
    pub widths: std::collections::HashMap<(usize, usize), f32>,
    pub drag_rows: Option<bool>,
    pub reveal: bool,
}

impl Tab {
    pub(in crate::tabs) fn single_row(&self) -> Option<usize> {
        let (row, _) = self.selected?;
        self.view.anchor.is_none_or(|p| p.0 == row).then_some(row)
    }
    pub(super) fn block(&self) -> Option<Block> {
        let (i, j) = self.selected?;
        let (a, b) = self.view.anchor.unwrap_or((i, j));
        let first = self.matches.binary_search(&a).ok()?;
        let last = self.matches.binary_search(&i).ok()?;
        Some(Block {
            top: first.min(last),
            bottom: first.max(last),
            left: b.min(j),
            right: b.max(j),
        })
    }
    pub(super) fn pick(&mut self, point: Point, extend: bool) {
        if !extend || self.selected.is_none() {
            self.view.anchor = Some(point);
        } else if self.view.anchor.is_none() {
            self.view.anchor = self.selected;
        }
        self.selected = Some(point);
    }
    pub(super) fn select_rows(&mut self, row: usize, last_col: usize, extend: bool) {
        let anchor = if extend {
            self.view.anchor.or(self.selected).map_or(row, |p| p.0)
        } else {
            row
        };
        self.view.anchor = Some((anchor, 0));
        self.selected = Some((row, last_col));
    }
    pub(super) fn select_all(&mut self, cols: usize) {
        if let (Some(&first), Some(&last)) = (self.matches.first(), self.matches.last()) {
            self.view.anchor = Some((first, 0));
            self.selected = Some((last, cols - 1));
        }
    }
    pub(super) fn grid_keys(&mut self, ui: &mut Ui, cols: usize, busy: bool) -> Option<Point> {
        let (i, j) = self.selected?;
        let row = self.matches.binary_search(&i).ok()?;
        let mods = ui.input(|i| i.modifiers);
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            self.selected = None;
            self.view.anchor = None;
            return None;
        }
        if command(ui, true, Key::A) {
            self.select_all(cols);
        } else if !busy && command(ui, true, Key::Enter) {
            return Some((i, j));
        } else if !mods.alt {
            let last = self.matches.len() - 1;
            let next = ui.input(|i| {
                let key = |k| i.key_pressed(k);
                if key(Key::ArrowLeft) {
                    Some((row, j.saturating_sub(1)))
                } else if key(Key::ArrowRight) {
                    Some((row, (j + 1).min(cols - 1)))
                } else if key(Key::ArrowUp) {
                    Some((row.saturating_sub(1), j))
                } else if key(Key::ArrowDown) {
                    Some(((row + 1).min(last), j))
                } else if key(Key::Home) {
                    Some((if mods.command { 0 } else { row }, 0))
                } else if key(Key::End) {
                    Some((if mods.command { last } else { row }, cols - 1))
                } else {
                    None
                }
            });
            if let Some((r, c)) = next {
                self.pick((self.matches[r], c), mods.shift);
                self.view.reveal = true;
            }
        }
        let copy = ui.input(|i| {
            i.events.contains(&Event::Copy) || i.modifiers.command && i.key_pressed(Key::C)
        });
        if copy
            && let Some(block) = self.block()
            && let Some(grid) = &self.grid
        {
            ui.ctx()
                .copy_text(block.text(grid, &self.matches, mods.shift));
        }
        None
    }
}
