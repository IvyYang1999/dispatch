//! Which repository a folder is a checkout of, as a digest that is the same on every machine.
//!
//! Two folders on two machines are the same work when they come from the same place, whatever
//! they are called. The place is read from the folder's own git settings (`.git/config`, the
//! `origin` remote, else the first one); nothing is run and nothing is asked of the network.
//! Only a digest of it leaves this module, and only the digest goes to a paired machine: the
//! address itself can name an account or a private host.

use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, LazyLock, Mutex};
use std::time::{Duration, Instant};

/// What was found for a folder, and when: asked again after ten minutes.
static KNOWN: LazyLock<Mutex<HashMap<String, (Instant, Option<String>)>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
const KEEP: Duration = Duration::from_secs(600);

/// The digest of the repository this folder is a checkout of. None when it is not one, or has
/// no remote.
pub fn digest(folder: &str) -> Option<String> {
    let folder = folder.trim_end_matches(['/', '\\']);
    if folder.is_empty() {
        return None;
    }
    if let Some((at, d)) = KNOWN.lock().unwrap().get(folder) {
        if at.elapsed() < KEEP {
            return d.clone();
        }
    }
    let d = read(Path::new(folder));
    keep(folder, d.clone());
    d
}

fn keep(folder: &str, d: Option<String>) {
    let mut known = KNOWN.lock().unwrap();
    if known.len() > 2000 {
        known.clear();
    }
    known.insert(folder.to_string(), (Instant::now(), d));
}

/// Folders waiting to be looked at in the background, and the one thread that looks.
static WAITING: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(|| Mutex::new(HashSet::new()));
static LOOKER: LazyLock<Mutex<mpsc::Sender<String>>> = LazyLock::new(|| {
    let (tx, rx) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        for folder in rx {
            keep(&folder, read(Path::new(&folder)));
            WAITING.lock().unwrap().remove(&folder);
        }
    });
    Mutex::new(tx)
});

/// What is known of a folder without looking now, for an answer that must not wait on the
/// disk (a paired machine's request: a folder on a volume that hangs must not hold it up). A
/// folder not looked at yet, or not for ten minutes, is looked at in the background, by one
/// thread, for the next time.
pub fn known(folder: &str) -> Option<String> {
    let folder = folder.trim_end_matches(['/', '\\']);
    if folder.is_empty() {
        return None;
    }
    let (have, fresh) = match KNOWN.lock().unwrap().get(folder) {
        Some((at, d)) => (d.clone(), at.elapsed() < KEEP),
        None => (None, false),
    };
    if !fresh && WAITING.lock().unwrap().insert(folder.to_string()) {
        let _ = LOOKER.lock().unwrap().send(folder.to_string());
    }
    have
}

fn read(folder: &Path) -> Option<String> {
    let text = std::fs::read_to_string(config_of(folder)?).ok()?;
    Some(digest_of(&normal(&remote_in(&text)?)?))
}

/// The settings file of the repository a folder belongs to: `.git/config`, or for a worktree
/// (where `.git` is a file that points at its own folder inside the repository) the config of
/// the repository it was made from.
fn config_of(folder: &Path) -> Option<PathBuf> {
    let dot = folder.join(".git");
    if dot.is_dir() {
        return Some(dot.join("config"));
    }
    let pointer = std::fs::read_to_string(&dot).ok()?;
    let dir = pointer.lines().find_map(|l| l.trim().strip_prefix("gitdir:"))?.trim();
    let dir = if Path::new(dir).is_absolute() { PathBuf::from(dir) } else { folder.join(dir) };
    let common = match std::fs::read_to_string(dir.join("commondir")) {
        Ok(c) if Path::new(c.trim()).is_absolute() => PathBuf::from(c.trim()),
        Ok(c) => dir.join(c.trim()),
        Err(_) => dir,
    };
    Some(common.join("config"))
}

/// The `origin` remote's address in a git config, else the first remote's.
fn remote_in(config: &str) -> Option<String> {
    let mut section = String::new();
    let mut first: Option<String> = None;
    for line in config.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            section = line.to_string();
            continue;
        }
        let Some(name) = section.strip_prefix("[remote \"").and_then(|s| s.strip_suffix("\"]")) else { continue };
        let Some((k, v)) = line.split_once('=') else { continue };
        if k.trim() != "url" || v.trim().is_empty() {
            continue;
        }
        if name == "origin" {
            return Some(v.trim().to_string());
        }
        first.get_or_insert_with(|| v.trim().to_string());
    }
    first
}

/// One spelling for the ways one repository is written: `host/path`, lowercase, without the
/// scheme, a user name, a port, `.git` or a trailing slash. A path on this machine's disk is
/// not a place another machine has: None.
fn normal(url: &str) -> Option<String> {
    let url = url.trim();
    let rest = match url.split_once("://") {
        Some((scheme, rest)) if scheme != "file" => rest.to_string(),
        Some(_) => return None,
        // git@host:owner/repo
        None => match url.split_once(':') {
            Some((host, path)) if !host.contains('/') && !path.starts_with('\\') && host.len() > 1 => format!("{host}/{path}"),
            _ => return None,
        },
    };
    let rest = rest.rsplit_once('@').map(|(_, r)| r.to_string()).unwrap_or(rest);
    let (host, path) = rest.split_once('/')?;
    let host = host.split(':').next().unwrap_or(host);
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path).trim_end_matches('/');
    if host.is_empty() || path.is_empty() {
        return None;
    }
    Some(format!("{}/{}", host.to_lowercase(), path.to_lowercase()))
}

fn digest_of(place: &str) -> String {
    hex::encode(Sha256::digest(format!("dispatch-repo:{place}").as_bytes()))[..20].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_repository_is_one_place_however_it_is_written() {
        let same = ["git@github.com:Acme/Shop.git", "https://github.com/acme/shop", "https://github.com/acme/shop.git/", "ssh://git@github.com/acme/shop.git", "https://someone@github.com/acme/shop", "ssh://git@github.com:22/acme/shop"];
        for url in same {
            assert_eq!(normal(url).as_deref(), Some("github.com/acme/shop"), "{url}");
        }
        assert_ne!(normal("git@github.com:acme/shop-docs.git"), normal("git@github.com:acme/shop.git"));
        // nothing another machine could have
        for url in ["/Users/me/code/shop", "file:///Users/me/code/shop", "C:\\code\\shop", "", "github.com"] {
            assert!(normal(url).is_none(), "{url}");
        }
    }

    #[test]
    fn the_origin_remote_is_read_and_only_its_digest_comes_out() {
        let config = "[core]\n\tbare = false\n[remote \"upstream\"]\n\turl = https://github.com/other/shop.git\n[remote \"origin\"]\n\turl = git@github.com:acme/shop.git\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n[branch \"main\"]\n\tremote = origin\n";
        assert_eq!(remote_in(config).as_deref(), Some("git@github.com:acme/shop.git"));
        assert_eq!(remote_in("[remote \"upstream\"]\n\turl = https://github.com/other/shop.git\n").as_deref(), Some("https://github.com/other/shop.git"), "no origin: the first one");
        assert!(remote_in("[core]\n\turl = nonsense\n").is_none());

        let dir = std::env::temp_dir().join(format!("dispatch-repo-{}", uuid::Uuid::new_v4()));
        let repo = dir.join("shop");
        std::fs::create_dir_all(repo.join(".git/worktrees/fix")).unwrap();
        std::fs::write(repo.join(".git/config"), config).unwrap();
        let d = digest(repo.to_str().unwrap()).expect("a checkout with a remote");
        assert_eq!(d.len(), 20);
        assert!(!d.contains("acme") && !d.contains("github"), "not the address");
        assert_eq!(digest(&format!("{}/", repo.display())), Some(d.clone()), "the same folder");
        assert_eq!(d, digest_of("github.com/acme/shop"), "and the same on a machine that wrote it another way");
        // a worktree of it, somewhere else on the disk
        let tree = dir.join("shop-fix");
        std::fs::create_dir_all(&tree).unwrap();
        std::fs::write(tree.join(".git"), format!("gitdir: {}\n", repo.join(".git/worktrees/fix").display())).unwrap();
        std::fs::write(repo.join(".git/worktrees/fix/commondir"), "../..\n").unwrap();
        assert_eq!(digest(tree.to_str().unwrap()), Some(d));
        // a plain folder, and a repository with no remote
        let plain = dir.join("notes");
        std::fs::create_dir_all(plain.join(".git")).unwrap();
        std::fs::write(plain.join(".git/config"), "[core]\n\tbare = false\n").unwrap();
        assert!(digest(plain.to_str().unwrap()).is_none());
        assert!(digest(dir.to_str().unwrap()).is_none() && digest("").is_none());
        // asked without waiting: nothing the first time, the digest once it has been looked at
        let later = dir.join("later");
        std::fs::create_dir_all(later.join(".git")).unwrap();
        std::fs::write(later.join(".git/config"), config).unwrap();
        assert!(known(later.to_str().unwrap()).is_none(), "not looked at yet");
        let start = Instant::now();
        while known(later.to_str().unwrap()).is_none() && start.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(known(later.to_str().unwrap()), Some(digest_of("github.com/acme/shop")));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// How long many folders take, cold and from memory: `cargo test -p dispatch-core repo::tests::probe_many_folders -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn probe_many_folders() {
        let dir = std::env::temp_dir().join(format!("dispatch-repo-many-{}", uuid::Uuid::new_v4()));
        let n = 1500;
        for i in 0..n {
            let repo = dir.join(format!("r{i}"));
            std::fs::create_dir_all(repo.join(".git")).unwrap();
            std::fs::write(repo.join(".git/config"), format!("[core]\n\tbare = false\n[remote \"origin\"]\n\turl = git@github.com:acme/shop-{i}.git\n")).unwrap();
        }
        let folders: Vec<String> = (0..n).map(|i| dir.join(format!("r{i}")).display().to_string()).collect();
        let start = Instant::now();
        let found = folders.iter().filter(|f| digest(f).is_some()).count();
        let cold = start.elapsed();
        let start = Instant::now();
        let again = folders.iter().filter(|f| digest(f).is_some()).count();
        let warm = start.elapsed();
        let start = Instant::now();
        let asked = folders.iter().filter(|f| known(f).is_some()).count();
        let unwaited = start.elapsed();
        println!("{n} folders: cold {cold:?} ({found} found), from memory {warm:?} ({again}), without waiting {unwaited:?} ({asked})");
        let _ = std::fs::remove_dir_all(dir);
    }
}
