//! Cartelle temporanee che si cancellano da sole.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

pub struct Dir(PathBuf);

fn root() -> PathBuf {
    std::env::temp_dir().join("Inko")
}

impl Dir {
    pub fn new() -> std::io::Result<Dir> {
        static N: AtomicU32 = AtomicU32::new(0);
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let p = root().join(format!("{}-{t:x}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&p)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o700))?;
        }
        Ok(Dir(p))
    }
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// All'avvio elimina i resti di una chiusura improvvisa: i documenti non devono restare sul disco.
pub fn clean_leftovers() {
    let _ = std::fs::remove_dir_all(root());
}
