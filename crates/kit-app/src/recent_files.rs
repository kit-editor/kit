//! Recent file paths across sessions, oldest first. File IDs only live for one index.
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

const LIMIT: usize = 200;

fn path() -> Option<PathBuf> {
    Some(crate::settings::path()?.with_file_name("recent-files.json"))
}

fn read(store: &Path) -> io::Result<Vec<PathBuf>> {
    match fs::read(store) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

pub fn load() -> Vec<PathBuf> {
    path().and_then(|store| read(&store).ok()).unwrap_or_default()
}

pub fn remember(file: &Path) {
    if let Some(store) = path()
        && let Err(e) = record(&store, file)
    {
        eprintln!("Kon recent bestand niet bewaren in {}: {e}", store.display());
    }
}

fn record(store: &Path, file: &Path) -> io::Result<()> {
    if let Some(dir) = store.parent() {
        fs::create_dir_all(dir)?;
    }
    // Multiple Kit processes can share this profile. Keep the lock across read and rename.
    let lock = File::options().write(true).create(true).truncate(false).open(store.with_extension("lock"))?;
    lock.lock()?;
    let mut paths = read(store)?;
    if paths.last().is_some_and(|last| last == file) {
        return Ok(());
    }
    paths.retain(|p| p != file);
    paths.push(file.to_owned());
    paths.drain(..paths.len().saturating_sub(LIMIT));
    let tmp = store.with_extension("tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(&paths)?)?;
    fs::rename(tmp, store)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visits_from_independent_sessions_merge_and_reorder() {
        let dir = std::env::temp_dir().join(format!("kit-recent-files-{}", std::process::id()));
        let store = dir.join("recent-files.json");
        let a = Path::new("/workspace/a.kt");
        let b = Path::new("/workspace/b.kt");
        let c = Path::new("/workspace/c.kt");
        std::thread::scope(|s| {
            s.spawn(|| record(&store, a).unwrap());
            s.spawn(|| record(&store, b).unwrap());
        });
        record(&store, c).unwrap();
        record(&store, a).unwrap();
        assert_eq!(read(&store).unwrap(), [b, c, a]);
        fs::remove_dir_all(dir).unwrap();
    }
}
