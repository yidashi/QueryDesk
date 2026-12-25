use querydesk::{db::run, model::*};
use std::env;

#[test]
fn ssh_is_opt_in_and_secrets_never_enter_config() {
    let mut p: Profile = serde_json::from_str(r#"{"host":"db.test"}"#).unwrap();
    assert!(!p.ssh.enabled);
    assert_eq!(p.ssh.port, 22);
    let old = p.clone();
    p.password = "private-db".into();
    p.ssh_secret = "private-ssh".into();
    p.ssh.enabled = true;
    p.ssh.host = "jump.test".into();
    p.ssh.fingerprint = "SHA256:test".into();
    assert!(!p.same_server(&old));
    let json = serde_json::to_string(&p).unwrap();
    assert!(!json.contains("private-"));
    let mut saved: Profile = serde_json::from_str(&json).unwrap();
    assert!(saved.password.is_empty() && saved.ssh_secret.is_empty());
    assert!(saved.same_server(&p));
    saved.ssh.fingerprint.push('a');
    assert!(!saved.same_server(&p));
    p.clear_secrets();
    assert!(p.password.is_empty() && p.ssh_secret.is_empty());
}

#[tokio::test]
async fn both_drivers_reject_untrusted_ssh_before_dialing() {
    for engine in [Engine::MySql, Engine::SqlServer] {
        let mut p = Profile {
            engine,
            ..Default::default()
        };
        p.ssh.enabled = true;
        p.ssh.host = "localhost".into();
        p.ssh.user = "demo".into();
        p.ssh_secret = "dummy".into();
        assert!(
            run(p, Job::Test)
                .await
                .unwrap_err()
                .to_string()
                .contains("指纹")
        );
    }
}

// The disposable SSH fixture maps db.test to a test-only MySQL instance.
#[tokio::test]
#[ignore = "Requires a disposable SSH gateway and MySQL fixture"]
async fn live_ssh_password_and_encrypted_key() -> anyhow::Result<()> {
    let mut p = Profile {
        host: "db.test".into(),
        port: env::var("QD_TEST_PORT")?.parse()?,
        user: "qd".into(),
        password: env::var("QD_TEST_PASSWORD")?,
        insecure: true,
        ssh: Ssh {
            enabled: true,
            host: "127.0.0.1".into(),
            user: "tester".into(),
            port: env::var("QD_SSH_PORT")?.parse()?,
            ..Default::default()
        },
        ssh_secret: env::var("QD_SSH_PASSWORD")?,
        ..Default::default()
    };
    let Reply::Message(pin) = run(p.clone(), Job::SshFingerprint).await? else {
        panic!()
    };
    assert_eq!(pin, env::var("QD_SSH_PIN")?);
    p.ssh.fingerprint = "SHA256:changed".into();
    assert!(format!("{:#}", run(p.clone(), Job::Test).await.unwrap_err()).contains("指纹"));
    p.ssh.fingerprint = pin;
    run(p.clone(), Job::Test).await?;
    p.ssh_secret = "wrong".into();
    assert!(run(p.clone(), Job::Test).await.is_err());
    p.ssh.private_key = true;
    p.ssh.key_file = env::var("QD_SSH_KEY")?;
    assert!(run(p.clone(), Job::Test).await.is_err());
    p.ssh_secret = env::var("QD_SSH_PHRASE")?;
    let Reply::Grid(g) = run(p, Job::Sql("SELECT 42".into())).await? else {
        panic!()
    };
    assert_eq!(g.rows[0][0].value.as_deref(), Some("42"));
    Ok(())
}

// The test gateway must only forward db.test:QD_TDS_PORT to this loopback fixture.
#[tokio::test]
#[ignore = "Requires the disposable SSH gateway forwarding QD_TDS_PORT"]
async fn sql_server_sends_prelogin_over_ssh() -> anyhow::Result<()> {
    use tokio::{
        io::AsyncReadExt,
        net::TcpListener,
        time::{Duration, timeout},
    };
    let port = env::var("QD_TDS_PORT")?.parse::<u16>()?;
    let listener = TcpListener::bind(("127.0.0.1", port)).await?;
    let p = Profile {
        host: "db.test".into(),
        port,
        engine: Engine::SqlServer,
        ssh: Ssh {
            enabled: true,
            host: "127.0.0.1".into(),
            user: "tester".into(),
            port: env::var("QD_SSH_PORT")?.parse()?,
            fingerprint: env::var("QD_SSH_PIN")?,
            ..Default::default()
        },
        ssh_secret: env::var("QD_SSH_PASSWORD")?,
        ..Default::default()
    };
    let client = tokio::spawn(run(p, Job::Test));
    let (mut socket, _) = timeout(Duration::from_secs(10), listener.accept()).await??;
    let kind = timeout(Duration::from_secs(5), socket.read_u8()).await??;
    assert_eq!(kind, 0x12);
    drop(socket);
    assert!(timeout(Duration::from_secs(5), client).await??.is_err());
    Ok(())
}
