//! Sessions the user has hidden from ccpick's lists. ccpick's own durable state, kept apart from
//! the hand-edited config and the disposable cache: see
//! `docs/specs/2026-12-10-hidden-sessions-design.md`.
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};

const VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Entry {
    agent: String,
    id: String,
    /// Epoch ms.
    hidden_at: i64,
}

#[derive(Serialize, Deserialize)]
struct File {
    version: u32,
    hidden: Vec<Entry>,
}

/// The hidden list, keyed by `(agent, session id)`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Hidden {
    entries: HashMap<(String, String), i64>,
}

/// Where the list lives: the state dir, or the local data dir on platforms without one.
pub fn default_path() -> Option<PathBuf> {
    dirs::state_dir()
        .or_else(dirs::data_local_dir)
        .map(|d| d.join("ccpick").join("hidden.json"))
}

impl Hidden {
    /// Reads the list. A missing file is an empty list; an unreadable one is an error.
    pub fn load(path: &Path) -> Result<Hidden> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Hidden::default()),
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };
        let file: File = serde_json::from_str(&text)
            .with_context(|| format!("{} is not a hidden-session list", path.display()))?;
        if file.version != VERSION {
            anyhow::bail!(
                "{} has version {}, this ccpick reads version {VERSION}",
                path.display(),
                file.version
            );
        }
        Ok(Hidden {
            entries: file
                .hidden
                .into_iter()
                .map(|e| ((e.agent, e.id), e.hidden_at))
                .collect(),
        })
    }

    /// Hidden while the session hasn't been active since it was hidden: resuming a hidden
    /// session brings it back.
    pub fn is_hidden(&self, agent: &str, id: &str, last_ts: Option<i64>) -> bool {
        self.entries
            .get(&(agent.to_string(), id.to_string()))
            .is_some_and(|&at| last_ts.unwrap_or(0) <= at)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn save(&self, path: &Path) -> Result<()> {
        let mut hidden: Vec<Entry> = self
            .entries
            .iter()
            .map(|((agent, id), &hidden_at)| Entry {
                agent: agent.clone(),
                id: id.clone(),
                hidden_at,
            })
            .collect();
        hidden.sort_by(|a, b| (a.hidden_at, &a.agent, &a.id).cmp(&(b.hidden_at, &b.agent, &b.id)));
        let text = serde_json::to_string_pretty(&File {
            version: VERSION,
            hidden,
        })?;
        let dir = path
            .parent()
            .context("hidden-session list has no directory")?;
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        // Temp file + rename, so a crash or a second writer never leaves half a file.
        let tmp = dir.join(format!(".hidden.json.{}.tmp", std::process::id()));
        let written = std::fs::File::create(&tmp)
            .and_then(|mut f| f.write_all(text.as_bytes()).and_then(|_| f.sync_all()))
            .and_then(|_| std::fs::rename(&tmp, path));
        if let Err(e) = written {
            let _ = std::fs::remove_file(&tmp);
            return Err(e).with_context(|| format!("writing {}", path.display()));
        }
        Ok(())
    }
}

/// Hides (`hide` true, as of `now_ms`) or unhides sessions, re-reading the file first so that
/// another ccpick writing meanwhile (the TUI and a portal, say) doesn't lose its change. Refuses
/// to touch a file it can't read rather than overwrite it.
pub fn set_hidden(
    path: &Path,
    sessions: &[(String, String)],
    hide: bool,
    now_ms: i64,
) -> Result<()> {
    let mut list = Hidden::load(path)?;
    for key in sessions {
        if hide {
            list.entries.insert(key.clone(), now_ms);
        } else {
            list.entries.remove(key);
        }
    }
    list.save(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(id: &str) -> (String, String) {
        ("claude".to_string(), id.to_string())
    }

    #[test]
    fn a_missing_file_hides_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let list = Hidden::load(&dir.path().join("hidden.json")).unwrap();
        assert!(list.is_empty());
        assert!(!list.is_hidden("claude", "a", Some(1)));
    }

    #[test]
    fn hiding_round_trips_through_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("hidden.json");
        set_hidden(&path, &[key("a"), key("b")], true, 5000).unwrap();
        let list = Hidden::load(&path).unwrap();
        assert_eq!(list.len(), 2);
        assert!(list.is_hidden("claude", "a", Some(4000)));
        assert!(
            !list.is_hidden("codex", "a", Some(4000)),
            "keyed by agent too"
        );

        set_hidden(&path, &[key("a")], false, 6000).unwrap();
        let list = Hidden::load(&path).unwrap();
        assert!(!list.is_hidden("claude", "a", Some(4000)));
        assert!(list.is_hidden("claude", "b", Some(4000)));
    }

    #[test]
    fn activity_after_hiding_brings_a_session_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hidden.json");
        set_hidden(&path, &[key("a")], true, 5000).unwrap();
        let list = Hidden::load(&path).unwrap();
        assert!(list.is_hidden("claude", "a", Some(5000)));
        assert!(list.is_hidden("claude", "a", None));
        assert!(!list.is_hidden("claude", "a", Some(5001)));
    }

    #[test]
    fn each_change_rereads_the_file_so_concurrent_writers_keep_theirs() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hidden.json");
        set_hidden(&path, &[key("a")], true, 1).unwrap();
        // Another process adds "b" after this one loaded its view of the list.
        set_hidden(&path, &[key("b")], true, 2).unwrap();
        set_hidden(&path, &[key("c")], true, 3).unwrap();
        assert_eq!(Hidden::load(&path).unwrap().len(), 3);
    }

    #[test]
    fn an_unreadable_file_is_an_error_and_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hidden.json");
        std::fs::write(&path, "not json").unwrap();
        assert!(Hidden::load(&path).is_err());
        assert!(set_hidden(&path, &[key("a")], true, 1).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "not json");
    }

    #[test]
    fn a_newer_format_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hidden.json");
        std::fs::write(&path, r#"{"version":2,"hidden":[]}"#).unwrap();
        assert!(Hidden::load(&path).is_err());
    }

    #[test]
    fn no_temp_file_is_left_behind() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hidden.json");
        set_hidden(&path, &[key("a")], true, 1).unwrap();
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from("hidden.json")]);
    }
}
