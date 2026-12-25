//! Only accept official, versioned GitHub release assets. No URLs or
//! executable paths supplied by the release JSON are passed to the OS.
use anyhow::{Context, Result, bail, ensure};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    time::Duration,
};

#[cfg(windows)]
#[path = "update/windows.rs"]
mod platform;
#[cfg(target_os = "macos")]
#[path = "update/macos.rs"]
mod platform;

#[cfg(windows)]
pub(crate) use platform::cleanup_after_update;

const API: &str = "https://api.github.com/repos/yidashi/QueryDesk/releases/latest";
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
const LIMIT: u64 = 256 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Package {
    Setup,
    Portable,
    MacArm,
    MacIntel,
}
impl Package {
    pub fn current() -> Option<Self> {
        match (std::env::consts::OS, std::env::consts::ARCH) {
            ("windows", "x86_64") => {
                let exe = std::env::current_exe().ok()?;
                let dir = exe.parent()?;
                if dir.join("Uninstall.exe").is_file()
                    && dirs::data_local_dir().is_some_and(|root| {
                        root.join("Programs/QueryDesk")
                            .canonicalize()
                            .ok()
                            .is_some_and(|p| dir.canonicalize().is_ok_and(|d| d == p))
                    })
                {
                    Some(Self::Setup)
                } else {
                    Some(Self::Portable)
                }
            }
            ("macos", "aarch64") => Some(Self::MacArm),
            ("macos", "x86_64") => Some(Self::MacIntel),
            _ => None,
        }
    }
    fn suffix(self) -> &'static str {
        match self {
            Self::Setup => "Windows-x64-Setup.exe",
            Self::Portable => "Windows-x64-Portable.zip",
            Self::MacArm => "macOS-arm64.dmg",
            Self::MacIntel => "macOS-x86_64.dmg",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Setup => "Windows x64 安装版",
            Self::Portable => "Windows x64 免安装版",
            Self::MacArm => "macOS · Apple 芯片",
            Self::MacIntel => "macOS · Intel",
        }
    }
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    name: String,
    state: String,
    size: u64,
    digest: Option<String>,
}
#[derive(Clone, Debug)]
pub struct Offer {
    pub version: Version,
    pub name: String,
    pub size: u64,
    sha: [u8; 32],
}
impl Release {
    fn select(&self, current: &str, package: Package) -> Result<Option<Offer>> {
        ensure!(!self.draft && !self.prerelease, "该版本不是正式版");
        let version = Version::parse(self.tag_name.strip_prefix('v').context("版本标签无效")?)?;
        ensure!(
            version.pre.is_empty() && version.build.is_empty(),
            "版本标签无效"
        );
        if version <= Version::parse(current)? {
            return Ok(None);
        }
        let name = format!("QueryDesk-{version}-{}", package.suffix());
        let asset = self
            .assets
            .iter()
            .find(|a| a.name == name && a.state == "uploaded")
            .context("新版本尚未提供适用的安装包，请稍后再试")?;
        ensure!((1..=LIMIT).contains(&asset.size), "安装包大小异常");
        let mut sha = [0; 32];
        let digest = asset
            .digest
            .as_deref()
            .and_then(|d| d.strip_prefix("sha256:"))
            .context("GitHub 未提供 SHA-256 校验值")?;
        hex::decode_to_slice(digest, &mut sha).context("SHA-256 校验值无效")?;
        Ok(Some(Offer {
            version,
            name,
            size: asset.size,
            sha,
        }))
    }
}

fn get(url: &str, seconds: u64) -> Result<impl Read> {
    // Reuse the provider selected by the database drivers without changing process defaults.
    #[allow(deprecated)]
    let tls = ureq::tls::TlsConfig::builder()
        .unversioned_rustls_crypto_provider(std::sync::Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .build();
    let agent = ureq::Agent::config_builder()
        .tls_config(tls)
        .https_only(true)
        .max_redirects(5)
        .timeout_connect(Some(Duration::from_secs(12)))
        .timeout_global(Some(Duration::from_secs(seconds)))
        .user_agent(concat!("QueryDesk/", env!("CARGO_PKG_VERSION")))
        .build()
        .new_agent();
    let response = match agent.get(url).call() {
        Ok(r) => r,
        Err(ureq::Error::StatusCode(403 | 429)) => bail!("GitHub 暂时限制访问，请稍后再试"),
        Err(e) => bail!("无法访问 GitHub，请检查网络或代理设置。{e}"),
    };
    ensure!(response.status().as_u16() == 200, "GitHub 返回了异常状态");
    Ok(response.into_body().into_reader())
}

fn latest() -> Result<Release> {
    let mut data = Vec::new();
    get(API, 25)?.take(1024 * 1024 + 1).read_to_end(&mut data)?;
    ensure!(data.len() <= 1024 * 1024, "版本信息过大");
    serde_json::from_slice(&data).context("无法读取 GitHub 版本信息")
}
pub fn check(package: Package) -> Result<Option<Offer>> {
    latest()?.select(CURRENT, package)
}
impl Offer {
    fn url(&self) -> String {
        format!(
            "https://github.com/yidashi/QueryDesk/releases/download/v{}/{}",
            self.version, self.name
        )
    }
    fn fetch(&self, dest: impl Write, progress: impl FnMut(u64) -> bool) -> Result<()> {
        verified_copy(get(&self.url(), 600)?, dest, self, progress)
    }
    pub fn download(
        &self,
        package: Package,
        progress: impl FnMut(u64) -> bool,
    ) -> Result<Prepared> {
        let folder = tempfile::Builder::new()
            .prefix("QueryDesk-update-")
            .tempdir()?;
        let path = folder.path().join(&self.name);
        let mut file = std::fs::File::create_new(&path)?;
        self.fetch(&mut file, progress)?;
        file.sync_all()?;
        drop(file);
        #[cfg(any(windows, target_os = "macos"))]
        {
            platform::prepare(folder, &path, self, package)
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            let _ = package;
            bail!("此系统暂不支持安装更新")
        }
    }
}

fn verified_copy(
    mut source: impl Read,
    mut dest: impl Write,
    offer: &Offer,
    mut progress: impl FnMut(u64) -> bool,
) -> Result<()> {
    let mut sha = Sha256::new();
    let mut total = 0;
    let mut buf = [0; 65536];
    loop {
        ensure!(progress(total), "下载已取消");
        let n = source.read(&mut buf).context("下载中断")?;
        if n == 0 {
            break;
        }
        total += n as u64;
        ensure!(total <= offer.size, "下载内容超出预期大小");
        sha.update(&buf[..n]);
        dest.write_all(&buf[..n])?;
    }
    ensure!(total == offer.size, "安装包下载不完整");
    ensure!(
        <[u8; 32]>::from(sha.finalize()) == offer.sha,
        "SHA-256 校验失败，已停止安装"
    );
    Ok(())
}

#[cfg(any(windows, target_os = "macos"))]
pub use platform::Prepared;
#[cfg(not(any(windows, target_os = "macos")))]
pub struct Prepared;
#[cfg(not(any(windows, target_os = "macos")))]
impl Prepared {
    pub fn install(self) -> Result<()> {
        bail!("此系统暂不支持安装更新")
    }
}
#[cfg(test)]
mod tests;
