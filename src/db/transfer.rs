//! Copy from two independent connections. Never relay user SQL or the preview buffer.
use super::*;
mod ms;
mod my;

pub(super) async fn run(source: Profile, task: Transfer) -> Result<Reply> {
    task.validate(&source)?;
    match source.engine {
        Engine::Sqlite => sqlite::copy(source, task.clone()).await?,
        Engine::PostgreSql => postgres::copy(source, &task).await?,
        Engine::MySql | Engine::MariaDb => my::copy(source, &task).await?,
        Engine::SqlServer => ms::copy(source, &task).await?,
    }
    Ok(Reply::Message(if task.data {
        format!("结构和数据已复制，共 {} 行", task.progress.rows())
    } else {
        "表结构已复制，未写入数据".into()
    }))
}

fn token(s: &str) -> Result<&str> {
    ensure!(
        !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'),
        "元数据包含不支持的字符"
    );
    Ok(s)
}
fn literal(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}
fn batches(cols: usize) -> usize {
    (2000 / cols).clamp(1, 128)
}
const BUFFER: usize = 1024 * 1024;
