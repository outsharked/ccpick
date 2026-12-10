//! Plain-text output for the `sources` and `list` commands.
use crate::catalog::Catalog;
use crate::format::local_time;
use crate::model::LaunchSpec;
use crate::search;
use std::fmt::Write;
use std::path::Path;

/// A path for display only: strips the verbatim-UNC prefix (`\\?\UNC\x` → `\\x`) that
/// `dunce::canonicalize` leaves on UNC paths (e.g. a WSL source seen from a Windows host), so
/// reports show the ordinary UNC form. Internal path handling keeps the canonical form as-is.
fn display_path(path: &Path) -> String {
    let s = path.display().to_string();
    match s.strip_prefix(r"\\?\UNC\") {
        Some(rest) => format!(r"\\{rest}"),
        None => s,
    }
}

pub fn describe_launch(spec: &LaunchSpec) -> String {
    let mut parts: Vec<String> = spec.env_remove.iter().map(|k| format!("-u {k}")).collect();
    parts.extend(spec.env_set.iter().map(|(k, v)| format!("{k}={v}")));
    parts.extend(spec.argv_prefix.iter().cloned());
    parts.join(" ")
}

/// agent, name, env, config dir, store, launch — one line per source, then warnings.
pub fn sources_report(catalog: &Catalog) -> String {
    let mut out = String::new();
    for (si, source) in catalog.sources.iter().enumerate() {
        let store = catalog
            .stores
            .iter()
            .find(|s| s.sources.contains(&si))
            .map(|s| display_path(&s.path))
            .unwrap_or_else(|| "-".into());
        let _ = writeln!(
            out,
            "{}\t{}\t{}\t{}\t{}\t{}",
            source.agent,
            source.name,
            source.env.id(),
            display_path(&source.config_dir),
            store,
            describe_launch(&source.launch)
        );
    }
    for warning in &catalog.warnings {
        let _ = writeln!(out, "warning: {warning}");
    }
    out
}

/// last activity, source, running pid or "-", id, cwd, title.
pub fn list_tsv(catalog: &Catalog, query: &str, visibility: search::Visibility) -> String {
    let order = search::matching(catalog, query, visibility);
    let mut out = String::new();
    for i in order {
        let s = &catalog.sessions[i];
        let _ = writeln!(
            out,
            "{}\t{}\t{}\t{}\t{}\t{}",
            local_time(s.meta.last_ts),
            catalog.sources[s.default_source].name,
            s.live
                .map(|(pid, _)| pid.to_string())
                .unwrap_or_else(|| "-".into()),
            s.meta.id,
            s.meta
                .cwd
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "-".into()),
            s.meta.title
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::fake_catalog;
    use crate::model::LaunchSpec;

    #[test]
    fn display_path_strips_verbatim_unc_prefix_only_in_reports() {
        assert_eq!(
            display_path(std::path::Path::new(
                r"\\?\UNC\wsl.localhost\Ubuntu\home\me"
            )),
            r"\\wsl.localhost\Ubuntu\home\me"
        );
        assert_eq!(
            display_path(std::path::Path::new("/plain/unix/path")),
            "/plain/unix/path"
        );
    }

    #[test]
    fn describes_launch_specs() {
        let spec = LaunchSpec {
            argv_prefix: vec!["claude".into()],
            env_set: vec![("A".into(), "1".into())],
            env_remove: vec!["B".into()],
        };
        assert_eq!(describe_launch(&spec), "-u B A=1 claude");
    }

    #[test]
    fn sources_report_lists_each_source() {
        let out = sources_report(&fake_catalog());
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[1], "fake\ttwo\tlinux\t/fake/two\t/s\tfake two");
    }

    #[test]
    fn list_includes_fuzzy_then_text_hits() {
        let c = fake_catalog();
        let all = list_tsv(&c, "", Default::default());
        assert_eq!(all.lines().count(), 4);
        let row: Vec<&str> = all.lines().nth(2).unwrap().split('\t').collect();
        assert_eq!(
            &row[1..],
            &[
                "two",
                "4242",
                "c",
                env!("CARGO_MANIFEST_DIR"),
                "Running thing"
            ]
        );

        let text = list_tsv(&c, "pineapple", Default::default());
        assert_eq!(text.lines().count(), 1);
        assert!(text.contains("\tb\t"));
    }

    #[test]
    fn list_leaves_hidden_sessions_out_unless_asked() {
        use crate::search::Visibility;
        let c = crate::catalog::fake_catalog_hiding(&["b"], 9999);
        let ids = |v| -> Vec<String> {
            list_tsv(&c, "", v)
                .lines()
                .map(|l| l.split('\t').nth(3).unwrap().to_string())
                .collect()
        };
        assert_eq!(ids(Visibility::Shown), vec!["a", "c", "d"]);
        assert_eq!(ids(Visibility::Hidden), vec!["b"]);
        assert_eq!(ids(Visibility::All).len(), 4);
        // Not even a full-text hit brings it back.
        assert!(list_tsv(&c, "pineapple", Visibility::Shown).is_empty());
    }
}
