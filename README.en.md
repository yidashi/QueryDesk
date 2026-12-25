# QueryDesk

[简体中文](README.md) · **English** · [User guide in Chinese](docs/guide.zh-CN.md)

QueryDesk is a desktop client for MySQL and SQL Server built with Rust and egui. Browse tables, run SQL, edit schemas, and copy selected tables between databases in one window.

**0.16.0** · Windows x64 first · Simplified Chinese interface · [Apache-2.0](LICENSE)

![The object list shows table comments. The details pane shows column names, types, and comments.](docs/images/objects.png)

## Explore your first table

1. Click **新建连接** (New connection). Choose the database engine and enter the host, port, username, and password. If you use a jump host, configure **SSH 隧道** (SSH tunnel) and verify its host fingerprint.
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
| Find records | Sort by column, combine filters, or press `Ctrl+F` to search the current page. |
| Edit data | Double-click an editable cell and review the old and new values before applying a change. The grid also supports row inserts, deletes, and conflict checks. |
| Design tables | Right-click a table and choose **设计表** (Design table). Find columns, change defaults, manage primary keys and indexes, and preview SQL before applying changes. |
| Export CSV | Save the current preview or read the entire table again. Exporting all query results reruns the SQL. |
| Navigate tabs | `Ctrl+Tab` moves to the next tab. `Ctrl+W` closes the current document. `F8` switches between Objects and the last active document. |

### Copy tables between connections

Use `Ctrl` or `Shift` to select multiple source tables, then press `Ctrl+C`. Select the destination database, press `Ctrl+V`, and review the target names. Choose **仅结构** (Structure only) or **结构和数据** (Structure and data).

Supported paths are MySQL InnoDB to MySQL and SQL Server to SQL Server. **Copying data reads every row, regardless of the current filters.** Each table commits separately. Canceling leaves completed tables in place. The copy excludes foreign keys, triggers, and permissions. See the [full list of limitations in Chinese](docs/guide.zh-CN.md#跨连接复制表).

## Build from source

Development uses Rust 1.94.1. On Windows, install Git, the Rust MSVC toolchain, Visual Studio C++ Build Tools, and the Windows SDK. The app requires an OpenGL-capable graphics driver.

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

## Before you run a query

- MySQL has been tested against disposable instances. SQL Server still needs testing against a real instance. Start with a test database or a read-only account.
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
