use crate::model::*;
use anyhow::{Context, Result, ensure};
use std::path::PathBuf;
use tempfile::NamedTempFile;

mod mysql;
mod postgres;
mod schema;
mod sqlite;
mod sqlserver;
mod ssh;
mod transfer;

const CELL_LIMIT: usize = 64 * 1024;
const BYTE_LIMIT: usize = 8 * 1024 * 1024;

pub async fn run(profile: Profile, job: Job) -> Result<Reply> {
    let job = match job {
        Job::SshFingerprint => return ssh::probe(&profile.ssh).await.map(Reply::Message),
        Job::Structure(t) => return schema::run(profile, t, None).await,
        Job::ApplyDesign(d) => return schema::run(profile, d.target.clone(), Some(*d)).await,
        Job::Transfer(t) => return transfer::run(profile, *t).await,
        Job::Page(table, cols, page) => Query::Stream(
            table.page(profile.engine, &cols, page),
            Output::page(),
            vec![],
        ),
        Job::Sql(sql) => Query::Stream(sql, Output::preview(1000), vec![]),
        Job::Browse(t, cols, browse, page) => {
            let (sql, args) = browse.select(profile.engine, &t, &cols, Some(page))?;
            Query::Stream(sql, Output::page(), args)
        }
        Job::Change(t, cols, change) => Query::Modify(change.prepare(profile.engine, &t, &cols)?),
        Job::Snapshot(grid, indices, path) => {
            return tokio::task::spawn_blocking(move || export_snapshot(&grid, &indices, path))
                .await?;
        }
        Job::Export(sql, path) => Query::Stream(sql, Output::export(path)?, vec![]),
        Job::Databases => Query::Databases,
        Job::Tables => Query::Tables,
        Job::Columns(table) => Query::Columns(table),
        Job::Update(edit) => Query::Modify(edit.prepare(profile.engine)?),
        Job::Test => Query::Test,
    };
    match profile.engine {
        Engine::MySql | Engine::MariaDb => mysql::run(profile, job).await,
        Engine::PostgreSql => postgres::run(profile, job).await,
        Engine::Sqlite => sqlite::run(profile, job).await,
        Engine::SqlServer => sqlserver::run(profile, job).await,
    }
}

enum Query {
    Test,
    Databases,
    Tables,
    Columns(Table),
    Modify(Plan),
    Stream(String, Output, Vec<String>),
}

struct Export {
    writer: csv::Writer<NamedTempFile>,
    path: PathBuf,
    count: u64,
}

#[derive(Default)]
struct Output {
    grid: Grid,
    completed: Vec<Grid>,
    limit: usize,
    page: bool,
    bytes: usize,
    csv: Option<Box<Export>>,
}

impl Output {
    fn preview(limit: usize) -> Self {
        Self {
            limit,
            ..Default::default()
        }
    }

    fn page() -> Self {
        Self {
            page: true,
            ..Self::preview(PAGE_SIZE)
        }
    }

    fn export(path: PathBuf) -> Result<Self> {
        ensure!(!path.try_exists()?, "目标文件已存在，请选择新文件名");
        let tmp = NamedTempFile::new_in(path.parent().context("无效的目标路径")?)?;
        let csv = Export {
            writer: csv::Writer::from_writer(tmp),
            path,
            count: 0,
        };
        Ok(Self {
            csv: Some(Box::new(csv)),
            ..Default::default()
        })
    }

    fn headers(&mut self, names: Vec<String>) -> Result<()> {
        if !self.grid.headers.is_empty() {
            ensure!(
                self.csv.is_none() && !self.page,
                "全量导出只接受一个结果集，SQL 可能已执行。可改用导出当前结果"
            );
            ensure!(
                self.completed.len() < 31,
                "结果集超过 32 组，SQL 可能已执行"
            );
            self.completed.push(std::mem::take(&mut self.grid));
        }
        if let Some(csv) = &mut self.csv {
            csv.writer.write_record(&names)?;
        } else if !self.page {
            self.bytes += names
                .iter()
                .map(|s| s.len() + size_of::<String>())
                .sum::<usize>();
            ensure!(
                self.bytes <= BYTE_LIMIT,
                "多结果集已超过预览内存上限，SQL 可能已执行"
            );
        }
        self.grid.headers = names;
        Ok(())
    }

    fn row(&mut self, values: Vec<Option<String>>) -> Result<()> {
        ensure!(values.len() == self.grid.headers.len(), "结果列数发生变化");
        if let Some(csv) = &mut self.csv {
            csv.writer
                .write_record(values.iter().map(|v| v.as_deref().unwrap_or_default()))?;
            csv.count += 1;
        } else {
            if self.grid.rows.len() >= self.limit {
                self.grid.more = true;
                return Ok(());
            }
            // A page has a fixed SQL offset. Reserve room for all rows so that
            // truncating a wide value cannot make the next page skip records.
            let mut cell_limit = CELL_LIMIT;
            if self.page {
                let cells = PAGE_SIZE * values.len().max(1);
                cell_limit = cell_limit.min(
                    (BYTE_LIMIT / cells)
                        .checked_sub(size_of::<Cell>())
                        .filter(|limit| *limit >= 4)
                        .context("表列数过多，请通过 SQL 选择部分列")?,
                );
            }
            let before = self.bytes;
            let mut row = Vec::with_capacity(values.len());
            for mut value in values {
                let mut truncated = false;
                if let Some(s) = &mut value {
                    if s.len() > cell_limit {
                        s.truncate(s.floor_char_boundary(cell_limit));
                        s.shrink_to_fit();
                        truncated = true;
                    }
                    self.bytes += s.len();
                }
                self.bytes += size_of::<Cell>();
                if self.bytes > BYTE_LIMIT {
                    self.bytes = before;
                    self.grid.more = true;
                    return Ok(());
                }
                row.push(Cell {
                    value,
                    truncated,
                    sqlite_type: None,
                });
            }
            self.grid.rows.push(row);
        }
        Ok(())
    }

    fn finish(self) -> Result<Reply> {
        if let Some(csv) = self.csv {
            ensure!(
                !self.grid.headers.is_empty(),
                "没有可导出的结果集，SQL 可能已执行"
            );
            let file = csv.writer.into_inner().map_err(|e| e.into_error())?;
            file.as_file().sync_all()?;
            file.persist_noclobber(&csv.path)?;
            Ok(Reply::Message(format!(
                "已导出 {} 行到 {}",
                csv.count,
                csv.path.display()
            )))
        } else if self.completed.is_empty() {
            Ok(Reply::Grid(self.grid))
        } else {
            let mut sets = self.completed;
            sets.push(self.grid);
            Ok(Reply::Results(sets))
        }
    }
}

fn export_snapshot(grid: &Grid, indices: &[usize], path: PathBuf) -> Result<Reply> {
    let mut out = Output::export(path)?;
    out.headers(grid.headers.clone())?;
    for &index in indices {
        let row = grid.rows.get(index).context("导出行已失效")?;
        out.row(row.iter().map(|c| c.value.clone()).collect())?;
    }
    out.finish()
}

const CONFLICT: &str = "未匹配唯一记录或原值已变化，请刷新后重试";
const CHANGED: &str = "表结构已变化，请刷新后重试";

// MariaDB reports SQL literals (including their surrounding quotes) instead
// of the decoded values MySQL reports. Never substitute an expression as text.
fn maria_default(
    value: Option<String>,
) -> std::result::Result<Option<String>, (String, anyhow::Error)> {
    let Some(s) = value else { return Ok(None) };
    if s.eq_ignore_ascii_case("NULL") {
        return Ok(None);
    }
    if let Some(body) = s.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        let unquoted = body.replace("''", "'");
        if unquoted.replace('\'', "''") == body && !body.contains('\\') {
            return Ok(Some(unquoted));
        }
    } else if s.parse::<f64>().is_ok()
        || s.to_ascii_lowercase().starts_with("current_timestamp")
        || s.starts_with("b'")
    {
        return Ok(Some(s));
    }
    Err((s, anyhow::anyhow!("无法安全还原 MariaDB 表达式默认值")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn export_filtered_result_locally_and_protect_existing_file() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("结果.csv");
        let grid = Grid {
            headers: vec!["列".into()],
            rows: vec![
                vec![Cell::default()],
                vec![Cell {
                    value: Some("中,文".into()),
                    ..Default::default()
                }],
            ],
            ..Default::default()
        };
        export_snapshot(&grid, &[1], file.clone())?;
        assert!(export_snapshot(&grid, &[0], file.clone()).is_err());
        assert_eq!(fs::read_to_string(file)?, "列\n\"中,文\"\n");
        Ok(())
    }
    #[test]
    fn preview_accepts_second_set_after_truncation() -> Result<()> {
        let mut out = Output::preview(1);
        out.headers(vec!["a".into()])?;
        out.row(vec![None])?;
        out.row(vec![None])?;
        out.headers(vec!["b".into()])?;
        assert!(!out.grid.more);
        out.row(vec![Some("后".into())])?;
        let Reply::Results(sets) = out.finish()? else {
            panic!()
        };
        assert!(sets[0].more);
        assert_eq!(sets[1].rows[0][0].value.as_deref(), Some("后"));
        Ok(())
    }
    #[test]
    fn preview_caps_rows_and_truncates_utf8() -> Result<()> {
        let mut out = Output::preview(1);
        out.headers(vec!["列".into()])?;
        out.row(vec![Some("中".repeat(CELL_LIMIT))])?;
        out.row(vec![None])?;
        let Reply::Grid(g) = out.finish()? else {
            panic!()
        };
        assert!(g.more);
        assert_eq!(g.rows.len(), 1);
        assert!(g.rows[0][0].truncated);
        assert!(g.rows[0][0].value.as_ref().unwrap().len() <= CELL_LIMIT);
        Ok(())
    }
    #[test]
    fn empty_result_and_exact_limit() -> Result<()> {
        for size in 0..=1 {
            let mut out = Output::preview(1);
            out.headers(vec!["name".into()])?;
            for _ in 0..size {
                out.row(vec![None])?;
            }
            let Reply::Grid(g) = out.finish()? else {
                panic!()
            };
            assert!(!g.more);
            assert_eq!(g.headers, ["name"]);
            assert_eq!(g.rows.len(), size);
        }
        Ok(())
    }
    #[test]
    fn byte_budget_caps_preview_but_preserves_page_offsets() -> Result<()> {
        for mut out in [Output::page(), Output::preview(1000)] {
            out.headers(vec!["wide".into()])?;
            for _ in 0..PAGE_SIZE {
                out.row(vec![Some("x".repeat(CELL_LIMIT))])?;
            }
            if out.page {
                assert_eq!(out.grid.rows.len(), PAGE_SIZE);
                assert!(out.grid.rows[0][0].truncated);
                assert!(!out.grid.more);
            } else {
                assert!(out.grid.rows.len() < PAGE_SIZE);
                assert!(out.grid.more);
            }
        }
        Ok(())
    }

    #[test]
    fn export_is_complete_and_escaped() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("example.csv");
        let mut out = Output::export(path.clone())?;
        out.headers(vec!["col".into()])?;
        for v in ["a,b", "a\"b", "a\nb"] {
            out.row(vec![Some(v.into())])?;
        }
        let large = "x".repeat(CELL_LIMIT + 1);
        out.row(vec![Some(large.clone())])?;
        out.finish()?;
        assert_eq!(
            fs::read(&path)?,
            format!("col\n\"a,b\"\n\"a\"\"b\"\n\"a\nb\"\n{large}\n").as_bytes()
        );
        Ok(())
    }
    #[test]
    fn failed_or_racing_export_never_clobbers() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("example.csv");
        let mut out = Output::export(path.clone())?;
        out.headers(vec!["col".into()])?;
        assert!(out.headers(vec!["second".into()]).is_err());
        drop(out);
        assert_eq!(fs::read_dir(dir.path())?.count(), 0);
        let mut out = Output::export(path.clone())?;
        out.headers(vec!["col".into()])?;
        fs::write(&path, "original")?;
        assert!(out.finish().is_err());
        assert!(Output::export(path.clone()).is_err());
        assert_eq!(fs::read(&path)?, b"original");
        Ok(())
    }
}
