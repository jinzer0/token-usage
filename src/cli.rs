use crate::{
    aggregate::{
        AggregateOptions, AggregateSnapshot, SessionStats, TimeBucket, aggregate_with_options,
        resolve_session,
    },
    diagnostics::{Diagnostic, Severity},
    domain::{Client, TokenStats},
    format,
    scan::ParseResult,
    sources,
    time::{self, GroupBy},
    update::{self, UpdateOptions},
};
use anyhow::{Context, Result, bail};
use chrono::{DateTime, Local, LocalResult, TimeZone, Utc};
use clap::{Args, Parser, Subcommand, ValueEnum};
use std::{collections::BTreeMap, path::PathBuf, thread};

#[derive(Debug, Parser)]
#[command(
    name = "token-usage",
    about = "Summarize local Codex, GJC, OpenCode, and isolated Claude token usage",
    version,
    args_conflicts_with_subcommands = true
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,
    pub session: Option<String>,
    #[arg(long)]
    pub json: bool,
    #[arg(long)]
    pub verbose: bool,
    #[arg(long)]
    pub tui: bool,
    #[arg(long, value_enum, default_value_t = ClientFilter::All)]
    pub client: ClientFilter,
    #[arg(long)]
    pub codex_home: Option<PathBuf>,
    #[arg(long)]
    pub gjc_home: Option<PathBuf>,
    #[arg(long, value_name = "FILE")]
    pub opencode_db: Option<PathBuf>,
    #[arg(long)]
    pub claude_home: Option<PathBuf>,
    #[arg(long)]
    pub today: bool,
    #[arg(long)]
    pub since: Option<String>,
    #[arg(long)]
    pub until: Option<String>,
    #[arg(long, value_enum)]
    pub group_by: Option<GroupBy>,
}

#[derive(Debug, Subcommand, Eq, PartialEq)]
pub enum Command {
    /// Update token-usage to the latest (or specified) GitHub release
    Update(UpdateArgs),
}

#[derive(Debug, Args, Clone, Default, Eq, PartialEq)]
pub struct UpdateArgs {
    /// Target release version or tag (e.g. 0.9.1 or v0.9.1)
    pub version: Option<String>,
    /// Check whether a newer version is available without installing
    #[arg(long)]
    pub check: bool,
    /// Reinstall even if already running the target version
    #[arg(long)]
    pub force: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
pub enum ClientFilter {
    All,
    Codex,
    Gjc,
    Opencode,
    Claude,
}

#[derive(Clone, Debug)]
pub struct TuiSnapshots {
    pub main: AggregateSnapshot,
    pub claude: AggregateSnapshot,
}

pub fn run() -> Result<()> {
    let cli = Cli::parse();
    if let Some(Command::Update(args)) = cli.command {
        return update::run(&UpdateOptions {
            version: args.version,
            check: args.check,
            force: args.force,
        });
    }
    validate(&cli)?;
    if cli.tui {
        let snapshots = build_tui_snapshots(&cli)?;
        let start_in_claude = cli.client == ClientFilter::Claude;
        let initial = match &cli.session {
            Some(selector) => {
                let target = if start_in_claude {
                    &snapshots.claude
                } else {
                    &snapshots.main
                };
                Some(resolve_session(target, selector)?.key.clone())
            }
            None => None,
        };
        return crate::ui::run_with_snapshots(snapshots, initial, start_in_claude, || {
            build_tui_snapshots(&cli)
        });
    }
    let snapshot = build_snapshot(&cli)?;
    if cli.json {
        println!("{}", format::json::render(&snapshot)?);
        return Ok(());
    }
    if let Some(group_by) = cli.group_by {
        if let Some(selector) = &cli.session {
            let session = resolve_session(&snapshot, selector)?;
            let scoped = session_timeline_snapshot(&snapshot, session, group_by)?;
            print!("{}", format::plain::timeline(&scoped, group_by));
        } else {
            print!("{}", format::plain::timeline(&snapshot, group_by));
        }
        return Ok(());
    }
    if let Some(selector) = &cli.session {
        let session = resolve_session(&snapshot, selector)?;
        print!("{}", format::plain::detail(session, cli.verbose));
    } else {
        print!("{}", format::plain::summary(&snapshot, cli.verbose));
    }
    Ok(())
}

pub fn validate(cli: &Cli) -> Result<()> {
    if cli.json && cli.tui {
        bail!("--json and --tui cannot be used together");
    }
    Ok(())
}

pub fn build_snapshot(cli: &Cli) -> Result<AggregateSnapshot> {
    if cli.client == ClientFilter::Claude {
        return build_claude_snapshot(cli);
    }
    let include_codex = matches!(cli.client, ClientFilter::All | ClientFilter::Codex);
    let include_gjc = matches!(cli.client, ClientFilter::All | ClientFilter::Gjc);
    let include_opencode = matches!(cli.client, ClientFilter::All | ClientFilter::Opencode);

    let parse_codex = || -> Result<ParseResult> {
        let root = cli
            .codex_home
            .clone()
            .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(".codex"));
        sources::codex::parse(&root)
    };
    let parse_gjc = || -> Result<ParseResult> {
        let root = cli.gjc_home.clone().unwrap_or_else(|| {
            dirs::home_dir()
                .unwrap_or_default()
                .join(".gjc/agent/sessions")
        });
        sources::gjc::parse(&root)
    };
    let parse_opencode = || -> Result<ParseResult> {
        let path = match &cli.opencode_db {
            Some(path) => path.clone(),
            None => sources::opencode::default_db_path()?,
        };
        let mut result = sources::opencode::parse(&path)?;
        if cli.opencode_db.is_some() {
            for diagnostic in &mut result.diagnostics {
                if diagnostic.code == "OpenCodeMissingDatabase" {
                    diagnostic.severity = Severity::Error;
                }
            }
        }
        Ok(result)
    };

    let enabled_count =
        usize::from(include_codex) + usize::from(include_gjc) + usize::from(include_opencode);
    let results = if enabled_count <= 1 {
        let mut results = Vec::with_capacity(enabled_count);
        if include_codex {
            results.push(parse_codex()?);
        }
        if include_gjc {
            results.push(parse_gjc()?);
        }
        if include_opencode {
            results.push(parse_opencode()?);
        }
        results
    } else {
        thread::scope(|scope| -> Result<Vec<ParseResult>> {
            let codex_handle = include_codex.then(|| scope.spawn(parse_codex));
            let gjc_handle = include_gjc.then(|| scope.spawn(parse_gjc));
            let opencode_result = include_opencode.then(parse_opencode);

            let mut results = Vec::with_capacity(enabled_count);
            if let Some(handle) = codex_handle {
                results.push(
                    handle
                        .join()
                        .map_err(|_| anyhow::anyhow!("Codex parser thread panicked"))??,
                );
            }
            if let Some(handle) = gjc_handle {
                results.push(
                    handle
                        .join()
                        .map_err(|_| anyhow::anyhow!("GJC parser thread panicked"))??,
                );
            }
            if let Some(result) = opencode_result {
                results.push(result?);
            }
            Ok(results)
        })?
    };
    let options = build_aggregate_options(cli)?;
    aggregate_with_options(results, &options)
}

pub fn build_claude_snapshot(cli: &Cli) -> Result<AggregateSnapshot> {
    let result = match &cli.claude_home {
        Some(path) => sources::claude::parse(path)?,
        None => sources::claude::parse_roots(&sources::claude::default_roots())?,
    };
    let options = build_aggregate_options(cli)?;
    aggregate_with_options(vec![result], &options)
}

pub fn build_tui_snapshots(cli: &Cli) -> Result<TuiSnapshots> {
    if cli.client == ClientFilter::Claude {
        let options = build_aggregate_options(cli)?;
        let main = aggregate_with_options(vec![], &options)?;
        let claude = build_claude_snapshot(cli)?;
        return Ok(TuiSnapshots { main, claude });
    }
    thread::scope(|scope| -> Result<TuiSnapshots> {
        let claude_handle = scope.spawn(|| build_claude_snapshot(cli));
        let main = build_snapshot(cli)?;
        let claude = match claude_handle.join() {
            Ok(Ok(snapshot)) => snapshot,
            Ok(Err(err)) => failed_claude_snapshot(cli, format!("{err:#}"))?,
            Err(_) => failed_claude_snapshot(cli, "Claude parser thread panicked".into())?,
        };
        Ok(TuiSnapshots { main, claude })
    })
}

fn failed_claude_snapshot(cli: &Cli, message: String) -> Result<AggregateSnapshot> {
    let options = build_aggregate_options(cli)?;
    let mut snapshot = aggregate_with_options(vec![], &options)?;
    snapshot.diagnostics.push(Diagnostic::error(
        Client::Claude,
        "ClaudeScanFailed",
        message,
        cli.claude_home.clone(),
        None,
    ));
    snapshot.source_counts.errors = snapshot.source_counts.errors.saturating_add(1);
    Ok(snapshot)
}

fn build_aggregate_options(cli: &Cli) -> Result<AggregateOptions> {
    Ok(AggregateOptions {
        time_selection: time::build_selection(
            cli.today,
            cli.since.as_deref(),
            cli.until.as_deref(),
            Local::now(),
        )?,
        group_by: cli.group_by,
    })
}

impl From<ClientFilter> for Option<Client> {
    fn from(value: ClientFilter) -> Self {
        match value {
            ClientFilter::All => None,
            ClientFilter::Codex => Some(Client::Codex),
            ClientFilter::Gjc => Some(Client::Gjc),
            ClientFilter::Opencode => Some(Client::OpenCode),
            ClientFilter::Claude => Some(Client::Claude),
        }
    }
}

fn session_timeline_snapshot(
    snapshot: &AggregateSnapshot,
    session: &SessionStats,
    group_by: GroupBy,
) -> Result<AggregateSnapshot> {
    let mut timeline: BTreeMap<DateTime<Utc>, TimeBucket> = BTreeMap::new();
    let mut missing_timestamp_records = 0u64;
    for day_stat in &session.daily {
        let Some(date) = day_stat.day else {
            missing_timestamp_records = missing_timestamp_records
                .checked_add(day_stat.record_count)
                .context("count overflow in records_missing_timestamp_filtered")?;
            continue;
        };
        let naive = date.and_hms_opt(12, 0, 0).context("invalid date")?;
        let local_dt = match Local.from_local_datetime(&naive) {
            LocalResult::Single(dt) | LocalResult::Ambiguous(dt, _) => dt,
            LocalResult::None => bail!("local date does not exist: {date}"),
        };
        let start = time::bucket_start(local_dt.with_timezone(&Utc), group_by)?;
        let bucket = timeline.entry(start).or_insert_with(|| TimeBucket {
            start,
            tokens: TokenStats::default(),
            record_count: 0,
        });
        bucket
            .tokens
            .checked_add_assign(&day_stat.tokens)
            .context("session timeline bucket")?;
        bucket.record_count = bucket
            .record_count
            .checked_add(day_stat.record_count)
            .context("count overflow in session timeline records")?;
    }
    let mut source_counts = snapshot.source_counts.clone();
    source_counts.records_missing_timestamp_filtered = missing_timestamp_records;
    Ok(AggregateSnapshot {
        generated_at: snapshot.generated_at,
        totals: session.tokens.clone(),
        models: Vec::new(),
        sessions: vec![session.clone()],
        dates: Vec::new(),
        timeline: timeline.into_values().collect(),
        periods: snapshot.periods.clone(),
        diagnostics: snapshot.diagnostics.clone(),
        source_counts,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn parallel_all_client_scan_preserves_order_severity_upgrade_and_errors() {
        let dir = tempfile::tempdir().unwrap();
        let codex_home = dir.path().join("codex-missing");
        let gjc_home = dir.path().join("gjc-missing");
        let opencode_db = dir.path().join("opencode-missing.db");

        let cli = Cli::try_parse_from([
            "token-usage",
            "--client",
            "all",
            "--codex-home",
            codex_home.to_str().unwrap(),
            "--gjc-home",
            gjc_home.to_str().unwrap(),
            "--opencode-db",
            opencode_db.to_str().unwrap(),
        ])
        .unwrap();

        let snapshot = build_snapshot(&cli).unwrap();
        assert_eq!(
            snapshot.source_counts.missing_roots,
            vec![codex_home.clone(), gjc_home.clone(), opencode_db]
        );
        assert_eq!(snapshot.diagnostics.len(), 1);
        assert_eq!(snapshot.diagnostics[0].code, "OpenCodeMissingDatabase");
        assert!(matches!(snapshot.diagnostics[0].severity, Severity::Error));

        let memory_cli = Cli::try_parse_from([
            "token-usage",
            "--client",
            "all",
            "--codex-home",
            codex_home.to_str().unwrap(),
            "--gjc-home",
            gjc_home.to_str().unwrap(),
            "--opencode-db",
            Path::new(":memory:").to_str().unwrap(),
        ])
        .unwrap();
        assert!(build_snapshot(&memory_cli).is_err());
    }

    #[test]
    fn claude_is_excluded_from_all_and_isolated_in_tui_snapshots() {
        let dir = tempfile::tempdir().unwrap();
        let codex_home = dir.path().join("codex-missing");
        let gjc_home = dir.path().join("gjc");
        let opencode_db = dir.path().join("opencode-missing.db");
        let claude_home = dir.path().join("claude");

        std::fs::create_dir_all(&gjc_home).unwrap();
        std::fs::write(
            gjc_home.join("gjc-sess.jsonl"),
            r#"{"type":"assistant","sessionId":"g1","timestamp":"2026-03-11T10:00:00Z","message":{"id":"gm1","role":"assistant","model":"gpt-gjc","usage":{"input_tokens":100,"output_tokens":50,"total_tokens":150}}}"#,
        )
        .unwrap();

        let claude_proj = claude_home.join("projects").join("-Users-dev-app");
        std::fs::create_dir_all(&claude_proj).unwrap();
        std::fs::write(
            claude_proj.join("c1.jsonl"),
            r#"{"type":"assistant","sessionId":"c1","cwd":"/Users/dev/app","timestamp":"2026-03-11T11:00:00Z","requestId":"req_1","message":{"id":"cm1","role":"assistant","model":"claude-sonnet-4-5-20250929","usage":{"input_tokens":200,"cache_read_input_tokens":300,"cache_creation_input_tokens":100,"output_tokens":40}}}"#,
        )
        .unwrap();

        // --client all MUST NOT include Claude
        let all_cli = Cli::try_parse_from([
            "token-usage",
            "--client",
            "all",
            "--codex-home",
            codex_home.to_str().unwrap(),
            "--gjc-home",
            gjc_home.to_str().unwrap(),
            "--opencode-db",
            opencode_db.to_str().unwrap(),
            "--claude-home",
            claude_home.to_str().unwrap(),
        ])
        .unwrap();
        let all_snap = build_snapshot(&all_cli).unwrap();
        assert_eq!(all_snap.sessions.len(), 1);
        assert_eq!(all_snap.sessions[0].key.client, Client::Gjc);
        assert_eq!(all_snap.totals.total_tokens, 150);

        // --client claude MUST include ONLY Claude
        let claude_cli = Cli::try_parse_from([
            "token-usage",
            "--client",
            "claude",
            "--codex-home",
            codex_home.to_str().unwrap(),
            "--gjc-home",
            gjc_home.to_str().unwrap(),
            "--opencode-db",
            opencode_db.to_str().unwrap(),
            "--claude-home",
            claude_home.to_str().unwrap(),
        ])
        .unwrap();
        let claude_snap = build_snapshot(&claude_cli).unwrap();
        assert_eq!(claude_snap.sessions.len(), 1);
        assert_eq!(claude_snap.sessions[0].key.client, Client::Claude);
        assert_eq!(claude_snap.totals.total_tokens, 640);

        // build_tui_snapshots keeps main and claude completely separate
        let tui_snaps = build_tui_snapshots(&all_cli).unwrap();
        assert_eq!(tui_snaps.main.sessions.len(), 1);
        assert_eq!(tui_snaps.main.totals.total_tokens, 150);
        assert_eq!(tui_snaps.claude.sessions.len(), 1);
        assert_eq!(tui_snaps.claude.totals.total_tokens, 640);
    }

    #[test]
    fn claude_snapshot_failure_does_not_block_main_tui_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let codex_home = dir.path().join("codex-missing");
        let gjc_home = dir.path().join("gjc");
        let opencode_db = dir.path().join("opencode-missing.db");
        let claude_home = dir.path().join("claude");

        std::fs::create_dir_all(&gjc_home).unwrap();
        std::fs::write(
            gjc_home.join("gjc-sess.jsonl"),
            r#"{"type":"assistant","sessionId":"g1","timestamp":"2026-03-11T10:00:00Z","message":{"id":"gm1","role":"assistant","model":"gpt-gjc","usage":{"input_tokens":100,"output_tokens":50,"total_tokens":150}}}"#,
        )
        .unwrap();

        // Trigger an aggregate overflow error in the Claude snapshot (two max-range records)
        let claude_proj = claude_home.join("projects").join("-Users-dev-bad");
        std::fs::create_dir_all(&claude_proj).unwrap();
        std::fs::write(
            claude_proj.join("overflow.jsonl"),
            [
                r#"{"type":"assistant","sessionId":"c1","timestamp":"2026-03-11T10:00:00Z","requestId":"r1","message":{"id":"m1","role":"assistant","model":"claude-opus-4-6","usage":{"input_tokens":18446744073709551614,"output_tokens":1}}}"#,
                r#"{"type":"assistant","sessionId":"c1","timestamp":"2026-03-11T10:01:00Z","requestId":"r2","message":{"id":"m2","role":"assistant","model":"claude-opus-4-6","usage":{"input_tokens":10,"output_tokens":1}}}"#,
            ]
            .join("\n"),
        )
        .unwrap();

        let cli = Cli::try_parse_from([
            "token-usage",
            "--client",
            "gjc",
            "--codex-home",
            codex_home.to_str().unwrap(),
            "--gjc-home",
            gjc_home.to_str().unwrap(),
            "--opencode-db",
            opencode_db.to_str().unwrap(),
            "--claude-home",
            claude_home.to_str().unwrap(),
        ])
        .unwrap();

        let tui_snaps = build_tui_snapshots(&cli).unwrap();
        assert_eq!(tui_snaps.main.sessions.len(), 1);
        assert_eq!(tui_snaps.main.totals.total_tokens, 150);
        assert!(tui_snaps.claude.sessions.is_empty());
        assert_eq!(tui_snaps.claude.source_counts.errors, 1);
        assert_eq!(tui_snaps.claude.diagnostics[0].code, "ClaudeScanFailed");
    }

    #[test]
    fn cli_parses_update_subcommand_and_preserves_session_selectors() {
        let cli = Cli::try_parse_from(["token-usage", "update"]).unwrap();
        assert_eq!(cli.command, Some(Command::Update(UpdateArgs::default())));
        assert_eq!(cli.session, None);

        let cli = Cli::try_parse_from(["token-usage", "update", "--check"]).unwrap();
        assert_eq!(
            cli.command,
            Some(Command::Update(UpdateArgs {
                version: None,
                check: true,
                force: false,
            }))
        );

        let cli = Cli::try_parse_from(["token-usage", "update", "v0.9.2", "--force"]).unwrap();
        assert_eq!(
            cli.command,
            Some(Command::Update(UpdateArgs {
                version: Some("v0.9.2".into()),
                check: false,
                force: true,
            }))
        );

        // Regular session selectors still work
        let cli = Cli::try_parse_from(["token-usage", "codex:abc"]).unwrap();
        assert_eq!(cli.command, None);
        assert_eq!(cli.session.as_deref(), Some("codex:abc"));

        // Escape hatch for a literal session named "update"
        let cli = Cli::try_parse_from(["token-usage", "--", "update"]).unwrap();
        assert_eq!(cli.command, None);
        assert_eq!(cli.session.as_deref(), Some("update"));

        // Top-level flags conflict with the update subcommand
        let cli = Cli::try_parse_from(["token-usage", "--client", "codex", "my-session"]).unwrap();
        assert_eq!(cli.command, None);
        assert_eq!(cli.client, ClientFilter::Codex);
        assert_eq!(cli.session.as_deref(), Some("my-session"));
    }
}
