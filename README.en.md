# QueryDesk

[简体中文](README.md) · **English** · [User guide in Chinese](docs/guide.zh-CN.md)

QueryDesk is a desktop client for MySQL, SQL Server, PostgreSQL, SQLite, and MariaDB built with Rust and egui. Browse tables, run SQL, edit schemas, and copy selected tables between databases in one window.

**0.20.7** · Windows x64 / macOS · Simplified Chinese interface · [Apache-2.0](LICENSE)

## Download

**Upgrading to 0.20.7?** In earlier 0.20.x versions, open **帮助 → 检查更新** (Help → Check for updates). In 0.19.2 or earlier, save your work, quit QueryDesk and install this release manually.

| Platform | Installer | How to start |
| --- | --- | --- |
| Windows x64 | [Setup](https://github.com/yidashi/QueryDesk/releases/download/v0.20.7/QueryDesk-0.20.7-Windows-x64-Setup.exe) · [Portable ZIP](https://github.com/yidashi/QueryDesk/releases/download/v0.20.7/QueryDesk-0.20.7-Windows-x64-Portable.zip) | Run the installer or extract the ZIP and start `QueryDesk.exe`. |
| Mac with Apple silicon | [ARM64 DMG](https://github.com/yidashi/QueryDesk/releases/download/v0.20.7/QueryDesk-0.20.7-macOS-arm64.dmg) | Open the disk image and drag QueryDesk to Applications. |
| Mac with Intel processor | [Intel DMG](https://github.com/yidashi/QueryDesk/releases/download/v0.20.7/QueryDesk-0.20.7-macOS-x86_64.dmg) | Open the disk image and drag QueryDesk to Applications. |

[Release notes](https://github.com/yidashi/QueryDesk/releases/tag/v0.20.7) · [SHA-256 checksums](https://github.com/yidashi/QueryDesk/releases/download/v0.20.7/SHA256SUMS.txt) · Windows builds are unsigned. Mac apps are ad hoc signed and have not been notarized by Apple. Persistent password storage is available only on Windows.

### Check for updates

Open **帮助 → 检查更新** (Help → Check for updates), then choose **下载更新** (Download). QueryDesk downloads a matching stable release from GitHub and verifies its size and SHA-256. Save your work before choosing **退出并安装** (Quit and install).

- Windows Setup opens the installer. The desktop shortcut option is selected by default on the final page. The portable edition replaces `QueryDesk.exe` in place and restarts.
- On Mac, run `QueryDesk.app` from a writable Applications folder. QueryDesk checks the bundle identifier, architecture, version and code signature before replacing the app and reopening it.
- **启动时检查更新** (Check at startup) is off by default. Enabling it shows a notification only. You still choose when to download and install.

### Windows Server and Remote Desktop

QueryDesk targets Windows Server 2019 and later with Desktop Experience (x64). Use the Windows x64 packages above. Server Core is unsupported.

- A user confirmed that QueryDesk launched in WARP mode on Windows Server 2019 through JumpServer. Server 2022 and 2025 are expected to work but have not been tested.
- QueryDesk selects WARP software rendering for detected remote sessions and falls back to it if hardware rendering fails locally. Look for “WARP” in the title bar.
- To force software rendering, open `QueryDesk-Software.cmd` in the extracted ZIP, choose “QueryDesk (软件渲染)” in the Start menu, or run `.\QueryDesk.exe --software` from the app folder. Check `%LOCALAPPDATA%\QueryDesk\startup.log` for startup diagnostics.

![The object list shows table comments. The details pane shows column names, types, and comments.](docs/images/objects.png)

## Choose a database

| Database | Connection |
| --- | --- |
| MySQL / MariaDB | Select the matching engine. Both default to TCP port 3306. |
| SQL Server | Use SQL authentication and the instance TCP port, usually 1433. |
| PostgreSQL 12+ | Port 5432. The initial database defaults to `postgres`. Tables are grouped by database and identified by schema and name. |
| SQLite | Open an existing local database by absolute path. Windows also has a file picker. No server or password is required. |

All five engines support browsing, queries, filtering, sorting, CSV exports, and edits on eligible tables. You can also design tables visually and copy multiple tables between connections of the same type. Choose a destination schema in PostgreSQL or copy between existing SQLite files.

## Explore your first table

1. Click **新建连接** (New connection). Choose the database engine. For a server connection, enter the host, port, username, and password. If you use a jump host, configure **SSH 隧道** (SSH tunnel) and verify its host fingerprint.
2. Test the connection, connect, and double-click a database in the sidebar. Search by table name in **对象** (Objects). Click a table to see its columns, types, and comments.
3. Double-click a table to browse its rows. Press `Ctrl+Q` to open a query with a `SELECT` statement for that table. Select some SQL and press `Ctrl+R` to run it. With no selection, the entire script runs.
4. Click the pinned **对象** tab to return to the list. Your table filter, open tables, and queries stay in place.

<details>
<summary>See the data grid with multiple tabs and filters</summary>

![A filtered list of orders with several tables and a query open in separate tabs](docs/images/tabs.png)

Both screenshots use sample data.

</details>

## Common tasks

| Task | How it works |
| --- | --- |
| Manage connections | Group connections by environment. Connect directly or through SSH. On Windows, you can save passwords in Credential Manager. |
| Duplicate a connection | Right-click a connection and choose **复制连接**. Adjust the draft and save it. Passwords are omitted. To change the database type, start a new connection. |
| Find records | Sort by column, combine filters, or press `Ctrl+F` to search the current page. |
| Edit data | Double-click an editable cell and review the old and new values before applying a change. The grid also supports row inserts, deletes, and conflict checks. |
| Copy SQL | In a table, Shift-click row numbers for a range or Ctrl-click (⌘ on Mac) for individual rows. Right-click to copy one INSERT or UPDATE per row. Updates use the primary key. |
| Design tables | Right-click a table and choose **设计表** (Design table). Find columns, change defaults, manage primary keys and indexes, and preview SQL before applying changes. |
| Export CSV | Save the current preview or read the entire table again. Exporting all query results reruns the SQL. |
| Navigate tabs | `Ctrl+Tab` moves to the next tab. `Ctrl+W` closes the current document. `F8` switches between Objects and the last active document. |

If the connection list is empty, click **重新加载连接** (Reload connections). Hover over the connection count in the status bar to see the configuration file path.

### Copy tables between connections

Use `Ctrl` or `Shift` to select multiple source tables, then press `Ctrl+C`. Select the destination database, press `Ctrl+V`, and review the target names. Choose **仅结构** (Structure only) or **结构和数据** (Structure and data).

Choose the same engine on both ends. MySQL and MariaDB require InnoDB source tables. **Copying data reads every row, regardless of the current filters.** Each table commits separately. Canceling leaves completed tables in place. The copy excludes foreign keys, triggers, and permissions. See the [full list of limitations in Chinese](docs/guide.zh-CN.md#跨连接复制表).

## Build from source

Development uses Rust 1.94.1. On Windows, install Git, the Rust MSVC toolchain, Visual Studio C++ Build Tools, and the Windows SDK. Windows uses Direct3D 11. macOS and Linux use OpenGL.

```powershell
git clone https://github.com/yidashi/QueryDesk.git
cd QueryDesk
cargo build --release --locked
.\target\release\querydesk.exe
```

To cross-compile from WSL, install MinGW-w64 with `windres`, then run the following commands in the repository.

```sh
rustup target add x86_64-pc-windows-gnu
cargo build --release --locked --target x86_64-pc-windows-gnu
```

The Windows binary is at `target/x86_64-pc-windows-gnu/release/querydesk.exe`.

On macOS, install Xcode Command Line Tools and Rust, then run `cargo run --release --locked` in the repository. To build a DMG, set `MACOSX_DEPLOYMENT_TARGET=12.0` in the environment, run `cargo build --release --locked`, then `bash packaging/macos.sh`.

## Before you run a query

- MySQL, PostgreSQL, and MariaDB have been tested against disposable instances. SQLite has been tested with temporary files. SQL Server still needs testing against a real instance. Start with a test database or a read-only account.
- Tables load 200 rows per page. Query previews show up to 1,000 rows per result set and share about 8 MiB across all result sets in a single run. Long values may be truncated.
- Each run uses a separate connection. Temporary tables, session variables, and uncommitted transactions do not carry over. SQL runs directly, so check the target database and selected text first.

## Contributing

Run the following checks before submitting a change. Database integration tests are skipped by default. Only run them against disposable databases.

```sh
cargo fmt --check
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
```

[Open an issue](https://github.com/yidashi/QueryDesk/issues) or send a pull request. Include your operating system, database version, and steps to reproduce the problem. Remove credentials, connection details, and business data from logs and screenshots before sharing them.

## License

QueryDesk is licensed under the [Apache License 2.0](LICENSE). See [NOTICE](NOTICE) for attribution. Third-party dependencies retain their own licenses.
