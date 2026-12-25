mod completion;
use crate::model::Engine;
pub use completion::{Catalog, Completion};
use eframe::egui::{Color32, FontId, Galley, TextFormat, Ui, text::LayoutJob};
use std::sync::Arc;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cursor_never_advances_to_unreached_statement() {
        for engine in [Engine::MySql, Engine::SqlServer] {
            let sql = "SELECT 1;\n  \nDELETE FROM t;";
            assert_eq!(current(sql, 9, engine), "SELECT 1;");
            for cursor in 10..13 {
                assert_eq!(current(sql, cursor, engine), "");
            }
            assert_eq!(current(sql, 13, engine), "DELETE FROM t;");
            assert_eq!(current("SELECT 1\r\n  \r\nDELETE FROM t;", 11, engine), "");
            assert_eq!(
                current("SELECT '中文';DELETE FROM t;", 12, engine),
                "SELECT '中文';"
            );
            assert_eq!(current("SELECT 1; -- note\nDELETE FROM t;", 15, engine), "");
        }
    }

    #[test]
    fn sql_server_temp_table_does_not_hide_subsequent_keywords() {
        let sql = "SELECT * FROM #tmp; DELETE FROM t;";
        let delete = sql.find("DELETE").unwrap();
        let color = |engine| {
            let job = highlight(sql, 500., engine);
            job.sections
                .iter()
                .find(|s| s.byte_range.contains(&delete))
                .unwrap()
                .format
                .color
        };
        assert_eq!(color(Engine::SqlServer), Color32::from_rgb(18, 85, 179));
        assert_eq!(color(Engine::MySql), Color32::from_rgb(100, 129, 112));
    }

    #[test]
    fn statement_with_quotes() {
        assert_eq!(
            current(
                "SELECT '中文;'; SELECT `a;b` FROM t; DROP TABLE t;",
                20,
                Engine::MySql
            ),
            "SELECT `a;b` FROM t;"
        );
        assert_eq!(
            current("select [a]];b]; delete from t", 12, Engine::SqlServer),
            "select [a]];b];"
        );
        assert_eq!(
            current("select 'one'';two'; select 2", 10, Engine::SqlServer),
            "select 'one'';two';"
        );
    }
    #[test]
    fn statement_with_comments() {
        assert_eq!(
            current("SELECT 1 /* ; */; SELECT 3", 13, Engine::MySql),
            "SELECT 1 /* ; */;"
        );
        assert_eq!(
            current("SELECT 1; -- ;\n SELECT 3", 21, Engine::SqlServer),
            "-- ;\n SELECT 3"
        );
        assert_eq!(current("SELECT 1;  ", 11, Engine::MySql), "");
        assert_eq!(current("select 1; select 2", 8, Engine::MySql), "select 1;");
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Plain,
    Word,
    Quoted,
    Comment,
    End,
}
/// Token boundaries are byte offsets. ASCII delimiters cannot split a UTF-8 code point.
fn token(s: &str, engine: Engine) -> (Kind, usize) {
    let b = s.as_bytes();
    let mysql = engine.mysql();
    if b[0] == b';' {
        return (Kind::End, 1);
    }
    if (s.starts_with("--") && (!mysql || b.get(2).is_none_or(|c| c.is_ascii_whitespace())))
        || (mysql && b[0] == b'#')
    {
        return (Kind::Comment, s.find(['\n', '\r']).unwrap_or(s.len()));
    }
    if s.starts_with("/*") {
        let mut level = 1;
        let mut i = 2;
        while i + 1 < b.len() {
            if !mysql && b[i..].starts_with(b"/*") {
                level += 1;
                i += 2;
            } else if b[i..].starts_with(b"*/") {
                level -= 1;
                i += 2;
                if level == 0 {
                    return (Kind::Comment, i);
                }
            } else {
                i += 1
            }
        }
        return (Kind::Comment, b.len());
    }
    let q = b[0];
    if engine == Engine::PostgreSql
        && q == b'$'
        && let Some(end) = s[1..].find('$')
    {
        let tag = &s[1..1 + end];
        if !tag.starts_with(|c: char| c.is_ascii_digit())
            && tag.chars().all(|c| c.is_alphanumeric() || c == '_')
        {
            let delimiter = &s[..end + 2];
            let size = s[delimiter.len()..]
                .find(delimiter)
                .map_or(s.len(), |i| i + 2 * delimiter.len());
            return (Kind::Quoted, size);
        }
    }
    if q == 39
        || q == 34
        || ((mysql || engine == Engine::Sqlite) && q == 96)
        || (matches!(engine, Engine::SqlServer | Engine::Sqlite) && q == 91)
    {
        let end = if q == 91 { 93 } else { q };
        let mut i = 1;
        while i < b.len() {
            if mysql && q != 96 && b[i] == 92 {
                i += 2;
                continue;
            }
            if b[i] == end {
                if b.get(i + 1) == Some(&end) {
                    i += 2;
                    continue;
                }
                return (Kind::Quoted, i + 1);
            }
            i += 1;
        }
        return (Kind::Quoted, b.len());
    }
    let word = |c: &u8| c.is_ascii_alphanumeric() || *c == b'_' || *c >= 128;
    if word(&q) {
        return (Kind::Word, b.iter().take_while(|v| word(v)).count());
    }
    (Kind::Plain, 1)
}
pub fn current(sql: &str, cursor: usize, engine: Engine) -> String {
    let cursor = sql
        .char_indices()
        .nth(cursor)
        .map(|(i, _)| i)
        .unwrap_or(sql.len());
    let line_start = sql[..cursor].rfind(['\n', '\r']).map_or(0, |i| i + 1);
    let line_end = sql[cursor..]
        .find(['\n', '\r'])
        .map_or(sql.len(), |i| cursor + i);
    if sql[line_start..line_end].trim().is_empty() {
        return String::new();
    }
    let (mut start, mut i) = (0, 0);
    let mut reached_code = false;
    while i < sql.len() {
        let (k, n) = token(&sql[i..], engine);
        // A caret immediately after a delimiter still belongs to the preceding
        // statement. Never run ahead through blank lines or comment-only text.
        if !matches!(k, Kind::End | Kind::Comment) && !sql[i..i + n].trim().is_empty() {
            if !reached_code && i > cursor {
                return String::new();
            }
            reached_code = true;
        }
        i += n;
        if k == Kind::End {
            if i >= cursor {
                break;
            }
            start = i;
            reached_code = false;
        }
    }
    if reached_code {
        sql[start..i].trim().to_string()
    } else {
        String::new()
    }
}

pub fn layout(ui: &Ui, sql: &str, width: f32, engine: Engine) -> Arc<Galley> {
    ui.fonts(|f| f.layout_job(highlight(sql, width, engine)))
}
fn highlight(sql: &str, width: f32, engine: Engine) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = width;
    let mut pos = 0;
    while pos < sql.len() {
        let (k, n) = token(&sql[pos..], engine);
        let chunk = &sql[pos..pos + n];
        let color = match k {
            Kind::Comment => Color32::from_rgb(100, 129, 112),
            Kind::Quoted => Color32::from_rgb(166, 68, 38),
            Kind::Word if chunk.as_bytes()[0].is_ascii_digit() => Color32::from_rgb(128, 63, 156),
            Kind::Word if KEYWORDS.contains(&chunk.to_ascii_uppercase().as_str()) => {
                Color32::from_rgb(18, 85, 179)
            }
            _ => Color32::from_rgb(33, 49, 65),
        };
        job.append(chunk, 0., TextFormat::simple(FontId::monospace(15.), color));
        pos += n;
    }
    job
}

const KEYWORDS: &[&str] = &[
    "SELECT", "FROM", "WHERE", "JOIN", "ON", "AND", "OR", "ORDER", "BY", "GROUP", "AS", "DISTINCT",
    "NOT", "LIKE", "IN", "IS", "NULL", "LIMIT", "TOP", "OFFSET", "DESC", "ASC", "SHOW", "UPDATE",
    "DELETE", "INSERT", "INTO", "VALUES", "SET", "ALTER", "CREATE", "DROP", "TABLE", "INDEX",
    "VIEW", "DATABASE", "COUNT", "SUM", "WITH", "HAVING", "CASE", "WHEN", "THEN", "ELSE", "END",
    "LEFT", "RIGHT", "FULL", "INNER", "OUTER", "UNION", "ALL", "BETWEEN", "EXISTS", "BEGIN",
    "ROLLBACK", "COMMIT",
];

#[test]
fn postgres_dollar_quoted_body_and_sqlite_identifiers_keep_semicolons() {
    let block = "DO $fn$ BEGIN PERFORM 1; PERFORM 2; END $fn$;";
    assert_eq!(
        current(&format!("{block} SELECT 3;"), 18, Engine::PostgreSql),
        block
    );
    assert_eq!(
        current("SELECT `a;b` FROM t; SELECT 3;", 7, Engine::Sqlite),
        "SELECT `a;b` FROM t;"
    );
}
