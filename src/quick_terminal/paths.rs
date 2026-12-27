use std::{
    fs, io,
    path::{Path, PathBuf},
};

use directories::ProjectDirs;

pub const QUICK_DIR_NAME: &str = "quick_terminal";

/// All filesystem paths owned by the detached Quick Terminal helper.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickPaths {
    pub root: PathBuf,
    pub session: PathBuf,
    pub history_dir: PathBuf,
    pub geometry: PathBuf,
    pub socket: PathBuf,
    pub lock: PathBuf,
    pub log: PathBuf,
}

impl QuickPaths {
    pub fn from_data_local(data_local: &Path) -> Self {
        let root = data_local.join(QUICK_DIR_NAME);
        Self {
            session: root.join("session.yaml"),
            history_dir: root.join("session_history"),
            geometry: root.join("geometry.yaml"),
            socket: root.join("helper.sock"),
            lock: root.join("helper.lock"),
            log: root.join("quick_terminal.log"),
            root,
        }
    }

    pub fn ensure_root(&self) -> io::Result<()> {
        fs::create_dir_all(&self.root)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&self.root, fs::Permissions::from_mode(0o700))?;
        }
        Ok(())
    }

    pub fn remove_all(&self) -> io::Result<()> {
        match fs::remove_dir_all(&self.root) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(err),
        }
    }
}

/// Returns the isolated Quick Terminal paths under the same data-local base
/// used by the main Navix session.
pub fn quick_paths() -> Option<QuickPaths> {
    ProjectDirs::from("", "", "run.navix")
        .map(|dirs| QuickPaths::from_data_local(&dirs.data_local_dir()))
}

pub fn quick_paths_from_data_local(base: &Path) -> QuickPaths {
    QuickPaths::from_data_local(base)
}
