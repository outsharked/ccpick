//! `ccpick skill`: installs the agent skill that teaches an agent to search sessions with
//! ccpick's own CLI into every config dir ccpick knows about. The skill is the same file the
//! repo's plugin ships (`plugin/skills/ccpick/SKILL.md`).
use crate::catalog::Catalog;
use std::path::{Path, PathBuf};

pub const SKILL_MD: &str = include_str!("../plugin/skills/ccpick/SKILL.md");
const NAME: &str = "ccpick";
const MARKER: &str = "<!-- Installed by `ccpick skill install`, which rewrites this file; \
                      `ccpick skill uninstall` removes it. -->";

/// The file as installed: the skill plus a marker, so ccpick only ever rewrites or removes a
/// copy it put there itself.
fn installed_text() -> String {
    format!("{SKILL_MD}\n{MARKER}\n")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Missing,
    /// Installed by this version of ccpick.
    Current,
    /// Installed by another version of ccpick.
    Outdated,
    /// Something ccpick didn't write is there (a hand-made skill, a symlink): never touched.
    NotOurs,
}

impl State {
    fn label(self) -> &'static str {
        match self {
            State::Missing => "not installed",
            State::Current => "installed",
            State::Outdated => "outdated",
            State::NotOurs => "not ccpick's",
        }
    }
}

/// One skill directory (`<skills dir>/ccpick`) and the sources that load it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub dir: PathBuf,
    pub sources: Vec<String>,
    pub state: State,
}

/// Every skill directory of this environment's sources, once each: accounts sharing a skills
/// dir (by symlink, say) get one entry. Sources from another environment (Windows seen from WSL
/// or the reverse) are left to a ccpick running there.
pub fn targets(catalog: &Catalog) -> Vec<Target> {
    let mut out: Vec<Target> = Vec::new();
    for source in &catalog.sources {
        if source.env != catalog.host.env {
            continue;
        }
        let Some(provider) = catalog.providers.iter().find(|p| p.id() == source.agent) else {
            continue;
        };
        let Some(skills) = provider.skills_dir(source) else {
            continue;
        };
        let skills = dunce::canonicalize(&skills).unwrap_or(skills);
        let dir = skills.join(NAME);
        match out.iter_mut().find(|t| t.dir == dir) {
            Some(t) => t.sources.push(source.name.clone()),
            None => out.push(Target {
                state: state_of(&dir),
                dir,
                sources: vec![source.name.clone()],
            }),
        }
    }
    out
}

fn state_of(dir: &Path) -> State {
    match std::fs::symlink_metadata(dir) {
        Err(_) => return State::Missing,
        Ok(m) if !m.is_dir() => return State::NotOurs,
        Ok(_) => {}
    }
    match std::fs::read_to_string(dir.join("SKILL.md")) {
        Ok(text) if text == installed_text() => State::Current,
        Ok(text) if text.contains(MARKER) => State::Outdated,
        Ok(_) => State::NotOurs,
        // An empty directory is as good as missing; anything else in it isn't ours.
        Err(_) if is_empty_dir(dir) => State::Missing,
        Err(_) => State::NotOurs,
    }
}

fn is_empty_dir(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|mut d| d.next().is_none())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Status,
    Install,
    Uninstall,
}

/// Applies `op` to every target (nothing is written when `dry_run`) and reports one line per
/// target. Returns the report and whether anything failed.
pub fn apply(targets: &[Target], op: Op, dry_run: bool) -> (String, bool) {
    let mut out = String::new();
    let mut failed = false;
    let would = if dry_run { "would be " } else { "" };
    for t in targets {
        let outcome: Result<String, String> = match (op, t.state) {
            (Op::Status, state) => Ok(state.label().into()),
            (Op::Install, State::Current) => Ok("already installed".into()),
            (Op::Uninstall, State::Missing) => Ok("not installed".into()),
            (_, State::NotOurs) => Ok("skipped: not installed by ccpick, left alone".into()),
            (Op::Install, state) => {
                let verb = if state == State::Outdated {
                    "updated"
                } else {
                    "installed"
                };
                if dry_run {
                    Ok(format!("{would}{verb}"))
                } else {
                    std::fs::create_dir_all(&t.dir)
                        .and_then(|_| std::fs::write(t.dir.join("SKILL.md"), installed_text()))
                        .map(|_| verb.into())
                        .map_err(|e| e.to_string())
                }
            }
            (Op::Uninstall, _) => {
                if dry_run {
                    Ok(format!("{would}removed"))
                } else {
                    std::fs::remove_file(t.dir.join("SKILL.md"))
                        .map(|_| {
                            // Only the directory ccpick made, and only if nothing else is in it.
                            if is_empty_dir(&t.dir) {
                                let _ = std::fs::remove_dir(&t.dir);
                            }
                            "removed".into()
                        })
                        .map_err(|e| e.to_string())
                }
            }
        };
        let line = outcome.unwrap_or_else(|e| {
            failed = true;
            format!("failed: {e}")
        });
        out.push_str(&format!(
            "{}\t{}\t{line}\n",
            t.sources.join(","),
            t.dir.display()
        ));
    }
    if targets.is_empty() {
        out.push_str("no agent config dir that loads skills was found\n");
    }
    (out, failed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::build_fake;
    use crate::providers::fake::FakeProvider;

    fn catalog_with_skills(dirs: &[(&str, &Path)]) -> Catalog {
        let mut p = FakeProvider::default();
        for (name, dir) in dirs {
            p.add_source(name, "/s");
            p.skills.insert(name.to_string(), dir.to_path_buf());
        }
        p.add_source("no-skills", "/s");
        build_fake(p)
    }

    #[test]
    fn the_skill_is_the_plugin_file_with_frontmatter() {
        let mut lines = SKILL_MD.lines();
        assert_eq!(lines.next(), Some("---"));
        assert_eq!(lines.next(), Some("name: ccpick"));
        assert!(installed_text().ends_with(&format!("{MARKER}\n")));
    }

    #[test]
    fn each_skills_dir_is_a_target_once() {
        let tmp = tempfile::tempdir().unwrap();
        let shared = tmp.path().join("shared");
        let own = tmp.path().join("own");
        std::fs::create_dir_all(&shared).unwrap();
        let c = catalog_with_skills(&[("one", &shared), ("two", &shared), ("three", &own)]);
        let t = targets(&c);
        assert_eq!(t.len(), 2);
        assert_eq!(t[0].sources, vec!["one", "two"]);
        assert_eq!(
            t[0].dir,
            dunce::canonicalize(&shared).unwrap().join("ccpick")
        );
        assert_eq!(t[1].dir, own.join("ccpick"));
        assert!(t.iter().all(|t| t.state == State::Missing));
    }

    #[test]
    fn install_then_uninstall() {
        let tmp = tempfile::tempdir().unwrap();
        let skills = tmp.path().join("skills");
        let c = catalog_with_skills(&[("one", &skills)]);

        let (report, failed) = apply(&targets(&c), Op::Install, true);
        assert!(!failed);
        assert!(report.contains("would be installed"));
        assert!(!skills.exists(), "a dry run writes nothing");

        let (report, _) = apply(&targets(&c), Op::Install, false);
        assert!(report.ends_with("\tinstalled\n"), "{report}");
        assert_eq!(
            std::fs::read_to_string(skills.join("ccpick/SKILL.md")).unwrap(),
            installed_text()
        );
        assert_eq!(targets(&c)[0].state, State::Current);
        let (report, _) = apply(&targets(&c), Op::Install, false);
        assert!(report.contains("already installed"));

        let (report, _) = apply(&targets(&c), Op::Uninstall, false);
        assert!(report.contains("removed"));
        assert!(!skills.join("ccpick").exists());
        assert!(skills.exists(), "only ccpick's own directory goes");
    }

    #[test]
    fn an_older_install_is_updated() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("ccpick");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("SKILL.md"), format!("old text\n{MARKER}\n")).unwrap();
        let c = catalog_with_skills(&[("one", tmp.path())]);
        assert_eq!(targets(&c)[0].state, State::Outdated);
        let (report, _) = apply(&targets(&c), Op::Install, false);
        assert!(report.contains("updated"));
        assert_eq!(targets(&c)[0].state, State::Current);
    }

    #[test]
    fn a_skill_ccpick_did_not_write_is_never_touched() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("ccpick");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("SKILL.md"), "my own skill").unwrap();
        let c = catalog_with_skills(&[("one", tmp.path())]);
        assert_eq!(targets(&c)[0].state, State::NotOurs);
        for op in [Op::Install, Op::Uninstall] {
            let (report, failed) = apply(&targets(&c), op, false);
            assert!(!failed);
            assert!(report.contains("left alone"));
        }
        assert_eq!(
            std::fs::read_to_string(dir.join("SKILL.md")).unwrap(),
            "my own skill"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_skill_is_not_ours() {
        let tmp = tempfile::tempdir().unwrap();
        let elsewhere = tmp.path().join("repo");
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::write(elsewhere.join("SKILL.md"), installed_text()).unwrap();
        let skills = tmp.path().join("skills");
        std::fs::create_dir_all(&skills).unwrap();
        std::os::unix::fs::symlink(&elsewhere, skills.join("ccpick")).unwrap();
        let c = catalog_with_skills(&[("one", &skills)]);
        assert_eq!(targets(&c)[0].state, State::NotOurs);
    }

    #[test]
    fn other_environments_are_left_alone() {
        let tmp = tempfile::tempdir().unwrap();
        let mut p = FakeProvider::default();
        p.add_source_in("win", "/w", crate::env::Env::Windows, r"C:\Users\me");
        p.skills.insert("win".into(), tmp.path().to_path_buf());
        assert!(targets(&build_fake(p)).is_empty());
    }

    #[test]
    fn no_targets_says_so() {
        let (report, failed) = apply(&[], Op::Install, false);
        assert!(!failed);
        assert!(report.contains("no agent config dir"));
    }
}
