use super::*;
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::TempDir;

pub enum Prepared {
    Setup(TempDir, PathBuf),
    Portable { dir: TempDir, current: PathBuf },
}

pub(super) fn prepare(folder: TempDir, path: &Path, _: &Offer, kind: Package) -> Result<Prepared> {
    if kind == Package::Setup {
        return Ok(Prepared::Setup(folder, path.to_owned()));
    }
    let current = std::env::current_exe()?;
    ensure!(
        current
            .file_name()
            .is_some_and(|s| s.eq_ignore_ascii_case("QueryDesk.exe")),
        "请使用官方免安装版 QueryDesk.exe 进行原位更新"
    );
    portable(path, current)
}

fn portable(path: &Path, current: PathBuf) -> Result<Prepared> {
    let dir = tempfile::Builder::new()
        .prefix(".querydesk-")
        .tempdir_in(current.parent().context("无法确定程序目录")?)
        .context("请将免安装版放在可写的文件夹中")?;
    let mut archive = zip::ZipArchive::new(fs::File::open(path)?)?;
    // Never unpack archive paths into the application directory.
    let mut entry = archive.by_name("QueryDesk.exe")?;
    let size = entry.size();
    ensure!(
        entry.is_file() && !entry.is_symlink() && (1..=LIMIT).contains(&size),
        "免安装包内容异常"
    );
    let mut out = fs::File::create_new(dir.path().join("QueryDesk.exe"))?;
    let count = io::copy(&mut entry.by_ref().take(LIMIT + 1), &mut out)?;
    ensure!(size == count, "程序文件不完整");
    out.sync_all()?;
    Ok(Prepared::Portable { dir, current })
}

impl Prepared {
    pub fn install(self) -> Result<()> {
        match self {
            Self::Setup(dir, path) => {
                Command::new(&path)
                    .current_dir(dir.path())
                    .spawn()
                    .context("无法启动安装程序")?;
                // NSIS still needs its source until the wizard exits.
                let _ = dir.keep();
                Ok(())
            }
            Self::Portable { dir, current } => {
                let stash = dir
                    .path()
                    .file_name()
                    .context("找不到更新暂存目录")?
                    .to_owned();
                replace(dir, &current, |path| {
                    let mut cmd = Command::new(path);
                    cmd.env(STASH, &stash);
                    if std::env::args_os().any(|s| s == "--software") {
                        cmd.arg("--software");
                    }
                    cmd.spawn().context("无法启动新版 QueryDesk")?;
                    Ok(())
                })
            }
        }
    }
}
const STASH: &str = "QUERYDESK_UPDATE_STASH";
const OLD: &str = "QueryDesk.previous.exe";

// Windows keeps the mapped executable locked until the old process exits.
// Only the replacement's first successful frame triggers this cleanup.
pub(crate) fn cleanup_after_update() {
    let Ok(name) = std::env::var(STASH) else {
        return;
    };
    if !name
        .strip_prefix(".querydesk-")
        .is_some_and(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_alphanumeric()))
    {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let Some(parent) = exe.parent() else { return };
    let stash = parent.join(name);
    std::thread::spawn(move || {
        use std::os::windows::fs::MetadataExt;
        for _ in 0..40 {
            let Ok(meta) = fs::symlink_metadata(&stash) else {
                return;
            };
            // Never traverse reparse points (including directory junctions).
            if !meta.is_dir() || meta.file_attributes() & 0x400 != 0 {
                return;
            }
            match fs::remove_file(stash.join(OLD)) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(_) => {
                    std::thread::sleep(Duration::from_millis(250));
                    continue;
                }
            }
            let _ = fs::remove_dir(stash);
            break;
        }
    });
}
fn replace(dir: TempDir, current: &Path, launch: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
    let backup = dir.path().join(OLD);
    fs::rename(current, &backup).context("无法移动旧版，请检查目录权限或其他运行中的窗口")?;
    let new = dir.path().join("QueryDesk.exe");
    let result = fs::rename(&new, current)
        .context("无法写入新版程序")
        .and_then(|()| launch(current));
    if let Err(error) = result {
        if !new.exists() {
            let _ = fs::rename(current, &new);
        }
        if fs::rename(&backup, current).is_err() {
            let _ = dir.keep();
            bail!("{error}。请从 {} 恢复原版", backup.display());
        }
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn portable_update_rolls_back_on_launch_failure() -> Result<()> {
        let root = tempfile::tempdir()?;
        let exe = root.path().join("QueryDesk.exe");
        fs::write(&exe, b"old")?;
        for success in [false, true] {
            let temp = tempfile::tempdir_in(root.path())?;
            fs::write(temp.path().join("QueryDesk.exe"), b"new")?;
            let result = replace(temp, &exe, |path| {
                assert_eq!(fs::read(path)?, b"new");
                ensure!(success, "simulated failure");
                Ok(())
            });
            assert_eq!(result.is_ok(), success);
            assert_eq!(fs::read(&exe)?, if success { b"new" } else { b"old" });
        }
        Ok(())
    }

    #[test]
    #[ignore = "Uses an existing portable release ZIP with a disposable test directory"]
    fn portable_fixture() -> Result<()> {
        let root = tempfile::tempdir()?;
        let exe = root.path().join("QueryDesk.exe");
        fs::write(&exe, b"old")?;
        let archive = std::env::var_os("QD_TEST_ZIP").unwrap();
        let Prepared::Portable { dir, .. } = portable(Path::new(&archive), exe.clone())? else {
            unreachable!()
        };
        replace(dir, &exe, |file| {
            let mut header = [0; 2];
            fs::File::open(file)?.read_exact(&mut header)?;
            ensure!(&header == b"MZ", "missing PE header");
            Ok(())
        })?;
        Ok(())
    }

    #[test]
    #[ignore = "Requires a disposable copy of this test executable and QD_TEST_ZIP"]
    fn portable_running_fixture() -> Result<()> {
        let exe = std::env::current_exe()?;
        ensure!(
            exe.file_name().unwrap() == "qd-update-probe.exe",
            "run an isolated copy of the test binary"
        );
        let archive = std::env::var_os("QD_TEST_ZIP").context("missing QD_TEST_ZIP")?;
        portable(Path::new(&archive), exe)?.install()
    }
}
