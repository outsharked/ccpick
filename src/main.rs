use anyhow::{Context, Result};
use ccpick::cache::{Cache, default_cache_path};
use ccpick::{catalog, config, export, format, hidden, launch, report, search, skill, ui};
use clap::Parser;
use std::path::PathBuf;

/// Find and resume coding-agent sessions (Claude Code) across config directories.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// Initial search query
    query: Vec<String>,
    /// Extra config directory to include (repeatable)
    #[arg(long = "config-dir", value_name = "DIR", global = true)]
    config_dirs: Vec<PathBuf>,
    /// Config file (default: ~/.config/ccpick/config.toml)
    #[arg(long, value_name = "FILE", global = true)]
    config: Option<PathBuf>,
    /// Don't read or write the metadata cache
    #[arg(long, global = true)]
    no_cache: bool,
    /// Update ccpick to the latest release, in place
    #[arg(long, conflicts_with = "query")]
    update: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(clap::Subcommand)]
enum Command {
    /// Print resolved sources and stores
    Sources,
    /// Print matching sessions as TSV
    List {
        /// Only sessions matching this query
        query: Vec<String>,
        /// List only hidden sessions (to find one to unhide)
        #[arg(long)]
        hidden: bool,
    },
    /// Print recent sessions as JSON, for an LLM to summarise
    ///
    /// One JSON array, one session per line, most recently active first. Each session has its
    /// title, project, branch, timestamps and message count, plus `source`, a paste-ready
    /// `resume_command`, `opening_prompt` (the first user message) and `tail` (the end of the
    /// conversation, role-labelled), each capped.
    Export {
        /// Only sessions matching this query
        query: Vec<String>,
        /// Only sessions active since: an age (36h, 14d, 2w) or a date (2026-09-01)
        #[arg(long, default_value = "14d", value_name = "AGE|DATE")]
        since: String,
        /// Max chars of the opening prompt (0 omits it)
        #[arg(long, default_value_t = 300, value_name = "N")]
        head_chars: usize,
        /// Max chars of the end of the conversation (0 omits it)
        #[arg(long, default_value_t = 700, value_name = "N")]
        tail_chars: usize,
        /// Include sessions you've hidden
        #[arg(long)]
        include_hidden: bool,
    },
    /// Print one session's full conversation, by id (or unique id prefix)
    ///
    /// Conversation text only (no tool payloads), as a readable transcript or, with
    /// `--format json`, one JSON object. Find ids with `ccpick export` or `ccpick list`.
    Show {
        /// Session id or unique prefix
        id: String,
        /// Output format
        #[arg(long, value_enum, default_value_t = ShowFormat::Text)]
        format: ShowFormat,
        /// Cap each message at N chars (0 = no cap)
        #[arg(long, default_value_t = 0, value_name = "N")]
        max_chars: usize,
    },
    /// Hide sessions from ccpick's lists, by id (or unique id prefix)
    ///
    /// Nothing is deleted: the session is only left out of the TUI, `list`, `export` and the web
    /// portal until it's unhidden, or until it's active again (resuming it brings it back).
    Hide {
        /// Session ids or unique prefixes
        #[arg(required = true)]
        ids: Vec<String>,
    },
    /// Bring hidden sessions back, by id (or unique id prefix); `list --hidden` finds them
    Unhide {
        /// Session ids or unique prefixes
        #[arg(required = true)]
        ids: Vec<String>,
    },
    /// Install the agent skill that lets Claude search your sessions with ccpick
    ///
    /// Writes `skills/ccpick/SKILL.md` into every Claude config dir ccpick finds (each ccs
    /// account, ~/.claude, $CLAUDE_CONFIG_DIR, configured dirs), once per skills dir. A skill
    /// ccpick didn't write is never touched. With no action, shows where it's installed.
    Skill {
        #[arg(value_enum, default_value_t = SkillAction::Status)]
        action: SkillAction,
        /// Show what would change without writing anything
        #[arg(long)]
        dry_run: bool,
    },
    /// Serve the session list as a local web page
    #[cfg(feature = "web")]
    Web {
        /// Port to listen on (default: chosen by the OS)
        #[arg(long, default_value_t = 0)]
        port: u16,
        /// Seconds between refreshes
        #[arg(long, default_value_t = 10)]
        refresh: u64,
        /// Print the URL instead of opening a browser
        #[arg(long)]
        no_open: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum SkillAction {
    Status,
    Install,
    Uninstall,
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum ShowFormat {
    Text,
    Json,
}

fn main() {
    match run() {
        Ok(code) => std::process::exit(code),
        Err(err) => {
            eprintln!("ccpick: {err:#}");
            std::process::exit(2);
        }
    }
}

fn run() -> Result<i32> {
    let cli = Cli::parse();
    #[cfg(windows)]
    ccpick::update::remove_old_exe();
    if cli.update {
        if cli.command.is_some() {
            anyhow::bail!("--update doesn't go with a command");
        }
        return ccpick::update::run();
    }
    let config_path = cli.config.clone().or_else(config::default_config_path);
    let settings = config::load_settings(config_path.as_deref(), cli.config_dirs.clone())?;
    let mut cache = match (cli.no_cache, default_cache_path()) {
        (false, Some(path)) => Cache::load(path),
        _ => Cache::in_memory(),
    };

    #[cfg(feature = "web")]
    if let Some(Command::Web {
        port,
        refresh,
        no_open,
    }) = cli.command
    {
        ccpick::web::run(
            settings,
            cache,
            ccpick::web::WebOptions {
                port,
                refresh,
                open: !no_open,
            },
        )?;
        return Ok(0);
    }

    let catalog = catalog::build_from_settings(&settings, &mut cache)?;
    if let Err(err) = cache.save() {
        eprintln!("ccpick: warning: could not write cache: {err}");
    }

    if let Some(Command::Sources) = cli.command {
        print!("{}", report::sources_report(&catalog));
        return Ok(0);
    }
    if let Some(Command::Skill { action, dry_run }) = cli.command {
        let op = match action {
            SkillAction::Status => skill::Op::Status,
            SkillAction::Install => skill::Op::Install,
            SkillAction::Uninstall => skill::Op::Uninstall,
        };
        let (out, failed) = skill::apply(&skill::targets(&catalog), op, dry_run);
        print!("{out}");
        return Ok(if failed { 1 } else { 0 });
    }
    if catalog.sources.is_empty() {
        eprintln!("ccpick: no session sources found");
        for warning in &catalog.warnings {
            eprintln!("  {warning}");
        }
        return Ok(1);
    }
    match &cli.command {
        Some(Command::List { query, hidden }) => {
            let visibility = if *hidden {
                search::Visibility::Hidden
            } else {
                search::Visibility::Shown
            };
            print!(
                "{}",
                report::list_tsv(&catalog, &query.join(" "), visibility)
            );
            return Ok(0);
        }
        Some(Command::Hide { ids }) => return set_hidden(&settings, &catalog, ids, true),
        Some(Command::Unhide { ids }) => return set_hidden(&settings, &catalog, ids, false),
        Some(Command::Export {
            query,
            since,
            head_chars,
            tail_chars,
            include_hidden,
        }) => {
            let opts = export::ExportOptions {
                visibility: if *include_hidden {
                    search::Visibility::All
                } else {
                    search::Visibility::Shown
                },
                since_ms: export::parse_since(since, format::now_ms())
                    .map_err(anyhow::Error::msg)?,
                head_chars: *head_chars,
                tail_chars: *tail_chars,
            };
            print!("{}", export::export_json(&catalog, &query.join(" "), opts));
            return Ok(0);
        }
        Some(Command::Show {
            id,
            format,
            max_chars,
        }) => {
            let json = matches!(format, ShowFormat::Json);
            match export::show_session(&catalog, id, json, *max_chars) {
                Ok(out) => print!("{out}"),
                Err(err) => {
                    eprintln!("ccpick: {err}");
                    return Ok(1);
                }
            }
            return Ok(0);
        }
        _ => {}
    }
    let query = cli.query.join(" ");
    let hidden_path = settings.hidden_path.clone();
    let mut save_hidden = move |agent: &str, id: &str, hide: bool| {
        let path = hidden_path.as_deref().context(NO_STATE_DIR)?;
        hidden::set_hidden(path, &[(agent.into(), id.into())], hide, format::now_ms())
    };
    let rebuild = move || {
        let catalog = catalog::build_from_settings(&settings, &mut cache);
        if catalog.is_ok()
            && let Err(err) = cache.save()
        {
            eprintln!("ccpick: warning: could not write cache: {err}");
        }
        catalog
    };
    match ui::run(
        std::sync::Arc::new(catalog),
        &query,
        rebuild,
        &mut save_hidden,
    )? {
        Some(plan) => launch_session(&plan),
        None => Ok(0),
    }
}

const NO_STATE_DIR: &str = "no state directory to keep the hidden list in";

/// `ccpick hide` / `ccpick unhide`: resolves every id first, so one bad id changes nothing.
fn set_hidden(
    settings: &config::Settings,
    catalog: &catalog::Catalog,
    ids: &[String],
    hide: bool,
) -> Result<i32> {
    let path = settings.hidden_path.as_deref().context(NO_STATE_DIR)?;
    let mut found = Vec::new();
    for id in ids {
        match catalog.resolve_id(id) {
            Ok(idx) => found.push(idx),
            Err(err) => {
                eprintln!("ccpick: {err}");
                return Ok(1);
            }
        }
    }
    let keys: Vec<(String, String)> = found
        .iter()
        .map(|&i| {
            let meta = &catalog.sessions[i].meta;
            (meta.agent.clone(), meta.id.clone())
        })
        .collect();
    hidden::set_hidden(path, &keys, hide, format::now_ms())?;
    let verb = if hide { "hidden" } else { "unhidden" };
    for &i in &found {
        let meta = &catalog.sessions[i].meta;
        println!("{verb}\t{}\t{}", meta.id, meta.title);
    }
    Ok(0)
}

#[cfg(unix)]
fn launch_session(plan: &ccpick::model::LaunchPlan) -> Result<i32> {
    let err = launch::exec(plan);
    anyhow::bail!("failed to launch {}: {err}", plan.argv.join(" "))
}

#[cfg(windows)]
fn launch_session(plan: &ccpick::model::LaunchPlan) -> Result<i32> {
    launch::run_and_wait(plan)
        .map_err(|err| anyhow::anyhow!("failed to launch {}: {err}", plan.argv.join(" ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Cli, clap::Error> {
        Cli::try_parse_from(std::iter::once("ccpick").chain(args.iter().copied()))
    }

    fn strings(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn bare_words_are_the_tui_query() {
        let cli = parse(&["docker", "build"]).unwrap();
        assert!(cli.command.is_none());
        assert_eq!(cli.query, strings(&["docker", "build"]));
    }

    #[test]
    fn list_takes_a_query() {
        match parse(&["list", "docker", "build"]).unwrap().command {
            Some(Command::List { query, hidden }) => {
                assert_eq!(query, strings(&["docker", "build"]));
                assert!(!hidden);
            }
            _ => panic!("expected list"),
        }
    }

    #[test]
    fn sources_is_a_command() {
        assert!(matches!(
            parse(&["sources"]).unwrap().command,
            Some(Command::Sources)
        ));
    }

    #[test]
    fn export_defaults() {
        match parse(&["export"]).unwrap().command {
            Some(Command::Export {
                query,
                since,
                head_chars,
                tail_chars,
                include_hidden,
            }) => {
                assert!(!include_hidden);
                assert!(query.is_empty());
                assert_eq!(since, "14d");
                assert_eq!(head_chars, 300);
                assert_eq!(tail_chars, 700);
            }
            _ => panic!("expected export"),
        }
    }

    #[test]
    fn export_options_and_query() {
        let args = [
            "export",
            "--since",
            "2026-09-01",
            "--head-chars",
            "0",
            "--tail-chars",
            "50",
            "ingress",
        ];
        match parse(&args).unwrap().command {
            Some(Command::Export {
                query,
                since,
                head_chars,
                tail_chars,
                ..
            }) => {
                assert_eq!(query, strings(&["ingress"]));
                assert_eq!(since, "2026-09-01");
                assert_eq!(head_chars, 0);
                assert_eq!(tail_chars, 50);
            }
            _ => panic!("expected export"),
        }
    }

    #[test]
    fn shared_flags_work_after_a_command() {
        let cli = parse(&["export", "--no-cache", "--config-dir", "/x"]).unwrap();
        assert!(cli.no_cache);
        assert_eq!(cli.config_dirs, vec![PathBuf::from("/x")]);
    }

    #[test]
    fn double_dash_searches_for_a_command_name() {
        for word in ["list", "export", "sources", "hide", "unhide", "skill"] {
            let cli = parse(&["--", word]).unwrap();
            assert!(cli.command.is_none(), "{word}");
            assert_eq!(cli.query, strings(&[word]));
        }
    }

    #[test]
    fn hide_and_unhide_need_ids() {
        assert!(parse(&["hide"]).is_err());
        match parse(&["unhide", "ab", "cd"]).unwrap().command {
            Some(Command::Unhide { ids }) => assert_eq!(ids, strings(&["ab", "cd"])),
            _ => panic!("expected unhide"),
        }
    }

    #[test]
    fn list_and_export_take_hidden_flags() {
        assert!(matches!(
            parse(&["list", "--hidden"]).unwrap().command,
            Some(Command::List { hidden: true, .. })
        ));
        assert!(matches!(
            parse(&["export", "--include-hidden"]).unwrap().command,
            Some(Command::Export {
                include_hidden: true,
                ..
            })
        ));
    }

    #[test]
    fn skill_defaults_to_status() {
        assert!(matches!(
            parse(&["skill"]).unwrap().command,
            Some(Command::Skill {
                action: SkillAction::Status,
                dry_run: false
            })
        ));
        assert!(matches!(
            parse(&["skill", "install", "--dry-run"]).unwrap().command,
            Some(Command::Skill {
                action: SkillAction::Install,
                dry_run: true
            })
        ));
    }

    #[test]
    fn update_is_a_flag_not_a_query() {
        let cli = parse(&["--update"]).unwrap();
        assert!(cli.update);
        assert!(cli.query.is_empty());
        assert!(parse(&["--update", "docker"]).is_err());
        assert!(
            !parse(&["update"]).unwrap().update,
            "a bare word is still a search"
        );
    }

    #[test]
    fn the_old_flags_are_gone() {
        assert!(parse(&["--list"]).is_err());
        assert!(parse(&["--sources"]).is_err());
    }
}
