# QueryDesk

**简体中文** · [English](README.en.md) · [使用手册](docs/guide.zh-CN.md)

QueryDesk 是用 Rust 和 egui 开发的 MySQL 与 SQL Server 桌面客户端。你可以在一个窗口里查表、写 SQL、修改表结构，也可以把选中的表复制到另一个数据库。

**0.16.0** · Windows x64 优先 · 简体中文界面 · [Apache-2.0](LICENSE)

![在对象列表中查看表注释，右侧显示选中表的字段、类型和注释](docs/images/objects.png)

## 从一张表开始

1. 点击「新建连接」，选择数据库类型，填写主机、端口、用户名和密码。需要经过跳板机时，在「SSH 隧道」中配置并核对主机指纹。
2. 测试连接后，双击左侧的数据库。在「对象」标签中按表名搜索，单击表名即可在右侧查看字段、类型和注释。
3. 双击表名打开数据。按 `Ctrl+Q` 会新建查询并带入当前表的 `SELECT` 语句。选中一段 SQL，按 `Ctrl+R` 运行选区。没有选区时会执行全部文本。
4. 点击最左侧的「对象」回到表列表。筛选条件、已打开的表和查询都会保留。

<details>
<summary>查看多标签、筛选和数据表格示例</summary>

![在多个已打开的标签之间切换，查看经过筛选的订单数据](docs/images/tabs.png)

两张截图均使用模拟数据。

</details>

## 常用操作

| 任务 | 操作 |
| --- | --- |
| 管理连接 | 按环境分组，直连或使用 SSH 隧道。Windows 可将密码存入凭据管理器。 |
| 查找数据 | 按列排序、组合筛选条件，或用 `Ctrl+F` 查找当前页中的记录。 |
| 编辑数据 | 双击可编辑的单元格，核对原值和新值后提交。支持逐行新增、删除及冲突检查。 |
| 设计表 | 右键选择「设计表」，搜索字段、修改默认值、管理主键和索引，提交前预览 SQL。 |
| 导出 CSV | 导出当前预览，或重新读取整张表。导出全部查询结果会重新执行 SQL。 |
| 切换标签 | `Ctrl+Tab` 切换到下一页，`Ctrl+W` 关闭当前文档，`F8` 在「对象」和上次使用的标签之间切换。 |

### 跨连接复制表

在源库按住 `Ctrl` 或 `Shift` 多选表，按 `Ctrl+C`。选中目标库后按 `Ctrl+V`，核对目标表名，再选「仅结构」或「结构和数据」。

支持 MySQL InnoDB 到 MySQL、SQL Server 到 SQL Server。**复制数据会读取整张表，忽略当前筛选条件。** 每张表单独提交，取消后已完成的表仍会保留。外键、触发器和权限等不会迁移。详见[复制范围和限制](docs/guide.zh-CN.md#跨连接复制表)。

## 从源码构建

开发环境使用 Rust 1.94.1。Windows 需要 Git、Rust MSVC 工具链、Visual Studio C++ 生成工具和 Windows SDK。运行程序需要支持 OpenGL 的显卡驱动。

```powershell
git clone https://github.com/yidashi/QueryDesk.git
cd QueryDesk
cargo build --release --locked
.\target\release\querydesk.exe
```

也可以在 WSL 中交叉编译 Windows 版本，参见[构建和测试说明](docs/guide.zh-CN.md#从源码构建)。

## 使用前请留意

- MySQL 已在临时实例上验证。SQL Server 尚未完成实库验证，建议先用测试库或只读账号试用。
- 表数据每页 200 行。每个查询结果集最多预览 1,000 行，一次执行的结果集共享约 8 MiB 预览空间。较长的值可能被截断。
- 每次执行 SQL 都会使用独立连接。临时表、会话变量和未提交事务不会延续到下一次执行。手写 SQL 会直接运行，请先确认目标数据库和选区。

## 参与开发

运行以下命令检查格式、常规测试和代码质量。需要真实数据库的集成测试默认跳过，请只在可丢弃的测试库上运行。

```sh
cargo fmt --check
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
```

欢迎[反馈问题](https://github.com/yidashi/QueryDesk/issues)或提交 Pull Request。请提供操作系统、数据库版本和复现步骤，并在分享日志或截图前移除凭据、连接信息和业务数据。

## 许可证

QueryDesk 采用 [Apache License 2.0](LICENSE)。版权声明见 [NOTICE](NOTICE)，第三方依赖遵循各自的许可证。
