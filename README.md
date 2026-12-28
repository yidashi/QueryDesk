# QueryDesk

**简体中文** · [English](README.en.md) · [使用手册](docs/guide.zh-CN.md)

QueryDesk 是用 Rust 和 egui 开发的桌面数据库客户端，支持 MySQL、SQL Server、PostgreSQL、SQLite 和 MariaDB。你可以在一个窗口里查表、写 SQL、修改表结构，也可以把选中的表复制到另一个数据库。

**0.20.7** · Windows x64 / macOS · 简体中文界面 · [Apache-2.0](LICENSE)

## 下载安装

**升级到 0.20.7**　使用 0.20.x 旧版时，打开「帮助 → 检查更新」。使用 0.19.2 或更早版本时，请先保存查询、退出旧版，再手动安装本版。

| 平台 | 下载 | 如何启动 |
| --- | --- | --- |
| Windows x64 | [安装版](https://github.com/yidashi/QueryDesk/releases/download/v0.20.7/QueryDesk-0.20.7-Windows-x64-Setup.exe) · [免安装 ZIP](https://github.com/yidashi/QueryDesk/releases/download/v0.20.7/QueryDesk-0.20.7-Windows-x64-Portable.zip) | 运行安装程序，或解压后双击 `QueryDesk.exe`。 |
| Mac · Apple 芯片（M 系列） | [ARM64 版 DMG](https://github.com/yidashi/QueryDesk/releases/download/v0.20.7/QueryDesk-0.20.7-macOS-arm64.dmg) | 打开磁盘映像，将 QueryDesk 拖入「应用程序」。 |
| Mac · Intel 芯片 | [Intel 版 DMG](https://github.com/yidashi/QueryDesk/releases/download/v0.20.7/QueryDesk-0.20.7-macOS-x86_64.dmg) | 打开磁盘映像，将 QueryDesk 拖入「应用程序」。 |

[版本说明](https://github.com/yidashi/QueryDesk/releases/tag/v0.20.7) · [SHA-256 校验值](https://github.com/yidashi/QueryDesk/releases/download/v0.20.7/SHA256SUMS.txt) · Windows 程序未做发布者签名。Mac 应用使用临时签名，未经 Apple 公证。记住密码仅支持 Windows。

### 检查更新

打开「帮助 → 检查更新」，选择「下载更新」。QueryDesk 会从 GitHub Releases 下载与当前平台和安装方式匹配的正式版，核对文件大小和 SHA-256。确认保存工作后，点击「退出并安装」。

- Windows 安装版会打开安装向导。完成页默认勾选「创建桌面快捷方式」，可取消。免安装版会替换当前文件夹中的 `QueryDesk.exe` 并重启。
- Mac 请从可写的「应用程序」目录启动 `QueryDesk.app`。程序会核对应用标识、架构、版本及签名，再替换应用并重新启动。
- 「启动时检查更新」默认关闭。开启后只会提示新版，下载和安装均需手动确认。详见[更新与排查](docs/guide.zh-CN.md#检查更新)。

### Windows Server 和远程桌面

**适用环境**　Windows Server 2019 及更高版本的 x64 桌面体验版，使用上方的 Windows x64 安装包。Server Core 不在支持范围内。

- 在 Windows Server 2019 上，已有通过 JumpServer 远程启动并进入 WARP 模式的反馈。Server 2022 和 2025 预期兼容，尚未实测。
- 程序检测到远程桌面时自动使用 WARP 软件渲染，本地硬件渲染失败时也会切换到 WARP。标题栏显示「WARP」即可确认。
- 如需手动启用，双击免安装版中的 `QueryDesk-Software.cmd`，或在程序目录运行 `.\QueryDesk.exe --software`。安装版可从开始菜单选择「QueryDesk (软件渲染)」。[启动排查](docs/guide.zh-CN.md#远程桌面启动排查)

![在对象列表中查看表注释，右侧显示选中表的字段、类型和注释](docs/images/objects.png)

## 选择数据库

| 数据库 | 连接方式 |
| --- | --- |
| MySQL / MariaDB | 选择对应的数据库类型，默认端口均为 3306。 |
| SQL Server | 使用数据库账号和实例的 TCP 端口，默认 1433。 |
| PostgreSQL 12+ | 默认端口 5432，初始数据库留空时使用 `postgres`，表名包含所属架构。 |
| SQLite | 填写已有本地数据库文件的绝对路径，Windows 也可点击「浏览」选取文件，无需服务器和密码。 |

五种数据库都支持浏览、查询、筛选、排序、CSV 导出、可视化表设计和同类型连接之间的多表复制。符合条件的表可直接编辑数据。PostgreSQL 可指定目标架构，SQLite 可在两个已有文件间复制。

## 从一张表开始

1. 点击「新建连接」，选择数据库类型。连接服务器时填写主机、端口、用户名和密码。需要经过跳板机时，在「SSH 隧道」中配置并核对主机指纹。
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
| 复制连接 | 右键连接选择「复制连接」，调整名称和配置后保存。副本不带密码。数据库类型在创建和编辑时锁定，需要更换类型请新建连接。 |
| 查找数据 | 按列排序、组合筛选条件，或用 `Ctrl+F` 查找当前页中的记录。 |
| 编辑数据 | 双击可编辑的单元格，核对原值和新值后提交。支持逐行新增、删除及冲突检查。 |
| 复制 SQL | 在表数据页按住 Shift 连选或按住 Ctrl（Mac 用 ⌘）点行号多选，右键复制为 INSERT 或 UPDATE。每行生成一条语句，UPDATE 按主键定位。 |
| 设计表 | 右键选择「设计表」，搜索字段、修改默认值、管理主键和索引，提交前预览 SQL。 |
| 导出 CSV | 导出当前预览，或重新读取整张表。导出全部查询结果会重新执行 SQL。 |
| 切换标签 | `Ctrl+Tab` 切换到下一页，`Ctrl+W` 关闭当前文档，`F8` 在「对象」和上次使用的标签之间切换。 |

列表为空时可在导航窗格点击「重新加载连接」。将鼠标悬停在底部连接数量上可查看当前配置文件路径。

### 跨连接复制表

在源库按住 `Ctrl` 或 `Shift` 多选表，按 `Ctrl+C`。选中目标库后按 `Ctrl+V`，核对目标表名，再选「仅结构」或「结构和数据」。

源和目标必须选择相同的数据库类型，MySQL 和 MariaDB 要求源表使用 InnoDB。**复制数据会读取整张表，忽略当前筛选条件。** 每张表单独提交，取消后已完成的表仍会保留。外键、触发器和权限等不会迁移。详见[复制范围和限制](docs/guide.zh-CN.md#跨连接复制表)。

## 从源码构建

开发环境使用 Rust 1.94.1。Windows 需要 Git、Rust MSVC 工具链、Visual Studio C++ 生成工具和 Windows SDK。Windows 使用 Direct3D 11，macOS 和 Linux 使用 OpenGL。

```powershell
git clone https://github.com/yidashi/QueryDesk.git
cd QueryDesk
cargo build --release --locked
.\target\release\querydesk.exe
```

也可以在 WSL 中交叉编译 Windows 版本，参见[构建和测试说明](docs/guide.zh-CN.md#从源码构建)。

在 macOS 上安装 Xcode 命令行工具和 Rust 后，在仓库目录执行 `cargo run --release --locked`。如需生成 DMG，请先设置环境变量 `MACOSX_DEPLOYMENT_TARGET=12.0`，再依次执行 `cargo build --release --locked` 和 `bash packaging/macos.sh`。

## 使用前请留意

- MySQL、PostgreSQL 和 MariaDB 已在临时实例上验证，SQLite 已通过临时文件测试。SQL Server 尚未完成实库验证，建议先用测试库或只读账号试用。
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
