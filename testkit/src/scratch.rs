//! Temporary directories for tests. `ESSIUN_KEEP_SCRATCH=1` preserves them for debugging.

use std::path::{Path, PathBuf};

/// A unique test directory removed when its guard is dropped, including on unwind.
pub struct ScratchDir {
    dir: Option<tempfile::TempDir>,
    keep: bool,
}

impl ScratchDir {
    pub fn new(prefix: &str) -> Self {
        Self::with_keep(
            prefix,
            std::env::var("ESSIUN_KEEP_SCRATCH").is_ok_and(|value| value == "1"),
        )
    }

    fn with_keep(prefix: &str, keep: bool) -> Self {
        let name = format!("essiun-{prefix}-");
        let dir = tempfile::Builder::new()
            .prefix(&name)
            .tempdir()
            .unwrap_or_else(|e| panic!("create scratch directory {name}: {e}"));
        Self {
            dir: Some(dir),
            keep,
        }
    }

    pub fn keep(mut self) {
        self.keep = true;
    }

    pub fn path(&self) -> &Path {
        self.dir.as_ref().unwrap().path()
    }

    pub fn join(&self, path: impl AsRef<Path>) -> PathBuf {
        self.path().join(path)
    }
}

impl AsRef<Path> for ScratchDir {
    fn as_ref(&self) -> &Path {
        self.path()
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        if self.keep {
            let dir = self.dir.take().unwrap();
            eprintln!("keeping scratch directory: {}", dir.path().display());
            let _ = dir.keep();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ScratchDir;

    #[test]
    fn exists_until_drop() {
        let dir = ScratchDir::with_keep("lifetime", false);
        let path = dir.path().to_path_buf();
        assert!(path.is_dir());
        drop(dir);
        assert!(!path.exists());
    }

    #[test]
    fn removes_on_unwind() {
        let mut path = None;
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let dir = ScratchDir::with_keep("unwind", false);
            path = Some(dir.path().to_path_buf());
            panic!("test unwind");
        }));
        assert!(!path.unwrap().exists());
    }

    #[test]
    fn unique_paths() {
        let first = ScratchDir::with_keep("unique", false);
        let second = ScratchDir::with_keep("unique", false);
        assert_ne!(first.path(), second.path());
    }

    #[test]
    fn keep_preserves_directory() {
        let dir = ScratchDir::with_keep("keep", true);
        let path = dir.path().to_path_buf();
        drop(dir);
        assert!(path.is_dir());
        std::fs::remove_dir(path).unwrap();
    }
}
