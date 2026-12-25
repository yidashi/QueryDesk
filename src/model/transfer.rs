use super::*;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
};

#[derive(Default)]
pub struct Progress {
    rows: AtomicU64,
    cancelled: AtomicBool,
}
impl Progress {
    pub fn rows(&self) -> u64 {
        self.rows.load(Relaxed)
    }
    pub fn cancel(&self) {
        self.cancelled.store(true, Relaxed);
    }
    pub fn cancelled(&self) -> bool {
        self.cancelled.load(Relaxed)
    }
    pub(crate) fn check(&self) -> Result<()> {
        ensure!(!self.cancelled(), "已取消复制");
        Ok(())
    }
    pub(crate) fn add(&self, rows: usize) {
        self.rows.fetch_add(rows as u64, Relaxed);
    }
}

#[derive(Clone)]
pub struct Transfer {
    pub from: Table,
    pub target: Profile,
    pub to: Table,
    pub data: bool,
    pub progress: Arc<Progress>,
}

impl Transfer {
    pub fn validate(&self, source: &Profile) -> Result<()> {
        self.progress.check()?;
        Self::validate_tables(source, &self.from, &self.target, &self.to)
    }
    pub fn validate_tables(
        source: &Profile,
        from: &Table,
        target: &Profile,
        to: &Table,
    ) -> Result<()> {
        ensure!(
            source.engine == target.engine,
            "跨连接复制需要相同的数据库类型"
        );
        ensure!(!from.view && !to.view, "仅支持复制基表");
        ensure!(
            source.engine.supports_design_and_copy(),
            "此数据库暂不支持跨连接复制"
        );
        let mysql = source.engine == Engine::MySql;
        for (p, t) in [(source, from), (target, to)] {
            ensure!(!p.database.is_empty(), "请选择数据库");
            ensure!(!mysql || t.schema == p.database, "表所属数据库与连接不一致");
            for s in [&t.name, &t.schema] {
                ensure!(
                    !s.is_empty()
                        && s.trim() == s
                        && !s.chars().any(char::is_control)
                        && if mysql {
                            s.chars().count() <= 64 && !s.contains(['.', '/', '\\'])
                        } else {
                            s.encode_utf16().count() <= 128
                        },
                    "表名或架构名无效，请检查长度和特殊字符"
                );
            }
        }
        ensure!(
            !(source.host.eq_ignore_ascii_case(&target.host)
                && source.port == target.port
                && source.ssh.same_gateway(&target.ssh)
                && source.database.eq_ignore_ascii_case(&target.database)
                && from.schema.eq_ignore_ascii_case(&to.schema)
                && from.name.eq_ignore_ascii_case(&to.name)),
            "不能复制到源表，请修改目标表名"
        );
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn aliases_cannot_overwrite_source_or_mix_engines() {
        let p = Profile {
            database: "shop".into(),
            ..Default::default()
        };
        let t = Table {
            schema: "shop".into(),
            name: "items".into(),
            view: false,
        };
        let mut j = Transfer {
            from: t.clone(),
            target: p.clone(),
            to: t,
            data: true,
            progress: Default::default(),
        };
        j.target.name = "other alias".into();
        j.target.user = "other".into();
        assert!(j.validate(&p).is_err());
        j.target.ssh.enabled = true;
        j.target.ssh.host = "jump.test".into();
        j.validate(&p).unwrap();
        let mut same = p.clone();
        same.ssh = j.target.ssh.clone();
        assert!(j.validate(&same).is_err());
        same.ssh.host = "other.test".into();
        j.validate(&same).unwrap();
        j.target.ssh.enabled = false;
        j.to.name = "copy".into();
        j.validate(&p).unwrap();
        j.target.engine = Engine::SqlServer;
        assert!(j.validate(&p).is_err());
        j.target.engine = Engine::MySql;
        j.to.schema = "other".into();
        assert!(j.validate(&p).is_err());
    }
}
