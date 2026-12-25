use super::*;
pub(crate) fn integer(s: &str) -> bool {
    let n = s.strip_prefix('-').unwrap_or(s);
    !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())
}
pub(crate) fn default_value(mut s: &str) -> Result<String> {
    s = s.trim();
    while let Some(inner) = s.strip_prefix('(').and_then(|x| x.strip_suffix(')')) {
        s = inner.trim();
    }
    let number = integer(s)
        || s.split_once('.').is_some_and(|(a, b)| {
            integer(a) && !b.is_empty() && b.bytes().all(|x| x.is_ascii_digit())
        });
    if number
        || matches!(
            s.to_ascii_lowercase().as_str(),
            "null"
                | "current_timestamp"
                | "getdate()"
                | "getutcdate()"
                | "sysdatetime()"
                | "sysutcdatetime()"
                | "newid()"
                | "newsequentialid()"
        )
    {
        return Ok(s.into());
    }
    let text = s.strip_prefix(['n', 'N']).unwrap_or(s);
    if let Some(inner) = text.strip_prefix('\'').and_then(|x| x.strip_suffix('\'')) {
        ensure!(
            !inner.replace("''", "").contains('\''),
            "默认值包含不支持的表达式"
        );
        return Ok(s.into());
    }
    anyhow::bail!("暂不支持自定义表达式默认值")
}

// SQL Server cannot ALTER an IDENTITY flag or ordinal. Restrict replacement
// to simple tables whose definitions and dependencies we can account for.
// All steps execute under the designer's exclusive lock and outer transaction.
const GUARDS: &str = r#"IF @@TRANCOUNT = 0 OR XACT_STATE() <> 1 THROW 51000, N'需要表设计事务', 1;
DECLARE @src int = OBJECT_ID(@tableName, N'U');
IF @src IS NULL OR ISNULL(HAS_PERMS_BY_NAME(DB_NAME(), 'DATABASE', 'VIEW DEFINITION'),0)<>1
    THROW 51000, N'无法完整检查数据库对象依赖，已停止重建', 1;
IF EXISTS (SELECT 1 FROM sys.tables WHERE object_id=@src AND
    (temporal_type<>0 OR is_memory_optimized=1 OR is_replicated=1 OR is_merge_published=1
     OR is_tracked_by_cdc=1 OR is_filetable=1 OR is_published=1
     OR lock_escalation<>0 OR uses_ansi_nulls=0 OR is_schema_published=1 OR is_sync_tran_subscribed=1))
 OR EXISTS (SELECT 1 FROM sys.triggers WHERE parent_id=@src)
 OR EXISTS (SELECT 1 FROM sys.foreign_keys WHERE parent_object_id=@src OR referenced_object_id=@src)
 OR EXISTS (SELECT 1 FROM sys.check_constraints WHERE parent_object_id=@src)
 OR EXISTS (SELECT 1 FROM sys.sql_expression_dependencies WHERE referenced_id=@src)
 OR EXISTS (SELECT 1 FROM sys.database_permissions WHERE class=1 AND major_id=@src)
 OR EXISTS (SELECT 1 FROM sys.objects WHERE object_id=@src AND principal_id IS NOT NULL)
 OR EXISTS (SELECT 1 FROM sys.extended_properties WHERE class IN (1,7) AND major_id=@src)
 OR EXISTS (SELECT 1 FROM sys.security_predicates WHERE target_object_id=@src)
 OR EXISTS (SELECT 1 FROM sys.change_tracking_tables WHERE object_id=@src)
 OR EXISTS (SELECT 1 FROM sys.fulltext_indexes WHERE object_id=@src)
 OR EXISTS (SELECT 1 FROM sys.stats WHERE object_id=@src AND (user_created=1 OR no_recompute=1))
 OR EXISTS (SELECT 1 FROM sys.partitions WHERE object_id=@src AND data_compression<>0)
 OR EXISTS (SELECT 1 FROM sys.indexes i LEFT JOIN sys.data_spaces ds ON i.data_space_id=ds.data_space_id
            WHERE i.object_id=@src AND (ISNULL(ds.is_default,0)=0 OR ds.type<>'FG' OR i.is_hypothetical=1))
 OR EXISTS (SELECT 1 FROM sys.columns WHERE object_id=@src AND
            (rule_object_id<>0 OR (system_type_id IN (165,167,173,175) AND is_ansi_padded=0)))
 OR EXISTS (SELECT 1 FROM sys.identity_columns WHERE object_id=@src AND
            (CONVERT(bigint,seed_value)<>1 OR CONVERT(bigint,increment_value)<>1 OR is_not_for_replication=1))
 THROW 51000, N'存在依赖、权限或特殊属性，已停止重建', 1;"#;

fn unicode(s: &str) -> String {
    format!("N'{}'", s.replace(char::from(39), "''"))
}
impl Design {
    pub(super) fn rebuild_sql(
        &self,
        cols: &[Column],
        order: &[usize],
        keys: &[String],
    ) -> Result<Vec<String>> {
        let e = Engine::SqlServer;
        ensure!(
            cols.len() == self.original.len()
                && self.original.iter().map(|d| &d.column).eq(cols.iter()),
            "原字段已变化"
        );
        ensure!(
            self.fields.is_empty()
                && self.removed.is_empty()
                && self.index_edits.is_empty()
                && self.indexes.is_empty(),
            "SQL Server 调整已有列顺序或标识属性需重建，请先单独保存增删字段和索引修改"
        );
        ensure!(
            self.original_indexes.iter().all(|i| !i.locked
                || matches!(i.primary, Some(Primary::Clustered | Primary::Nonclustered))),
            "存在特殊索引或唯一约束，无法完整保留，已停止重建"
        );
        let table = self.target.sql(e);
        let stage_name = "__QueryDesk_layout_stage";
        let stage = format!("{}.{}", e.quote(&self.target.schema), e.quote(stage_name));
        let mut names = vec![];
        let mut definitions = vec![];
        let mut defaults = vec![];
        let mut identity = None;
        let mut checks = vec![format!(
            "DECLARE @tableName nvarchar(600)={};\n{GUARDS}",
            unicode(&table)
        )];
        for &i in order {
            let d = &self.original[i];
            ensure!(
                d.supports_layout(e),
                "字段 {} 包含无法保留的特殊属性",
                d.column.name
            );
            let mut f = d.draft();
            if let Some(rev) = self.edits.get(&i) {
                f.auto = rev.auto;
                f.pk = rev.pk;
                if f.pk || f.auto {
                    f.nullable = false;
                }
                if f.auto && rev.default == DefaultValue::Absent {
                    f.default = DefaultValue::Absent;
                }
                ensure!(
                    *rev == f,
                    "请将字段改名、类型或默认值变更与 SQL Server 重建分开提交"
                );
            }
            let name = e.quote(&f.name);
            let mut ty = d.attributes(e, &f)?;
            if f.auto {
                ensure!(integer_type(&f.kind) && !f.nullable, "标识列需为非空整数");
                ty = ty.trim_end_matches(" NOT NULL").to_string() + " IDENTITY(1,1) NOT NULL";
                identity = Some(name.clone());
                if d.auto() {
                    checks.push(format!("IF EXISTS (SELECT 1 FROM sys.identity_columns WHERE object_id=OBJECT_ID({}) AND last_value IS NOT NULL AND (NOT EXISTS(SELECT 1 FROM {table}) OR CONVERT(decimal(38,0),last_value)<>(SELECT MAX({name}) FROM {table}))) THROW 51000, N'当前标识计数不能安全保留', 1;",unicode(&table)));
                }
            } else if let Some(default) = &d.default {
                let value = default_value(default)?;
                let constraint = d
                    .constraint
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("缺少默认约束名"))?;
                defaults.push(format!(
                    "ALTER TABLE {table} ADD CONSTRAINT {} DEFAULT {value} FOR {name};",
                    e.quote(constraint)
                ));
            }
            definitions.push(format!("{name} {ty}"));
            names.push(name);
        }
        let list = names.join(", ");
        let mut steps = checks;
        steps.push(format!(
            "CREATE TABLE {stage} (\n    {}\n);",
            definitions.join(",\n    ")
        ));
        if identity.is_some() {
            steps.push(format!("SET IDENTITY_INSERT {stage} ON;"));
        }
        steps.push(format!(
            "INSERT INTO {stage} ({list}) SELECT {list} FROM {table} WITH (TABLOCKX, HOLDLOCK);"
        ));
        if identity.is_some() {
            steps.push(format!("SET IDENTITY_INSERT {stage} OFF;"));
        }
        steps.push(format!("IF (SELECT COUNT_BIG(*) FROM {table})<>(SELECT COUNT_BIG(*) FROM {stage}) THROW 51000, N'重建行数不一致', 1;"));
        steps.push(format!("DROP TABLE {table};"));
        steps.push(format!(
            "EXEC sys.sp_rename {}, {}, N'OBJECT';",
            unicode(&stage),
            unicode(&self.target.name)
        ));
        steps.extend(defaults);
        let primary = if self.primary_changed() {
            Some(keys)
        } else {
            self.primary().map(|idx| idx.key.columns.as_slice())
        };
        if let Some(parts) = primary
            && !parts.is_empty()
        {
            steps.push(format!(
                "ALTER TABLE {table} ADD {};",
                self.add_primary(e, parts)
            ));
        }
        for idx in self.original_indexes.iter().filter(|i| i.primary.is_none()) {
            let unique = if idx.key.unique { "UNIQUE " } else { "" };
            let columns = idx
                .key
                .columns
                .iter()
                .map(|c| e.quote(c))
                .collect::<Vec<_>>()
                .join(", ");
            steps.push(format!(
                "CREATE {unique}INDEX {} ON {table} ({columns});",
                e.quote(&idx.key.name)
            ));
        }
        Ok(steps)
    }
}

impl Design {
    /// Validate the *actual* replacement before allowing the outer transaction to commit.
    pub fn verify_rebuild(&self, fields: &[Definition], indexes: &[StoredIndex]) -> Result<()> {
        let rows = self.layout(self.original.len())?;
        ensure!(fields.len() == rows.len(), "重建后字段数量不符");
        for (&i, actual) in rows.iter().zip(fields) {
            let old = &self.original[i];
            let desired = self.edits.get(&i).cloned().unwrap_or_else(|| old.draft());
            ensure!(
                actual.column.name == desired.name
                    && actual.column.kind == desired.kind
                    && actual.column.nullable == desired.nullable
                    && actual.column.pk == desired.pk
                    && actual.size == desired.size
                    && actual.auto() == desired.auto
                    && actual.collation == old.collation
                    && (desired.auto || actual.constraint == old.constraint),
                "重建后字段 {} 的定义不一致，已停止提交",
                desired.name
            );
        }
        let ordinary = |idx: &&StoredIndex| idx.primary.is_none();
        ensure!(
            self.original_indexes
                .iter()
                .filter(ordinary)
                .eq(indexes.iter().filter(ordinary)),
            "重建后索引不一致，已停止提交"
        );
        let expected: Vec<_> = if self.primary_changed() {
            fields
                .iter()
                .filter(|c| c.column.pk)
                .map(|c| c.column.name.clone())
                .collect()
        } else {
            self.primary()
                .map(|idx| idx.key.columns.clone())
                .unwrap_or_default()
        };
        let key = indexes.iter().find(|idx| idx.primary.is_some());
        ensure!(
            key.map(|k| k.key.columns.as_slice()).unwrap_or_default() == expected,
            "重建后主键不一致，已停止提交"
        );
        if let (Some(old), Some(new)) = (self.primary(), key) {
            ensure!(
                old.primary == new.primary && old.key.name == new.key.name,
                "重建后主键属性不符"
            );
        }
        Ok(())
    }
}
