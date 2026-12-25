//! Only the QueryDesk namespace is accessible through this module.
use crate::model::Profile;
use anyhow::Result;
use zeroize::Zeroizing;

#[cfg(any(windows, test))]
fn target(p: &Profile) -> String {
    use sha2::{Digest, Sha256};
    // Length-delimited fields, including the transport policy. Never hash or index by a password.
    let mut hash = Sha256::new();
    for s in [&p.name, &p.host, &p.user, &p.database] {
        hash.update((s.len() as u64).to_le_bytes());
        hash.update(s.as_bytes());
    }
    hash.update([
        match p.engine {
            crate::model::Engine::MySql => 0,
            crate::model::Engine::SqlServer => 1,
            crate::model::Engine::PostgreSql => 2,
            crate::model::Engine::Sqlite => 3,
            crate::model::Engine::MariaDb => 4,
        },
        u8::from(p.insecure),
    ]);
    hash.update(p.port.to_le_bytes());
    if p.ssh.enabled {
        hash.update(b"/ssh/v1");
        hash.update(serde_json::to_vec(&p.ssh).expect("SSH settings are plain fields"));
    }
    format!("QueryDesk/v1/{}", hex::encode(hash.finalize()))
}

// Keep legacy direct credentials byte-for-byte. Both SSH secrets are changed
// atomically in one Windows credential, never in the connection settings.
pub fn pack(p: &Profile) -> Result<Zeroizing<String>> {
    Ok(Zeroizing::new(if p.ssh.enabled {
        serde_json::to_string(&(&p.password, &p.ssh_secret))?
    } else {
        p.password.clone()
    }))
}

pub fn restore(p: &mut Profile, value: &str) -> Result<()> {
    if p.ssh.enabled {
        let (db, ssh): (String, String) =
            serde_json::from_str(value).map_err(|_| anyhow::anyhow!("凭据格式错误，请重新设置"))?;
        let (db, ssh) = (Zeroizing::new(db), Zeroizing::new(ssh));
        if p.password.is_empty() {
            p.password.push_str(&db)
        }
        if p.ssh_secret.is_empty() {
            p.ssh_secret.push_str(&ssh)
        }
    } else if p.password.is_empty() {
        p.password.push_str(value)
    }
    Ok(())
}

pub trait Store {
    fn read(&self, p: &Profile) -> Result<Option<Zeroizing<String>>>;
    fn change(&self, p: &Profile, value: Option<&str>) -> Result<()>;
}
pub struct WindowsVault;

// These integration tests write to the same Windows user's credential store.
// Keep each write/read/delete sequence isolated from the other test cases.
#[cfg(all(test, windows))]
pub(crate) static TEST_STORE: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(not(windows))]
impl Store for WindowsVault {
    fn read(&self, _: &Profile) -> Result<Option<Zeroizing<String>>> {
        Ok(None)
    }
    fn change(&self, _: &Profile, value: Option<&str>) -> Result<()> {
        anyhow::ensure!(value.is_none(), "本平台暂不支持记住密码");
        Ok(())
    }
}

#[cfg(windows)]
mod native {
    use super::*;
    use anyhow::{anyhow, ensure};
    use windows_sys::Win32::{Foundation::ERROR_NOT_FOUND, Security::Credentials::*};

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }
    fn missing_or_error() -> Result<()> {
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() == Some(ERROR_NOT_FOUND as i32) {
            Ok(())
        } else {
            Err(anyhow!("Windows 凭据管理器不可用，{err}"))
        }
    }
    impl Store for WindowsVault {
        fn read(&self, p: &Profile) -> Result<Option<Zeroizing<String>>> {
            let key = wide(&target(p));
            let mut ptr = std::ptr::null_mut();
            // SAFETY: key is NUL-terminated, ptr is a valid out parameter.
            if unsafe { CredReadW(key.as_ptr(), CRED_TYPE_GENERIC, 0, &mut ptr) } == 0 {
                missing_or_error()?;
                return Ok(None);
            }
            // SAFETY: after success the credential and its blob belong to a single
            // CredReadW allocation. Copy before CredFree and release even on bad UTF-8.
            let bytes = unsafe {
                let item = &*ptr;
                let n = item.CredentialBlobSize as usize;
                let bytes = if n == 0 || item.CredentialBlob.is_null() {
                    Vec::new()
                } else {
                    std::slice::from_raw_parts(item.CredentialBlob, n).to_vec()
                };
                CredFree(ptr.cast());
                Zeroizing::new(bytes)
            };
            ensure!(!bytes.is_empty(), "保存的凭据为空，请重新设置");
            let value =
                std::str::from_utf8(&bytes).map_err(|_| anyhow!("凭据格式错误，请重新设置"))?;
            Ok(Some(Zeroizing::new(value.to_owned())))
        }
        fn change(&self, p: &Profile, value: Option<&str>) -> Result<()> {
            let mut key = wide(&target(p));
            let Some(value) = value else {
                // SAFETY: key is our NUL-terminated QueryDesk target.
                if unsafe { CredDeleteW(key.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
                    missing_or_error()?;
                }
                return Ok(());
            };
            ensure!(
                !value.is_empty() && value.len() <= CRED_MAX_CREDENTIAL_BLOB_SIZE as usize,
                "密码为空或超出 Windows 凭据长度限制"
            );
            let mut user = wide(&p.user);
            let mut bytes = Zeroizing::new(value.as_bytes().to_vec());
            let item = CREDENTIALW {
                Type: CRED_TYPE_GENERIC,
                TargetName: key.as_mut_ptr(),
                UserName: user.as_mut_ptr(),
                Persist: CRED_PERSIST_LOCAL_MACHINE,
                CredentialBlobSize: bytes.len() as u32,
                CredentialBlob: bytes.as_mut_ptr(),
                ..Default::default()
            };
            // SAFETY: the strings and blob outlive the synchronous call.
            if unsafe { CredWriteW(&item, 0) } == 0 {
                return Err(anyhow!(
                    "无法保存 Windows 凭据，{}",
                    std::io::Error::last_os_error()
                ));
            }
            Ok(())
        }
    }
}

// Record the previous values to roll back credential or settings changes on failure.
pub fn transaction<V: Store>(
    store: &V,
    changes: &[(&Profile, Option<&str>)],
    commit: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let mut before: Vec<(&Profile, Option<Zeroizing<String>>)> = vec![];
    let outcome = (|| {
        for &(p, new) in changes {
            let old = store.read(p)?;
            if old.as_ref().map(|s| s.as_str()) == new {
                continue;
            }
            store.change(p, new)?;
            before.push((p, old));
        }
        commit()
    })();
    if let Err(err) = outcome {
        let mut failed = false;
        for (p, old) in before.into_iter().rev() {
            failed |= store.change(p, old.as_ref().map(|s| s.as_str())).is_err();
        }
        anyhow::ensure!(
            !failed,
            "部分凭据未能恢复，请在 Windows 凭据管理器中检查 QueryDesk 条目"
        );
        return Err(err);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, collections::HashMap};
    #[derive(Default)]
    struct Fake(RefCell<HashMap<String, String>>);
    impl Store for Fake {
        fn read(&self, p: &Profile) -> Result<Option<Zeroizing<String>>> {
            Ok(self.0.borrow().get(&target(p)).cloned().map(Zeroizing::new))
        }
        fn change(&self, p: &Profile, s: Option<&str>) -> Result<()> {
            if let Some(value) = s {
                self.0.borrow_mut().insert(target(p), value.into());
            } else {
                self.0.borrow_mut().remove(&target(p));
            }
            Ok(())
        }
    }
    #[test]
    fn ssh_credentials_bound_to_gateway_and_merged_independently() -> Result<()> {
        let mut p = Profile {
            password: "db-old".into(),
            ssh_secret: "ssh-old".into(),
            ..Default::default()
        };
        assert_eq!(pack(&p)?.as_str(), "db-old");
        let direct = target(&p);
        p.ssh.enabled = true;
        p.ssh.host = "jump1".into();
        let first = target(&p);
        assert_ne!(direct, first);
        let encoded = pack(&p)?;
        p.clear_secrets();
        p.password = "db-new".into();
        restore(&mut p, &encoded)?;
        assert!(p.password == "db-new" && p.ssh_secret == "ssh-old");
        assert_eq!(target(&p), first);
        p.ssh.host = "jump2".into();
        assert_ne!(target(&p), first);
        p.ssh.enabled = false;
        assert_eq!(target(&p), direct);
        Ok(())
    }
    #[test]
    fn endpoint_binding() {
        let p = Profile::default();
        let mut other = p.clone();
        other.password = "does-not-go-in-key".into();
        assert_eq!(target(&p), target(&other));
        for changed in [
            Profile {
                user: "other".into(),
                ..p.clone()
            },
            Profile {
                host: "other".into(),
                ..p.clone()
            },
            Profile {
                name: "other".into(),
                ..p.clone()
            },
            Profile {
                insecure: true,
                ..p.clone()
            },
            Profile {
                port: 3399,
                ..p.clone()
            },
            Profile {
                database: "other".into(),
                ..p.clone()
            },
            Profile {
                engine: crate::model::Engine::SqlServer,
                ..p.clone()
            },
        ] {
            assert_ne!(target(&p), target(&changed));
        }
    }
    #[test]
    fn rollback_and_forget() {
        let v = Fake::default();
        let p = Profile::default();
        let q = Profile {
            name: "second".into(),
            ..Default::default()
        };
        v.change(&p, Some("first")).unwrap();
        assert!(
            transaction(
                &v,
                &[(&p, Some("new")), (&q, Some("new"))],
                || anyhow::bail!("disk full")
            )
            .is_err()
        );
        assert_eq!(v.read(&p).unwrap().unwrap().as_str(), "first");
        assert!(v.read(&q).unwrap().is_none());
        transaction(&v, &[(&p, None)], || Ok(())).unwrap();
        assert!(v.read(&p).unwrap().is_none());
    }
    #[cfg(windows)]
    #[test]
    fn local_credential_lifecycle() -> Result<()> {
        let _guard = TEST_STORE.lock().unwrap();
        let p = Profile {
            name: format!("QueryDesk-test-{:?}", std::time::SystemTime::now()),
            user: "synthetic".into(),
            ..Default::default()
        };
        let v = WindowsVault;
        assert!(v.read(&p)?.is_none());
        let result = (|| -> Result<()> {
            for sample in ["示例-🦀", "replacement"] {
                v.change(&p, Some(sample))?;
                anyhow::ensure!(
                    v.read(&p)?.is_some_and(|s| s.as_str() == sample),
                    "read failed"
                );
            }
            Ok(())
        })();
        v.change(&p, None)?;
        assert!(v.read(&p)?.is_none());
        result
    }
}
