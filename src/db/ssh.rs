//! One SSH direct-tcpip channel per database socket. No shell or remote commands.
use super::*;
use russh::{
    client,
    keys::{HashAlg, PrivateKeyWithHashAlg, PublicKeyOrCertificate, load_secret_key},
};
use std::{
    net::Ipv4Addr,
    sync::{Arc, OnceLock},
    time::Duration,
};
use tokio::{net::TcpListener, task::JoinHandle, time::timeout};
use zeroize::Zeroizing;

struct HostCheck {
    expected: String,
    seen: Arc<OnceLock<String>>,
}
impl client::Handler for HostCheck {
    type Error = russh::Error;
    async fn check_server_key(
        &mut self,
        key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let pin = key.public_key().fingerprint(HashAlg::Sha256).to_string();
        let trusted = pin == self.expected;
        let _ = self.seen.set(pin);
        Ok(trusted)
    }
}

async fn handshake(
    ssh: &Ssh,
    expected: String,
    seen: Arc<OnceLock<String>>,
) -> Result<client::Handle<HostCheck>> {
    let mut config = client::Config::default();
    config.keepalive_interval = Some(Duration::from_secs(30));
    client::connect(
        Arc::new(config),
        (ssh.host.trim(), ssh.port),
        HostCheck { expected, seen },
    )
    .await
    .context("SSH 握手失败，请检查主机、端口与服务器设置")
}

pub(super) async fn probe(ssh: &Ssh) -> Result<String> {
    ssh.validate_host()?;
    // An empty expected key deliberately rejects the handshake before authentication.
    let seen = Arc::new(OnceLock::new());
    let result = timeout(
        Duration::from_secs(12),
        handshake(ssh, String::new(), seen.clone()),
    )
    .await
    .context("获取 SSH 指纹超时")?;
    if let Some(pin) = seen.get() {
        return Ok(pin.clone());
    }
    result?;
    anyhow::bail!("服务器未返回 SSH 主机指纹")
}

pub(super) struct Tunnel {
    pub port: u16,
    task: JoinHandle<()>,
}
impl Drop for Tunnel {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub(super) async fn open(p: &Profile) -> Result<Option<Tunnel>> {
    if !p.ssh.enabled {
        return Ok(None);
    }
    p.ssh.validate(&p.ssh_secret)?;
    timeout(Duration::from_secs(25), forward(p))
        .await
        .context("建立 SSH 隧道超时")?
        .map(Some)
}

async fn forward(p: &Profile) -> Result<Tunnel> {
    let ssh = &p.ssh;
    let seen = Arc::new(OnceLock::new());
    let result = handshake(ssh, ssh.fingerprint.clone(), seen.clone()).await;
    ensure!(
        seen.get().is_none_or(|pin| pin == &ssh.fingerprint),
        "SSH 主机指纹已变化，已停止连接。请向管理员核实后再更新指纹"
    );
    let mut session = result?;
    let auth = if ssh.private_key {
        let file = ssh.key_file.clone();
        let phrase = Zeroizing::new(p.ssh_secret.clone());
        let key = tokio::task::spawn_blocking(move || {
            load_secret_key(file, (!phrase.is_empty()).then_some(phrase.as_str()))
        })
        .await?
        .map_err(|_| anyhow::anyhow!("无法读取 SSH 私钥，请检查文件路径、格式和口令"))?;
        let hash = if key.algorithm().is_rsa() {
            session.best_supported_rsa_hash().await?.flatten()
        } else {
            None
        };
        session
            .authenticate_publickey(&ssh.user, PrivateKeyWithHashAlg::new(Arc::new(key), hash))
            .await
    } else {
        session
            .authenticate_password(&ssh.user, &p.ssh_secret)
            .await
    }
    .context("SSH 身份验证失败")?;
    ensure!(auth.success(), "SSH 登录被拒绝，请检查用户名和验证方式");
    let mut channel = session
        .channel_open_direct_tcpip(&p.host, u32::from(p.port), "127.0.0.1", 0)
        .await
        .context("SSH 转发失败，请检查服务器转发权限与数据库地址")?
        .into_stream();
    // Both drivers keep the original database hostname for TLS verification.
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let port = listener.local_addr()?.port();
    let task = tokio::spawn(async move {
        let _session = session;
        if let Ok((mut socket, _)) = listener.accept().await {
            drop(listener);
            let _ = socket.set_nodelay(true);
            let _ = tokio::io::copy_bidirectional(&mut socket, &mut channel).await;
        }
    });
    Ok(Tunnel { port, task })
}
