use super::{Engine, KEYWORDS, Kind, token};
use crate::model::{Column, Table};
use eframe::egui::*;
use std::{collections::HashMap, ops::Range};

#[derive(Default, Clone, Copy)]
pub struct Catalog<'a> {
    pub database: &'a str,
    pub tables: &'a [Table],
    pub columns: Option<&'a HashMap<(String, Table), Vec<Column>>>,
}
pub struct Completion {
    replace: Range<usize>,
    choices: Vec<(String, &'static str)>,
    index: usize,
    caret: usize,
}
impl Catalog<'_> {
    pub fn suggest(
        &self,
        sql: &str,
        caret: usize,
        engine: Engine,
        manual: bool,
    ) -> Option<Completion> {
        let end = sql.char_indices().nth(caret).map_or(sql.len(), |(i, _)| i);
        let (mut start, mut stop) = (end, end);
        let (mut i, mut last, mut qualifier) = (0, "", String::new());
        while i < end {
            let (kind, n) = token(&sql[i..], engine);
            let chunk = &sql[i..i + n];
            if i + n >= end {
                match kind {
                    Kind::Comment | Kind::Quoted => return None,
                    Kind::Word => {
                        start = i;
                        stop = i + n;
                        break;
                    }
                    _ => {}
                }
            }
            if !chunk.trim().is_empty() {
                qualifier = if chunk == "." {
                    last.trim_matches(['[', ']', '`'])
                        .replace("]]", "]")
                        .replace("``", "`")
                } else {
                    String::new()
                };
                last = chunk;
            }
            i += n;
        }
        let prefix = sql[start..end].to_lowercase();
        if !manual && qualifier.is_empty() && prefix.chars().count() < 2 {
            return None;
        }
        let mut choices = Vec::new();
        let matches = |name: &str| name.to_lowercase().starts_with(&prefix);
        let from = ["FROM", "JOIN", "UPDATE", "INTO", "TABLE"]
            .iter()
            .any(|k| last.eq_ignore_ascii_case(k));
        let keywords = |choices: &mut Vec<(String, &'static str)>| {
            if qualifier.is_empty() {
                for &word in KEYWORDS {
                    if matches!(
                        (engine, word),
                        (Engine::MySql | Engine::MariaDb, "TOP" | "FULL")
                            | (Engine::PostgreSql | Engine::Sqlite, "TOP")
                            | (Engine::SqlServer, "LIMIT" | "SHOW")
                    ) {
                        continue;
                    }
                    if matches(word) && (manual || word.len() != prefix.len()) {
                        choices.push((word.into(), "关键字"));
                    }
                }
            }
        };
        if !from {
            keywords(&mut choices);
        }
        for table in self.tables {
            if choices.len() >= 48 {
                break;
            }
            let qualified = !qualifier.is_empty();
            if matches(&table.name) && (!qualified || table.schema.eq_ignore_ascii_case(&qualifier))
            {
                let value = if qualified {
                    engine.quote(&table.name)
                } else {
                    table.sql(engine)
                };
                choices.push((value, if table.view { "视图" } else { "表" }));
            }
        }
        if let Some(columns) = self.columns {
            let mut fields = Vec::new();
            for ((db, t), cols) in columns {
                if db != self.database
                    || (!qualifier.is_empty() && !t.name.eq_ignore_ascii_case(&qualifier))
                {
                    continue;
                }
                for col in cols {
                    if matches(&col.name) {
                        fields.push((engine.quote(&col.name), "字段"));
                    }
                    if fields.len() >= 48 {
                        break;
                    }
                }
                if fields.len() >= 48 {
                    break;
                }
            }
            fields.sort();
            fields.dedup();
            choices.extend(fields);
        }
        if from {
            keywords(&mut choices);
        }
        (!choices.is_empty()).then_some(Completion {
            replace: start..stop,
            choices,
            index: 0,
            caret,
        })
    }
}
impl Completion {
    pub fn apply(&self, sql: &mut String) -> usize {
        let insert = &self.choices[self.index].0;
        let pos = sql[..self.replace.start].chars().count() + insert.chars().count();
        sql.replace_range(self.replace.clone(), insert);
        pos
    }
    pub fn key(&mut self, ui: &Ui) -> bool {
        ui.input_mut(|i| {
            let n = self.choices.len();
            if i.consume_key(Modifiers::NONE, Key::ArrowDown) {
                self.index = (self.index + 1) % n;
            }
            if i.consume_key(Modifiers::NONE, Key::ArrowUp) {
                self.index = (self.index + n - 1) % n;
            }
            i.consume_key(Modifiers::NONE, Key::Tab) || i.consume_key(Modifiers::NONE, Key::Enter)
        })
    }
    pub fn popup(
        &mut self,
        ctx: &Context,
        out: &text_edit::TextEditOutput,
        accept: bool,
    ) -> Option<bool> {
        let cursor = out.cursor_range?.primary;
        if cursor.ccursor.index != self.caret || !out.cursor_range?.is_empty() {
            return None;
        }
        if accept {
            return Some(true);
        }
        let anchor = out
            .galley
            .pos_from_cursor(&cursor)
            .translate(out.galley_pos.to_vec2())
            .left_bottom();
        let mut picked = false;
        let area = Area::new(out.response.id.with("suggest"))
            .order(Order::Foreground)
            .movable(false)
            .fixed_pos(anchor)
            .show(ctx, |ui| {
                Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_width(274.);
                    ui.spacing_mut().item_spacing.y = 1.;
                    let offset = self.index.saturating_sub(5);
                    for (i, (value, kind)) in self.choices.iter().enumerate().skip(offset).take(7) {
                        let r = ui.add_sized(
                            [274., 24.],
                            SelectableLabel::new(
                                i == self.index,
                                format!("{kind}    {}", value.chars().take(28).collect::<String>()),
                            ),
                        );
                        if r.clicked() {
                            self.index = i;
                            picked = true;
                        }
                    }
                })
            });
        if !picked
            && (area.response.clicked_elsewhere()
                || (!out.response.has_focus() && !area.response.contains_pointer()))
        {
            return None;
        }
        Some(picked)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn completion_obeys_dialect_context_and_unicode_cursor() {
        let catalog = Catalog::default();
        let mysql = Engine::MySql;
        for s in ["-- sel", "/* sel", "SELECT 'sel", "SELECT `sel", "# sel"] {
            assert!(catalog.suggest(s, s.chars().count(), mysql, true).is_none());
        }
        assert!(catalog.suggest("lim", 3, Engine::SqlServer, true).is_none());
        let mut sql = "中文; selxx 1".to_owned();
        let menu = catalog.suggest(&sql, 7, mysql, false).unwrap();
        assert_eq!(menu.apply(&mut sql), 10);
        assert_eq!(sql, "中文; SELECT 1");
        assert!(catalog.suggest("s", 1, mysql, false).is_none());
    }
    #[test]
    fn quoted_object_and_field_completion_respect_qualifiers() {
        let t = Table {
            schema: "dbo".into(),
            name: "order]s".into(),
            view: false,
        };
        let cols = HashMap::from([(
            ("db".into(), t.clone()),
            vec![Column {
                comment: None,
                name: "金额".into(),
                kind: "int".into(),
                pk: false,
                editable: false,
                nullable: false,
                base: true,
                managed: false,
            }],
        )]);
        let tables = [t];
        let catalog = Catalog {
            database: "db",
            tables: &tables,
            columns: Some(&cols),
        };
        for (s, expected) in [
            ("FROM or", "FROM [dbo].[order]]s]"),
            ("FROM dbo.or", "FROM dbo.[order]]s]"),
            ("SELECT [order]]s].金", "SELECT [order]]s].[金额]"),
        ] {
            let mut sql = s.to_owned();
            catalog
                .suggest(s, s.chars().count(), Engine::SqlServer, true)
                .unwrap()
                .apply(&mut sql);
            assert_eq!(sql, expected);
        }
    }
}
