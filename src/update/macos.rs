use super::*;
use std::{
    ffi::CString,
    fs,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::TempDir;

pub struct Prepared {
    stage: TempDir,
    current: PathBuf,
}

pub(super) fn prepare(
    _folder: TempDir,
    path: &Path,
    offer: &Offer,
    kind: Package,
) -> Result<Prepared> {
    let exe = std::env::current_exe()?;
    let app = exe.ancestors().nth(3).context("找不到应用程序包")?;
    ensure!(
        app.ends_with("QueryDesk.app")
            && app.join("Contents/MacOS/querydesk") == exe
            && !app.starts_with("/Volumes")
            && !app
                .components()
                .any(|c| c.as_os_str() == "AppTranslocation"),
        "请先将 QueryDesk 拖入「应用程序」，从那里启动后再更新"
    );
    stage(path, app, &offer.version, kind)
}

// Copy and validate while the current app is still running. Only the final
// directory exchange needs to run on the UI thread after confirmation.
fn stage(path: &Path, app: &Path, version: &Version, kind: Package) -> Result<Prepared> {
    let parent = app.parent().context("找不到应用程序目录")?;
    let stage = tempfile::Builder::new()
        .prefix(".QueryDesk-")
        .tempdir_in(parent)
        .context("应用程序目录不可写，请将 QueryDesk 安装到个人「应用程序」目录")?;
    let mount = tempfile::tempdir()?;
    let status = Command::new("/usr/bin/hdiutil")
        .args(["attach", "-nobrowse", "-readonly", "-mountpoint"])
        .arg(mount.path())
        .arg(path)
        .output()?;
    ensure!(status.status.success(), "无法挂载更新磁盘映像");
    let bundle = stage.path().join("QueryDesk.app");
    let copy = Command::new("/usr/bin/ditto")
        .arg(mount.path().join("QueryDesk.app"))
        .arg(&bundle)
        .status();
    let detach = Command::new("/usr/bin/hdiutil")
        .arg("detach")
        .arg(mount.path())
        .output();
    if !detach.is_ok_and(|o| o.status.success()) {
        let _ = mount.keep();
        bail!("无法卸载更新磁盘映像，请在访达中推出后重试");
    }
    ensure!(copy?.success(), "复制应用程序失败");
    for sub in [
        "",
        "Contents",
        "Contents/MacOS",
        "Contents/MacOS/querydesk",
        "Contents/Info.plist",
    ] {
        let file = if sub.is_empty() {
            bundle.clone()
        } else {
            bundle.join(sub)
        };
        ensure!(!fs::symlink_metadata(file)?.is_symlink(), "更新包结构异常");
    }
    let info = bundle.join("Contents/Info.plist");
    for (key, want) in [
        (
            "CFBundleIdentifier",
            "io.github.yidashi.QueryDesk".to_string(),
        ),
        ("CFBundleShortVersionString", version.to_string()),
        ("CFBundleExecutable", "querydesk".to_string()),
    ] {
        let read = Command::new("/usr/bin/plutil")
            .args(["-extract", key, "raw", "-o", "-"])
            .arg(&info)
            .output()?;
        ensure!(
            read.status.success() && String::from_utf8_lossy(&read.stdout).trim() == want,
            "应用程序标识或版本不匹配"
        );
    }
    let arch = if kind == Package::MacArm {
        "arm64"
    } else {
        "x86_64"
    };
    // Inspect the Mach-O header directly so users do not need Xcode tools.
    let mut header = [0; 8];
    fs::File::open(bundle.join("Contents/MacOS/querydesk"))?.read_exact(&mut header)?;
    let cpu = u32::from_le_bytes(header[4..].try_into()?);
    ensure!(
        header[..4] == [0xcf, 0xfa, 0xed, 0xfe]
            && cpu
                == if arch == "arm64" {
                    0x100000c
                } else {
                    0x1000007
                },
        "Mac 处理器架构不匹配"
    );
    ensure!(
        Command::new("/usr/bin/codesign")
            .args(["--verify", "--deep", "--strict"])
            .arg(&bundle)
            .status()?
            .success(),
        "Mac 应用签名校验失败"
    );
    Ok(Prepared {
        stage,
        current: app.to_owned(),
    })
}

fn swap(a: &Path, b: &Path) -> Result<()> {
    let a = CString::new(a.as_os_str().as_bytes())?;
    let b = CString::new(b.as_os_str().as_bytes())?;
    // SAFETY: both paths are live, nul-terminated and on the same volume.
    if unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_SWAP) } != 0 {
        return Err(std::io::Error::last_os_error()).context("无法替换应用程序");
    }
    Ok(())
}

impl Prepared {
    pub fn install(self) -> Result<()> {
        self.replace(|path| {
            ensure!(
                Command::new("/usr/bin/open")
                    .arg("-n")
                    .arg(path)
                    .status()?
                    .success(),
                "无法打开新版 QueryDesk"
            );
            Ok(())
        })
    }
    fn replace(self, launch: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
        let backup = self.stage.path().join("QueryDesk.app");
        swap(&self.current, &backup)?;
        if let Err(err) = launch(&self.current) {
            if swap(&self.current, &backup).is_err() {
                let _ = self.stage.keep();
                bail!("{err}。请从 {} 恢复旧版", backup.display());
            }
            return Err(err);
        }
        Ok(())
    }
}

#[test]
#[ignore = "Requires a freshly packaged DMG on the native Mac runner"]
fn mac_install_fixture() -> Result<()> {
    let root = tempfile::tempdir()?;
    let app = root.path().join("QueryDesk.app");
    fs::create_dir(&app)?;
    fs::write(app.join("old"), b"old")?;
    let kind = Package::current().unwrap();
    let dmg = PathBuf::from(format!("dist/QueryDesk-{CURRENT}-{}", kind.suffix()));
    for success in [false, true] {
        let prepared = stage(&dmg, &app, &Version::parse(CURRENT)?, kind)?;
        let result = prepared.replace(|p| {
            assert!(p.join("Contents/MacOS/querydesk").is_file());
            ensure!(success, "simulated launch error");
            Ok(())
        });
        assert_eq!(result.is_ok(), success);
        assert_eq!(app.join("old").exists(), !success);
    }
    Ok(())
}
