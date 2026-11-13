//! Temporary files for attachments that are opened in a system viewer.
//!
//! Nothing is kept: files go into a private per-run directory (mode 0700, files
//! 0600) that is removed when the app quits, and directories left behind by a
//! crash are swept at the next start.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

const PREFIX: &str = "comms-media-";
/// A leftover directory this old is removed even where we cannot tell if its
/// process is still alive.
const STALE_AFTER: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug)]
pub struct MediaDir {
    base: PathBuf,
    state: Mutex<State>,
}

#[derive(Debug, Default)]
struct State {
    dir: Option<PathBuf>,
    counter: u32,
}

/// Where temporary media may live: the per-user runtime directory (a private
/// tmpfs) when there is one, else the system temp directory.
pub fn default_base() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_dir())
        .unwrap_or_else(std::env::temp_dir)
}

impl MediaDir {
    pub fn new() -> Self {
        Self::with_base(default_base())
    }

    pub fn with_base(base: PathBuf) -> Self {
        Self {
            base,
            state: Mutex::new(State::default()),
        }
    }

    /// Write `bytes` to a new file named after `name`; returns its path.
    pub fn save(&self, name: &str, bytes: &[u8]) -> io::Result<PathBuf> {
        let mut st = self
            .state
            .lock()
            .map_err(|_| io::Error::other("poisoned"))?;
        let dir = match &st.dir {
            Some(d) => d.clone(),
            None => {
                let d = self.create_dir()?;
                st.dir = Some(d.clone());
                d
            }
        };
        st.counter += 1;
        let path = dir.join(format!("{}-{}", st.counter, safe_name(name)));
        write_private(&path, bytes)?;
        Ok(path)
    }

    /// Remove everything this run saved.
    pub fn cleanup(&self) {
        if let Ok(mut st) = self.state.lock()
            && let Some(dir) = st.dir.take()
        {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    fn create_dir(&self) -> io::Result<PathBuf> {
        let nanos = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        let dir = self
            .base
            .join(format!("{PREFIX}{}-{nanos:09}", std::process::id()));
        // create_dir fails when something (even a symlink) is already there.
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            std::fs::DirBuilder::new().mode(0o700).create(&dir)?;
        }
        #[cfg(not(unix))]
        std::fs::create_dir(&dir)?;
        Ok(dir)
    }
}

impl Default for MediaDir {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for MediaDir {
    fn drop(&mut self) {
        self.cleanup();
    }
}

fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(path)?;
    f.write_all(bytes)?;
    f.flush()
}

/// A file name that cannot escape the directory or confuse a viewer: letters,
/// digits and `. - _` only, no leading dot, at most 80 characters (the
/// extension is kept).
pub fn safe_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let cleaned: String = base
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let cleaned = cleaned.trim_start_matches('.');
    if cleaned.is_empty() {
        return "file".to_owned();
    }
    if cleaned.chars().count() <= 80 {
        return cleaned.to_owned();
    }
    let (stem, ext) = match cleaned.rsplit_once('.') {
        Some((s, e)) if e.chars().count() <= 10 => (s, format!(".{e}")),
        _ => (cleaned, String::new()),
    };
    let keep = 80usize.saturating_sub(ext.chars().count());
    format!("{}{ext}", stem.chars().take(keep).collect::<String>())
}

/// Remove media directories that earlier runs left behind (a crash, a killed
/// terminal). Never touches this process's directory, symlinks or other files.
pub fn sweep_stale(base: &Path) {
    let Ok(entries) = std::fs::read_dir(base) else {
        return;
    };
    let me = std::process::id().to_string();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(rest) = name.strip_prefix(PREFIX) else {
            continue;
        };
        let pid = rest.split('-').next().unwrap_or_default();
        if pid == me {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if !meta.is_dir() || meta.file_type().is_symlink() {
            continue;
        }
        let process_gone = cfg!(target_os = "linux")
            && pid.parse::<u32>().is_ok()
            && !Path::new("/proc").join(pid).exists();
        let old = meta
            .modified()
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > STALE_AFTER);
        if process_gone || old {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_cannot_escape_or_hide() {
        assert_eq!(safe_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_name("..\\..\\boot.ini"), "boot.ini");
        assert_eq!(safe_name(".bashrc"), "bashrc");
        assert_eq!(safe_name("my plan (v2).pdf"), "my_plan__v2_.pdf");
        assert_eq!(safe_name(""), "file");
        assert_eq!(safe_name("..."), "file");
        assert_eq!(safe_name("a\nb;rm -rf.txt"), "a_b_rm_-rf.txt");
        let long = format!("{}.mp4", "x".repeat(300));
        let s = safe_name(&long);
        assert!(s.chars().count() <= 80 && s.ends_with(".mp4"), "{s}");
    }

    #[test]
    fn files_are_private_numbered_and_removed_on_cleanup() {
        let base = tempfile::tempdir().unwrap();
        let media = MediaDir::with_base(base.path().to_owned());
        let a = media.save("pic.png", b"one").unwrap();
        let b = media.save("pic.png", b"two").unwrap();
        assert_ne!(a, b, "same name twice does not overwrite");
        assert_eq!(std::fs::read(&a).unwrap(), b"one");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&a), 0o600);
            assert_eq!(mode(a.parent().unwrap()), 0o700);
        }
        let dir = a.parent().unwrap().to_owned();
        media.cleanup();
        assert!(!dir.exists());
        // Usable again afterwards.
        let c = media.save("again.txt", b"x").unwrap();
        assert!(c.exists());
    }

    #[test]
    fn dropping_removes_the_directory() {
        let base = tempfile::tempdir().unwrap();
        let dir = {
            let media = MediaDir::with_base(base.path().to_owned());
            media
                .save("x.txt", b"x")
                .unwrap()
                .parent()
                .unwrap()
                .to_owned()
        };
        assert!(!dir.exists());
    }

    #[test]
    fn sweeping_removes_dead_runs_only() {
        let base = tempfile::tempdir().unwrap();
        // A pid that cannot exist, one that is ours, and unrelated entries.
        let dead = base.path().join(format!("{PREFIX}4294967290-000000001"));
        let mine = base
            .path()
            .join(format!("{PREFIX}{}-000000001", std::process::id()));
        let other = base.path().join("keep-me");
        for d in [&dead, &mine, &other] {
            std::fs::create_dir(d).unwrap();
            std::fs::write(d.join("f"), b"x").unwrap();
        }
        #[cfg(unix)]
        {
            let target = base.path().join("target");
            std::fs::create_dir(&target).unwrap();
            std::fs::write(target.join("precious"), b"x").unwrap();
            std::os::unix::fs::symlink(&target, base.path().join(format!("{PREFIX}4294967291-0")))
                .unwrap();
            sweep_stale(base.path());
            assert!(
                target.join("precious").exists(),
                "symlinks are not followed"
            );
        }
        #[cfg(not(unix))]
        sweep_stale(base.path());
        assert!(mine.exists() && other.exists());
        if cfg!(target_os = "linux") {
            assert!(!dead.exists());
        }
    }
}
