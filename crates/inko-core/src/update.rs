//! Aggiornamenti dalle Release di GitHub.
//!
//! L'indice (`aggiornamento.json`) e l'installer arrivano via HTTPS dalla stessa Release;
//! l'installer si avvia solo se lo SHA-256 corrisponde.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const REPO: &str = "https://github.com/C-Gian/Inko/releases";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Update {
    pub version: String,
    pub notes: String,
    pub file: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum UpdateError {
    Offline,
    Invalid,
    Checksum,
    Disk,
    Cancelled,
}

pub struct Source {
    pub base: String,
    /// Falso solo nelle prove, contro un server locale.
    pub https_only: bool,
}

impl Default for Source {
    fn default() -> Self {
        Source { base: REPO.into(), https_only: true }
    }
}

fn triple(v: &str) -> Option<[u32; 3]> {
    let mut p = v.trim().trim_start_matches('v').split('.');
    let mut n = || p.next()?.parse().ok();
    let t = [n()?, n()?, n()?];
    p.next().is_none().then_some(t)
}

pub fn newer(candidate: &str, current: &str) -> bool {
    matches!((triple(candidate), triple(current)), (Some(a), Some(b)) if a > b)
}

impl Source {
    fn agent(&self, total: Option<Duration>) -> ureq::Agent {
        ureq::Agent::config_builder()
            .https_only(self.https_only)
            .tls_config(ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
            .user_agent("Inko")
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_recv_response(Some(Duration::from_secs(20)))
            .timeout_global(total)
            .build()
            .into()
    }

    /// `None` se la versione installata è già l'ultima.
    pub fn check(&self, current: &str) -> Result<Option<Update>, UpdateError> {
        let url = format!("{}/latest/download/aggiornamento.json", self.base);
        let mut r = self.agent(Some(Duration::from_secs(30))).get(&url).call().map_err(|e| {
            crate::log::warn(&format!("aggiornamenti: {e}"));
            UpdateError::Offline
        })?;
        let body = r.body_mut().with_config().limit(256 * 1024).read_to_string().map_err(|_| UpdateError::Offline)?;
        let u: Update = serde_json::from_str(&body).map_err(|_| UpdateError::Invalid)?;
        let name_ok = u.file.ends_with(".exe") && !u.file.contains(['/', '\\', ':']) && !u.file.contains("..");
        let sha_ok = u.sha256.len() == 64 && u.sha256.bytes().all(|b| b.is_ascii_hexdigit());
        if triple(&u.version).is_none() || !name_ok || !sha_ok {
            return Err(UpdateError::Invalid);
        }
        Ok(newer(&u.version, current).then_some(u))
    }

    /// Scarica l'installer e lo consegna solo se integro.
    pub fn download(&self, u: &Update, dir: &Path, progress: &mut dyn FnMut(u64), cancelled: &dyn Fn() -> bool) -> Result<PathBuf, UpdateError> {
        let _ = std::fs::remove_dir_all(dir);
        std::fs::create_dir_all(dir).map_err(|_| UpdateError::Disk)?;
        let url = format!("{}/download/v{}/{}", self.base, u.version, u.file);
        let r = self.agent(None).get(&url).call().map_err(|_| UpdateError::Offline)?;
        let mut body = r.into_body().into_with_config().limit(400 * 1024 * 1024).reader();
        let partial = dir.join("scaricamento");
        let mut f = std::fs::File::create(&partial).map_err(|_| UpdateError::Disk)?;
        let mut hash = Sha256::new();
        let mut buf = vec![0u8; 64 * 1024];
        let mut n = 0u64;
        loop {
            if cancelled() {
                drop(f);
                let _ = std::fs::remove_dir_all(dir);
                return Err(UpdateError::Cancelled);
            }
            let k = body.read(&mut buf).map_err(|_| UpdateError::Offline)?;
            if k == 0 {
                break;
            }
            hash.update(&buf[..k]);
            f.write_all(&buf[..k]).map_err(|_| UpdateError::Disk)?;
            n += k as u64;
            progress(n);
        }
        f.sync_all().map_err(|_| UpdateError::Disk)?;
        drop(f);
        let got: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
        if n != u.size || !got.eq_ignore_ascii_case(&u.sha256) {
            crate::log::warn("aggiornamento scartato: l'impronta non corrisponde");
            let _ = std::fs::remove_dir_all(dir);
            return Err(UpdateError::Checksum);
        }
        let out = dir.join(&u.file);
        std::fs::rename(&partial, &out).map_err(|_| UpdateError::Disk)?;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confronto_versioni() {
        assert!(newer("1.0.1", "1.0.0") && newer("1.10.0", "1.9.9") && newer("v2.0.0", "1.9.9"));
        assert!(!newer("1.0.0", "1.0.0") && !newer("0.9.9", "1.0.0") && !newer("1.0", "0.1.0") && !newer("x", "1.0.0"));
    }
}
