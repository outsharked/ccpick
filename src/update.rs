//! `ccpick --update`: replaces this binary with the latest GitHub release, by running that
//! release's own installer (the one the README's install line uses) against the directory this
//! binary is in. Talks to the network through `curl`, which every supported OS ships (Windows
//! since 10 1803), so ccpick needs no HTTP client of its own.
use anyhow::{Context, Result, bail};
use std::path::Path;
#[cfg(any(windows, test))]
use std::path::PathBuf;
use std::process::Command;

const REPO: &str = env!("CARGO_PKG_REPOSITORY");

/// Checks for a newer release and installs it. Returns the exit code.
pub fn run() -> Result<i32> {
    let current = env!("CARGO_PKG_VERSION");
    let latest = latest_version()?;
    if !is_newer(&latest, current) {
        println!("ccpick {current} is the latest release");
        return Ok(0);
    }
    let exe = std::env::current_exe().context("cannot find the running ccpick")?;
    let exe = dunce::canonicalize(&exe).unwrap_or(exe);
    if is_dev_build(&exe) {
        bail!(
            "{} is a development build; ccpick {latest} is out, install it with the README's \
             install line",
            exe.display()
        );
    }
    let dir = exe
        .parent()
        .context("the running ccpick has no directory")?;
    println!("updating ccpick {current} → {latest} in {}", dir.display());

    let installer = std::env::temp_dir().join(format!(
        "ccpick-installer-{}.{}",
        std::process::id(),
        if cfg!(windows) { "ps1" } else { "sh" }
    ));
    let url = installer_url(&latest, cfg!(windows));
    let fetched = curl(&["-LsSf", "-o", &installer.to_string_lossy(), &url]);
    let result = fetched.and_then(|_| install(&installer, &exe, dir));
    let _ = std::fs::remove_file(&installer);
    result?;
    println!("ccpick is now {latest}");
    Ok(0)
}

/// The newest release's version, from where GitHub's `releases/latest` redirects to.
fn latest_version() -> Result<String> {
    let headers = curl(&["-sSfI", &format!("{REPO}/releases/latest")])?;
    parse_latest(&headers).context("GitHub didn't say which release is the latest")
}

fn curl(args: &[&str]) -> Result<String> {
    let out = Command::new("curl")
        .args(["--proto", "=https", "--tlsv1.2"])
        .args(args)
        .output()
        .context("could not run curl, which --update needs")?;
    if !out.status.success() {
        bail!(
            "curl failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Runs the downloaded installer, pointed at `dir` and told to leave PATH and shell profiles
/// alone (they were set up by the first install, or deliberately not).
#[cfg(unix)]
fn install(installer: &Path, _exe: &Path, dir: &Path) -> Result<()> {
    let status = Command::new("sh")
        .arg(installer)
        .env("CCPICK_INSTALL_DIR", dir)
        .env("CCPICK_NO_MODIFY_PATH", "1")
        .status()
        .context("could not run the installer")?;
    if !status.success() {
        bail!("the installer failed ({status})");
    }
    Ok(())
}

/// Windows won't let the installer overwrite a running exe, but it will let it be renamed: move
/// this one aside first (deleted by the next ccpick to start, see `remove_old_exe`), and put it
/// back if the install fails.
#[cfg(windows)]
fn install(installer: &Path, exe: &Path, dir: &Path) -> Result<()> {
    let old = old_exe_path(exe);
    let _ = std::fs::remove_file(&old);
    std::fs::rename(exe, &old)
        .with_context(|| format!("could not move {} aside", exe.display()))?;
    let status = Command::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(installer)
        .env("CCPICK_INSTALL_DIR", dir)
        .env("CCPICK_NO_MODIFY_PATH", "1")
        .status();
    let failed = match status {
        Ok(s) if s.success() && exe.exists() => None,
        Ok(s) => Some(format!("the installer failed ({s})")),
        Err(e) => Some(format!("could not run the installer: {e}")),
    };
    if let Some(error) = failed {
        if !exe.exists() {
            let _ = std::fs::rename(&old, exe);
        }
        bail!(error);
    }
    Ok(())
}

/// Deletes the exe a previous `--update` moved aside, which couldn't be deleted while it ran.
#[cfg(windows)]
pub fn remove_old_exe() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(old_exe_path(&exe));
    }
}

#[cfg(any(windows, test))]
fn old_exe_path(exe: &Path) -> PathBuf {
    let mut name = exe.file_name().unwrap_or_default().to_os_string();
    name.push(".old");
    exe.with_file_name(name)
}

fn installer_url(version: &str, windows: bool) -> String {
    let ext = if windows { "ps1" } else { "sh" };
    format!("{REPO}/releases/download/v{version}/ccpick-installer.{ext}")
}

/// The version out of a `Location: …/releases/tag/v1.2.3` header.
fn parse_latest(headers: &str) -> Option<String> {
    headers.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        if !name.trim().eq_ignore_ascii_case("location") {
            return None;
        }
        let tag = value.trim().rsplit_once("/tag/")?.1;
        let version = tag.strip_prefix('v').unwrap_or(tag);
        (!version.is_empty()).then(|| version.to_string())
    })
}

/// Whether release `candidate` is newer than `current`, comparing dotted numbers; a version
/// that doesn't parse is never newer.
fn is_newer(candidate: &str, current: &str) -> bool {
    fn parts(v: &str) -> Option<Vec<u64>> {
        v.split('.').map(|p| p.parse().ok()).collect()
    }
    match (parts(candidate), parts(current)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

/// A binary cargo built inside a checkout (`target/debug`, `target/release`, `target/<triple>/…`):
/// replacing it with a release would be pointless and surprising.
fn is_dev_build(exe: &Path) -> bool {
    let parts: Vec<_> = exe.components().map(|c| c.as_os_str()).collect();
    (0..parts.len()).any(|i| {
        parts[i] == "target"
            && parts[i + 1..]
                .iter()
                .any(|p| *p == "debug" || *p == "release")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_latest_version_comes_from_the_redirect() {
        let headers = "HTTP/2 302\r\ndate: x\r\nlocation: https://github.com/o/ccpick/releases/tag/v0.7.0\r\n\r\n";
        assert_eq!(parse_latest(headers).as_deref(), Some("0.7.0"));
        assert_eq!(
            parse_latest("Location: https://x/releases/tag/1.2.3\n").as_deref(),
            Some("1.2.3")
        );
        assert_eq!(parse_latest("HTTP/2 404\r\n\r\n"), None);
        assert_eq!(
            parse_latest("location: https://github.com/o/ccpick/releases\r\n"),
            None
        );
    }

    #[test]
    fn versions_compare_numerically() {
        assert!(is_newer("0.7.0", "0.6.1"));
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(is_newer("1.0.0", "0.99.0"));
        assert!(!is_newer("0.6.1", "0.6.1"));
        assert!(!is_newer("0.6.0", "0.6.1"));
        assert!(!is_newer("0.7.0-rc1", "0.6.1"));
    }

    #[test]
    fn installers_are_pinned_to_the_version() {
        assert_eq!(
            installer_url("0.7.0", false),
            format!("{REPO}/releases/download/v0.7.0/ccpick-installer.sh")
        );
        assert!(installer_url("0.7.0", true).ends_with("/v0.7.0/ccpick-installer.ps1"));
    }

    #[test]
    fn development_builds_are_recognised() {
        assert!(is_dev_build(Path::new(
            "/home/me/code/ccpick/target/debug/ccpick"
        )));
        assert!(is_dev_build(Path::new(
            "/c/ccpick/target/x86_64-pc-windows-gnu/release/ccpick.exe"
        )));
        assert!(!is_dev_build(Path::new("/home/me/.local/bin/ccpick")));
        assert!(!is_dev_build(Path::new("/opt/target/bin/ccpick")));
    }

    #[test]
    fn the_old_exe_sits_next_to_the_new_one() {
        assert_eq!(
            old_exe_path(Path::new("/x/ccpick.exe")),
            PathBuf::from("/x/ccpick.exe.old")
        );
    }
}
