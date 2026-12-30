use chrono::{TimeZone, Utc};
use clap::Parser;
use predicates::prelude::PredicateBooleanExt;
use std::{fs, path::Path};
use tempfile::tempdir;
use token_usage::{
    aggregate::{AggregateOptions, aggregate, aggregate_with_options, resolve_session},
    cli,
    domain::Client,
    sources,
    time::{self, GroupBy},
};

use token_usage::{
    aggregate::{ModelStats, SessionStats},
    domain::{ReasoningEffort, SessionId, SessionKey, TokenStats, UsageRecord},
    scan::{ParseResult, ScanSummary},
};

#[test]
fn native_three_source_fixture_matches_independent_token_and_date_ledger() {
    use serde_json::json;
    let dir = tempdir().unwrap();
    let codex_root = dir.path().join("codex");
    let codex_sessions = codex_root.join("sessions");
    fs::create_dir_all(&codex_sessions).unwrap();
    let token_event = json!({"type":"event_msg","timestamp":"2026-03-11T12:00:00Z",
        "payload":{"type":"token_count","info":{
            "total_token_usage":{"total_tokens":10},
            "last_token_usage":{"input_tokens":7,"cached_input_tokens":2,
                "output_tokens":3,"reasoning_output_tokens":1,"total_tokens":10}}}});
    fs::write(
        codex_sessions.join("rollout-name.jsonl"),
        format!(
            "{}\n{}\n{token_event}\n{token_event}\n",
            json!({"type":"session_meta","payload":{"id":"same"}}),
            json!({"type":"turn_context","payload":{"model":"codex-model","effort":"high"}}),
        ),
    )
    .unwrap();
    let gjc_root = dir.path().join("gjc");
    fs::create_dir(&gjc_root).unwrap();
    fs::write(
        gjc_root.join("session.jsonl"),
        format!(
            "{}\n{}\n",
            json!({"type":"session","id":"same"}),
            json!({"type":"message","id":"m","timestamp":"2026-03-11T12:00:00Z",
            "message":{"role":"assistant","model":"gjc-model",
                "usage":{"input":3,"cacheRead":5,"cacheWrite":2,"output":4,"totalTokens":14}}}),
        ),
    )
    .unwrap();
    let db_path = dir.path().join("opencode.db");
    let db = rusqlite::Connection::open(&db_path).unwrap();
    db.execute_batch(
        "CREATE TABLE session(id TEXT PRIMARY KEY,parent_id TEXT,title TEXT);
        CREATE TABLE message(id TEXT PRIMARY KEY,session_id TEXT,time_created INTEGER,data TEXT);
        INSERT INTO session VALUES('same',NULL,'same');",
    )
    .unwrap();
    let at = "2026-03-11T12:00:00Z"
        .parse::<chrono::DateTime<Utc>>()
        .unwrap();
    let data = json!({"role":"assistant","providerID":"p","modelID":"m",
        "time":{"created":at.timestamp_millis()},
        "tokens":{"input":2,"cache":{"read":1,"write":1},"output":1,"reasoning":1}});
    db.execute(
        "INSERT INTO message VALUES('m','same',?1,?2)",
        rusqlite::params![at.timestamp_millis(), data.to_string()],
    )
    .unwrap();
    let snapshot = aggregate(vec![
        sources::codex::parse(&codex_root).unwrap(),
        sources::gjc::parse(&gjc_root).unwrap(),
        sources::opencode::parse(&db_path).unwrap(),
    ])
    .unwrap();
    // Independent hand calculation: total 10+14+6; input 7+10+4; output 3+4+2.
    assert_eq!(
        snapshot.totals,
        daily_tokens([30, 21, 10, 8, 3, 9, 2], true)
    );
    assert_eq!(snapshot.sessions.len(), 3);
    assert_eq!(snapshot.dates.len(), 1);
    assert_eq!(
        snapshot.dates[0].day,
        Some(at.with_timezone(&chrono::Local).date_naive())
    );
    assert_eq!(snapshot.dates[0].tokens, snapshot.totals);
    assert_eq!(snapshot.dates[0].record_count, 3);
    assert_eq!(snapshot.dates[0].sessions.len(), 3);
    for (client, total) in [("codex", 10), ("gjc", 14), ("opencode", 6)] {
        let session = resolve_session(&snapshot, &format!("{client}:same")).unwrap();
        assert_eq!(session.tokens.total_tokens, total);
        assert_eq!(session.last_used_at, Some(at));
        daily_assert_partition(session);
    }
    assert_eq!(snapshot.source_counts.errors, 0);
    assert_eq!(snapshot.source_counts.records_skipped, 1);
}

#[test]
fn cli_prints_version() {
    let mut cmd = assert_cmd::Command::cargo_bin("token-usage").unwrap();
    cmd.arg("--version")
        .assert()
        .success()
        .stdout(predicates::str::contains(env!("CARGO_PKG_VERSION")));
}

#[test]
fn codex_fixture_parses_usage_and_index_name() {
    let result = sources::codex::parse(Path::new("tests/fixtures/codex")).unwrap();
    assert_eq!(result.summary.records_emitted, 2);
    assert_eq!(
        result.records[0].session_name.as_deref(),
        Some("Codex Fixture")
    );
    assert_eq!(result.records[0].tokens.input_total, 100);
    assert_eq!(result.records[0].tokens.cache_read, 20);
    assert_eq!(result.records[0].tokens.reasoning_known, 10);
}

#[test]
fn codex_thread_name_keeps_rollups_on_one_terminal_line_and_preserves_raw_json() {
    use token_usage::format::plain;
    let dir = tempdir().unwrap();
    let root = rollup_source_fixture(dir.path(), Client::Codex);
    let name = "UI\r\n review\t작업";
    let index = serde_json::json!({"id": ROLLUP_ROOT, "thread_name": name}).to_string();
    fs::write(root.join("session_index.jsonl"), &index).unwrap();
    let snapshot = aggregate(vec![sources::codex::parse(&root).unwrap()]).unwrap();
    let session = snapshot
        .sessions
        .iter()
        .find(|s| s.key.id.0 == ROLLUP_ROOT)
        .unwrap();
    assert!(plain::summary(&snapshot, false).contains("UI review 작업 "));
    assert!(plain::detail(session, false).contains("name UI review 작업\n"));
    assert_eq!(serde_json::to_value(session).unwrap()["name"], name);
    assert_eq!(
        fs::read_to_string(root.join("session_index.jsonl")).unwrap(),
        index
    );
}

#[test]
fn gjc_fixture_deduplicates_and_keeps_parent() {
    let result = sources::gjc::parse(Path::new("tests/fixtures/gjc")).unwrap();
    assert_eq!(result.summary.records_emitted, 1);
    assert_eq!(result.summary.records_skipped, 1);
    assert_eq!(
        result.records[0].parent_session_key.as_ref().unwrap().id.0,
        "parent"
    );
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.code == "GjcDuplicateMessageSkipped")
    );
}

#[test]
fn aggregate_keeps_source_qualified_sessions_separate() {
    let codex = sources::codex::parse(Path::new("tests/fixtures/codex")).unwrap();
    let gjc = sources::gjc::parse(Path::new("tests/fixtures/gjc")).unwrap();
    let snapshot = aggregate(vec![codex, gjc]).unwrap();
    assert!(
        snapshot
            .sessions
            .iter()
            .any(|s| s.key.client == Client::Codex && s.key.id.0 == "abc")
    );
    assert!(
        snapshot
            .sessions
            .iter()
            .any(|s| s.key.client == Client::Gjc && s.key.id.0 == "same")
    );
    assert!(resolve_session(&snapshot, "codex:abc").is_ok());
}

#[test]
fn clap_accepts_json_tui_conflict_before_runtime_validation() {
    let cli = <cli::Cli as Parser>::try_parse_from(["token-usage", "--json", "--tui"]).unwrap();
    assert!(cli::validate(&cli).is_err());
}

#[test]
fn clap_rejects_bad_group_by() {
    let err = <cli::Cli as Parser>::try_parse_from(["token-usage", "--group-by", "hour"]);
    assert!(err.is_err());
}

#[test]
fn time_parser_rejects_invalid_since_and_inverted_range() {
    let now = chrono::Local
        .with_ymd_and_hms(2026, 9, 14, 12, 0, 0)
        .unwrap();
    assert!(time::build_selection(false, Some("bad"), None, now).is_err());
    assert!(time::build_selection(false, Some("2026-09-10"), Some("2026-09-01"), now).is_err());
}

#[test]
fn gjc_parser_survives_malformed_missing_timestamp_unknown_effort_and_duplicates() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("session.jsonl");
    fs::write(&path, concat!(
        "{\"type\":\"session\",\"id\":\"s\",\"title\":\"Parser Torture\"}\n",
        "not-json\n",
        "{\"type\":\"thinking_level_change\",\"thinkingLevel\":\"ultra\"}\n",
        "{\"type\":\"message\",\"id\":\"a\",\"timestamp\":\"2026-09-08T00:00:00Z\",\"message\":{\"role\":\"assistant\",\"model\":\"m\",\"usage\":{\"input\":100,\"output\":25,\"totalTokens\":125,\"reasoningTokens\":5}}}\n",
        "{\"type\":\"message\",\"id\":\"a\",\"timestamp\":\"2026-09-08T00:00:00Z\",\"message\":{\"role\":\"assistant\",\"model\":\"m\",\"usage\":{\"input\":100,\"output\":25,\"totalTokens\":125}}}\n",
        "{\"type\":\"message\",\"id\":\"b\",\"timestamp\":\"bad\",\"message\":{\"role\":\"assistant\",\"model\":\"m\",\"usage\":{\"input\":9007199254740991,\"output\":1,\"totalTokens\":9007199254740992}}}\n",
        "{\"type\":\"message\",\"id\":\"c\",\"message\":{\"role\":\"assistant\",\"model\":\"m\",\"usage\":{\"input\":1,\"output\":2,\"totalTokens\":3}}}\n",
        "{\"type\":\"message\",\"id\":\"missing-model\",\"message\":{\"role\":\"assistant\",\"usage\":{\"input\":1,\"output\":1,\"totalTokens\":2}}}\n"
    )).unwrap();

    let result = sources::gjc::parse(dir.path()).unwrap();
    assert_eq!(result.summary.records_emitted, 3);
    assert!(result.summary.records_skipped >= 3);
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.code == "GjcMalformedLine")
    );
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.code == "GjcInvalidTimestamp")
    );
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.code == "GjcDuplicateMessageSkipped")
    );
    assert_eq!(
        result.records[0].reasoning_effort.as_ref().unwrap().label(),
        "ultra"
    );
}

#[test]
fn parsers_handle_empty_and_missing_directories() {
    let dir = tempdir().unwrap();
    assert!(
        sources::gjc::parse(dir.path())
            .unwrap()
            .summary
            .empty_roots
            .contains(&dir.path().to_path_buf())
    );
    assert!(
        !sources::gjc::parse(&dir.path().join("missing"))
            .unwrap()
            .summary
            .missing_roots
            .is_empty()
    );
    fs::write(dir.path().join("empty.jsonl"), "").unwrap();
    assert_eq!(
        sources::gjc::parse(dir.path())
            .unwrap()
            .summary
            .records_emitted,
        0
    );
}

#[test]
fn codex_cumulative_reset_and_stale_are_skipped_but_later_lines_continue() {
    let dir = tempdir().unwrap();
    let sessions = dir.path().join("sessions");
    fs::create_dir_all(&sessions).unwrap();
    fs::write(
        sessions.join("rollout-c.jsonl"),
        concat!(
            "{\"turn_context\":{\"model\":\"m\"}}\n",
            "{\"timestamp\":\"2026-09-08T00:00:00Z\",\"token_count\":{\"total_tokens\":100}}\n",
            "{\"timestamp\":\"2026-09-08T00:01:00Z\",\"token_count\":{\"total_tokens\":90}}\n",
            "{\"timestamp\":\"2026-09-08T00:02:00Z\",\"token_count\":{\"total_tokens\":90}}\n",
            "{\"timestamp\":\"2026-09-08T00:03:00Z\",\"token_count\":{\"total_tokens\":150}}\n"
        ),
    )
    .unwrap();
    let result = sources::codex::parse(dir.path()).unwrap();
    assert_eq!(result.summary.records_emitted, 2);
    assert!(result.summary.records_skipped >= 2);
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.code == "CodexNonPositiveDelta")
    );
    assert_eq!(
        result
            .records
            .iter()
            .map(|r| r.tokens.total_tokens)
            .sum::<u64>(),
        160
    );
}

#[test]
fn time_aggregation_filters_and_groups_by_day_week_month() {
    let dir = tempdir().unwrap();
    let local_time = |month, day, hour, minute, second| {
        chrono::Local
            .with_ymd_and_hms(2026, month, day, hour, minute, second)
            .unwrap()
            .with_timezone(&Utc)
            .to_rfc3339()
    };
    let mut lines = vec![serde_json::json!({"type":"session","id":"s"}).to_string()];
    for (id, at, input, output, total, reasoning) in [
        ("old", Some(local_time(8, 30, 23, 59, 59)), 1, 1, 2, None),
        ("a", Some(local_time(9, 1, 0, 0, 0)), 10, 5, 15, Some(2)),
        ("b", Some(local_time(9, 2, 0, 0, 0)), 20, 5, 25, Some(3)),
        ("no-ts", None, 100, 100, 200, None),
    ] {
        lines.push(
            serde_json::json!({"type":"message","id":id,"timestamp":at,
            "message":{"role":"assistant","model":"m","usage":{
                "input":input,"output":output,"totalTokens":total,"reasoningTokens":reasoning}}})
            .to_string(),
        );
    }
    fs::write(dir.path().join("session.jsonl"), lines.join("\n")).unwrap();
    let parsed = sources::gjc::parse(dir.path()).unwrap();
    let selection = time::build_selection(
        false,
        Some("2026-09-01"),
        Some("2026-09-02"),
        chrono::Local
            .with_ymd_and_hms(2026, 9, 14, 12, 0, 0)
            .unwrap(),
    )
    .unwrap();
    let snapshot = aggregate_with_options(
        vec![parsed],
        &AggregateOptions {
            time_selection: selection,
            group_by: Some(GroupBy::Day),
        },
    )
    .unwrap();
    assert_eq!(snapshot.sessions[0].tokens.total_tokens, 40);
    assert_eq!(snapshot.timeline.len(), 2);
    assert_eq!(
        snapshot
            .timeline
            .iter()
            .map(|b| b.tokens.total_tokens)
            .sum::<u64>(),
        40
    );
    assert_eq!(snapshot.source_counts.records_missing_timestamp_filtered, 1);
    assert_eq!(snapshot.source_counts.records_time_filtered, 1);

    let parsed = sources::gjc::parse(dir.path()).unwrap();
    let week = aggregate_with_options(
        vec![parsed],
        &AggregateOptions {
            time_selection: Default::default(),
            group_by: Some(GroupBy::Week),
        },
    )
    .unwrap();
    assert!(week.timeline.iter().any(|b| b.record_count >= 2));

    let parsed = sources::gjc::parse(dir.path()).unwrap();
    let month = aggregate_with_options(
        vec![parsed],
        &AggregateOptions {
            time_selection: Default::default(),
            group_by: Some(GroupBy::Month),
        },
    )
    .unwrap();
    assert!(month.timeline.iter().any(|b| b.tokens.total_tokens == 40));
}

#[test]
fn today_filter_uses_injected_clock_for_non_flaky_tests() {
    let now = chrono::Local
        .with_ymd_and_hms(2026, 9, 14, 12, 0, 0)
        .unwrap();
    let selection = time::build_selection(true, None, None, now).unwrap();
    assert_eq!(
        selection.contains(Some(
            chrono::Local
                .with_ymd_and_hms(2026, 9, 14, 9, 0, 0)
                .unwrap()
                .with_timezone(&Utc)
        )),
        time::TimeMatch::Included
    );
    for (day, hour, minute, second) in [(13, 23, 59, 59), (15, 0, 0, 0)] {
        assert_eq!(
            selection.contains(Some(
                chrono::Local
                    .with_ymd_and_hms(2026, 9, day, hour, minute, second)
                    .unwrap()
                    .with_timezone(&Utc)
            )),
            time::TimeMatch::OutsideRange
        );
    }
    assert_ne!(selection.contains(None), time::TimeMatch::Included);
}

fn opencode_database(dir: &Path, input: u64, messages: usize) -> std::path::PathBuf {
    let path = dir.join("opencode.db");
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch("CREATE TABLE session (id TEXT PRIMARY KEY, parent_id TEXT, title TEXT);
        CREATE TABLE message (id TEXT PRIMARY KEY, session_id TEXT, time_created INTEGER, data TEXT);
        INSERT INTO session VALUES ('root', NULL, 'OpenCode Root'), ('child', 'root', 'Child');").unwrap();
    for index in 0..messages {
        let data = serde_json::json!({
            "role": "assistant", "providerID": "provider", "modelID": "model",
            "time": {"created": 1_800_000_000_000_i64, "completed": 1_800_000_000_100_i64},
            "tokens": {"input": input, "output": 0, "reasoning": 0,
                "cache": {"read": 0, "write": 0}}
        });
        db.execute(
            "INSERT INTO message VALUES (?1, 'child', 1800000000000, ?2)",
            rusqlite::params![format!("message-{index}"), data.to_string()],
        )
        .unwrap();
    }
    path
}

#[test]
fn opencode_cli_integrates_all_sources_and_root_details() {
    let dir = tempdir().unwrap();
    let path = opencode_database(dir.path(), 20, 1);
    let output = assert_cmd::Command::cargo_bin("token-usage")
        .unwrap()
        .args([
            "--client",
            "all",
            "--codex-home",
            "tests/fixtures/codex",
            "--gjc-home",
            "tests/fixtures/gjc",
            "--json",
            "--opencode-db",
        ])
        .arg(&path)
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let json: serde_json::Value = serde_json::from_slice(&output).unwrap();
    let sessions = json["sessions"].as_array().unwrap();
    assert!(sessions.iter().any(|s| s["key"]["client"] == "codex"));
    assert!(sessions.iter().any(|s| s["key"]["client"] == "gjc"));
    let opencode = sessions
        .iter()
        .find(|s| s["key"]["client"] == "opencode")
        .unwrap();
    assert_eq!(opencode["key"]["id"], "root");
    assert_eq!(opencode["tokens"]["total_tokens"], 20);
    assert_eq!(opencode["models"][0]["model"], "provider/model");
    assert_cmd::Command::cargo_bin("token-usage")
        .unwrap()
        .args(["--client", "opencode", "--opencode-db"])
        .arg(&path)
        .arg("opencode:root")
        .assert()
        .success()
        .stdout(predicates::str::contains("OpenCode Root"));
    assert_cmd::Command::cargo_bin("token-usage")
        .unwrap()
        .args(["--client", "opencode", "--opencode-db"])
        .arg(&path)
        .args(["--group-by", "day"])
        .assert()
        .success()
        .stdout(predicates::str::contains("20"));
}

#[test]
fn explicit_missing_database_is_diagnostic_and_unselected_source_is_not_read() {
    let dir = tempdir().unwrap();
    let missing = dir.path().join("missing.db");
    let output = assert_cmd::Command::cargo_bin("token-usage")
        .unwrap()
        .args(["--client", "opencode", "--json", "--opencode-db"])
        .arg(&missing)
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let json: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(json["source_counts"]["errors"], 1);
    assert!(
        json["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["code"] == "OpenCodeMissingDatabase" && d["severity"] == "error")
    );
    assert!(!missing.exists());
    let output = assert_cmd::Command::cargo_bin("token-usage")
        .unwrap()
        .args([
            "--client",
            "gjc",
            "--gjc-home",
            "tests/fixtures/gjc",
            "--json",
            "--opencode-db",
        ])
        .arg(&missing)
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let json: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(json["source_counts"]["errors"], 0);
    assert!(
        json["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .all(|d| d["client"] != "opencode")
    );
}

#[test]
fn cli_rejects_multi_message_aggregate_overflow_before_printing_snapshot() {
    let dir = tempdir().unwrap();
    let path = opencode_database(dir.path(), u64::MAX, 2);
    assert_cmd::Command::cargo_bin("token-usage")
        .unwrap()
        .args(["--client", "opencode", "--json", "--opencode-db"])
        .arg(path)
        .assert()
        .failure()
        .stdout("")
        .stderr(predicates::str::contains("token aggregate overflow"));
}

#[test]
fn opencode_default_paths_honor_xdg_home_and_relative_override() {
    let dir = tempdir().unwrap();
    let data = dir.path().join("data");
    let source = data.join("opencode");
    fs::create_dir_all(&source).unwrap();
    let path = opencode_database(&source, 20, 1);
    let mut default = assert_cmd::Command::cargo_bin("token-usage").unwrap();
    default
        .env("XDG_DATA_HOME", &data)
        .env_remove("OPENCODE_DB")
        .args(["--client", "opencode", "--json"])
        .assert()
        .success()
        .stdout(predicates::str::contains("OpenCode Root"));
    let relative = source.join("custom.db");
    fs::rename(&path, &relative).unwrap();
    for value in [std::ffi::OsStr::new("custom.db"), relative.as_os_str()] {
        assert_cmd::Command::cargo_bin("token-usage")
            .unwrap()
            .env("XDG_DATA_HOME", &data)
            .env("OPENCODE_DB", value)
            .args(["--client", "opencode", "--json"])
            .assert()
            .success()
            .stdout(predicates::str::contains("OpenCode Root"));
    }
    assert_cmd::Command::cargo_bin("token-usage")
        .unwrap()
        .env("XDG_DATA_HOME", &data)
        .env_remove("OPENCODE_DB")
        .args(["--client", "opencode", "--json"])
        .assert()
        .success()
        .stdout(predicates::str::contains("\"severity\": \"warning\""));
    let home_source = dir.path().join(".local/share/opencode");
    fs::create_dir_all(&home_source).unwrap();
    opencode_database(&home_source, 20, 1);
    assert_cmd::Command::cargo_bin("token-usage")
        .unwrap()
        .env("HOME", dir.path())
        .env_remove("XDG_DATA_HOME")
        .env_remove("OPENCODE_DB")
        .args(["--client", "opencode", "--json"])
        .assert()
        .success()
        .stdout(predicates::str::contains("OpenCode Root"));
    assert_cmd::Command::cargo_bin("token-usage")
        .unwrap()
        .env("OPENCODE_DB", ":memory:")
        .args(["--client", "opencode", "--json"])
        .assert()
        .failure()
        .stdout("");
}

#[cfg(unix)]
#[test]
fn opencode_default_path_uses_platform_home_without_environment() {
    const CHILD: &str = "TOKEN_USAGE_PLATFORM_HOME_TEST_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "opencode_default_path_uses_platform_home_without_environment",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .env_remove("HOME")
            .env_remove("XDG_DATA_HOME")
            .env_remove("OPENCODE_DB")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "isolated home resolution failed:\n{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    let home = dirs::home_dir().expect("platform account must have a home directory");
    assert_eq!(
        sources::opencode::default_db_path().unwrap(),
        home.join(".local/share/opencode/opencode.db")
    );
    let dir = tempdir().unwrap();
    let missing = format!(
        "missing-{}.db",
        dir.path().file_name().unwrap().to_string_lossy()
    );
    assert!(!home.join(".local/share/opencode").join(&missing).exists());
    let output = assert_cmd::Command::cargo_bin("token-usage")
        .unwrap()
        .env("OPENCODE_DB", missing)
        .args([
            "--json",
            "--codex-home",
            "tests/fixtures/codex",
            "--gjc-home",
            "tests/fixtures/gjc",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let snapshot: serde_json::Value = serde_json::from_slice(&output).unwrap();
    let sessions = snapshot["sessions"].as_array().unwrap();
    for client in ["codex", "gjc"] {
        assert!(
            sessions
                .iter()
                .any(|session| session["key"]["client"] == client)
        );
    }
    assert!(
        snapshot["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|diagnostic| {
                diagnostic["code"] == "OpenCodeMissingDatabase"
                    && diagnostic["severity"] == "warning"
            })
    );
}

// Numeric fixture order: total, input total, uncached, cache read, cache write,
// output total, known reasoning. Equality includes the unknown-reasoning flag.
fn daily_tokens(values: [u64; 7], unknown: bool) -> TokenStats {
    TokenStats {
        cache_input_inconsistent: false,
        total_tokens: values[0],
        input_total: values[1],
        input_uncached: values[2],
        cache_read: values[3],
        cache_write: values[4],
        output_total: values[5],
        reasoning_known: values[6],
        reasoning_has_unknown: unknown,
    }
}

fn daily_local_noon(day: u32) -> chrono::DateTime<Utc> {
    chrono::Local
        .with_ymd_and_hms(2026, 9, day, 12, 0, 0)
        .single()
        .unwrap()
        .with_timezone(&Utc)
}

fn daily_record(
    client: Client,
    id: &str,
    timestamp: Option<chrono::DateTime<Utc>>,
    model: &str,
    effort: Option<ReasoningEffort>,
    tokens: TokenStats,
) -> UsageRecord {
    UsageRecord {
        session_key: SessionKey {
            client,
            id: SessionId(id.into()),
        },
        parent_session_key: None,
        message_id: None,
        source_path: "daily-test".into(),
        source_line: None,
        started_at: timestamp,
        session_name: Some("Daily fixture".into()),
        workspace: None,
        model: model.into(),
        reasoning_effort: effort,
        tokens,
    }
}

fn daily_parsed(records: Vec<UsageRecord>) -> ParseResult {
    ParseResult {
        summary: ScanSummary {
            records_emitted: records.len() as u64,
            ..Default::default()
        },
        records,
        diagnostics: Vec::new(),
        session_metadata: Vec::new(),
    }
}

// Codex parent shapes are pinned to official openai/codex revision
// 72f999edc7848961b99c4b98bf1e62d12fa35798, protocol/src/protocol.rs.
// These are synthetic fixtures, not captured user logs.
const ROLLUP_ROOT: &str = "11111111-1111-4111-8111-111111111111";
const ROLLUP_CHILD: &str = "22222222-2222-4222-8222-222222222222";
const ROLLUP_LEAF: &str = "33333333-3333-4333-8333-333333333333";
const ROLLUP_FORK: &str = "44444444-4444-4444-8444-444444444444";

fn rollup_source_fixture(base: &Path, client: Client) -> std::path::PathBuf {
    use serde_json::json;
    let root = base.join(client.to_string());
    let logs = if client == Client::Codex {
        root.join("sessions")
    } else {
        root.clone()
    };
    fs::create_dir_all(&logs).unwrap();
    if client == Client::Codex {
        fs::write(
            root.join("session_index.jsonl"),
            format!("{}\n", json!({"id":ROLLUP_ROOT,"name":"Rollup root"})),
        )
        .unwrap();
    }
    for (id, parent, events) in [
        (ROLLUP_ROOT, None, vec![]),
        (
            ROLLUP_CHILD,
            Some(ROLLUP_ROOT),
            vec![(1, "2026-09-01T12:00:00Z")],
        ),
        (
            ROLLUP_LEAF,
            Some(ROLLUP_CHILD),
            vec![(2, "2026-09-02T12:00:00Z"), (3, "2026-09-03T12:00:00Z")],
        ),
        (ROLLUP_FORK, None, vec![(1, "2026-09-01T12:00:00Z")]),
    ] {
        let mut lines = Vec::new();
        if client == Client::Codex {
            let mut meta = json!({"type":"session_meta","payload":{"id":id}});
            if let Some(parent) = parent {
                if id == ROLLUP_LEAF {
                    meta["payload"]["source"] =
                        json!({"subagent":{"thread_spawn":{"parent_thread_id":parent,"depth":2}}});
                } else {
                    meta["payload"]["parent_thread_id"] = json!(parent);
                }
            } else if id == ROLLUP_FORK {
                meta["payload"]["forked_from_id"] = json!(ROLLUP_ROOT);
                meta["payload"]["session_id"] = json!(ROLLUP_ROOT);
            }
            lines.push(meta);
            lines.push(json!({"type":"turn_context","payload":{"model":id,"effort":"high"}}));
        } else {
            let mut meta = json!({"type":"header","id":id,"title":"Child title"});
            if let Some(parent) = parent {
                meta["parent_session_id"] = json!(parent);
            }
            lines.push(meta);
            lines.push(json!({"type":"thinking_level_change","effort":"high"}));
        }
        let mut cumulative = 0;
        for (index, (scale, timestamp)) in events.into_iter().enumerate() {
            cumulative += 10 * scale;
            lines.push(if client == Client::Codex {
                json!({"type":"event_msg","timestamp":timestamp,"payload":{"type":"token_count","info":{
                    "total_token_usage":{"total_tokens":cumulative},
                    "last_token_usage":{"input_tokens":6*scale,"cached_input_tokens":2*scale,
                        "output_tokens":4*scale,"reasoning_output_tokens":scale,"total_tokens":10*scale}}}})
            } else {
                json!({"type":"message","id":format!("{id}-{index}"),"timestamp":timestamp,
                    "message":{"role":"assistant","model":id,"usage":{"input":3*scale,
                        "cacheRead":2*scale,"cacheWrite":scale,"output":4*scale,
                        "reasoningTokens":scale,"totalTokens":10*scale}}})
            });
        }
        if client == Client::Gjc && id == ROLLUP_ROOT {
            lines.push(json!({"type":"header_patch","title":"Rollup root"}));
        }
        fs::write(
            logs.join(format!("{id}.jsonl")),
            lines
                .iter()
                .map(|line| format!("{line}\n"))
                .collect::<String>(),
        )
        .unwrap();
    }
    root
}

fn parse_rollup(root: &Path, client: Client) -> ParseResult {
    match client {
        Client::Gjc => sources::gjc::parse(root).unwrap(),
        Client::Codex => sources::codex::parse(root).unwrap(),
        Client::OpenCode | Client::Claude => unreachable!(),
    }
}

#[test]
fn native_rollup_preserves_components_models_dates_and_source_identity() {
    let dir = tempdir().unwrap();
    let mut results = Vec::new();
    for client in [Client::Gjc, Client::Codex] {
        let root = rollup_source_fixture(dir.path(), client);
        let parsed = parse_rollup(&root, client);
        assert_eq!(parsed.summary.records_emitted, 4);
        assert_eq!(parsed.session_metadata.len(), 4);
        results.push(parsed);
    }
    let snapshot = aggregate(results).unwrap();
    assert_eq!(snapshot.sessions.len(), 4);
    assert_eq!(snapshot.totals.total_tokens, 140);
    for client in [Client::Gjc, Client::Codex] {
        let session = resolve_session(&snapshot, &format!("{client}:{ROLLUP_ROOT}")).unwrap();
        assert_eq!(session.name.as_deref(), Some("Rollup root"));
        assert!(session.parent.is_none());
        assert_eq!(session.record_count, 3);
        assert_eq!(session.tokens.total_tokens, 60);
        assert_eq!(session.tokens.input_total, 36);
        assert_eq!(session.tokens.output_total, 24);
        assert_eq!(session.tokens.cache_read, 12);
        assert_eq!(
            session.tokens.cache_write,
            if client == Client::Gjc { 6 } else { 0 }
        );
        assert_eq!(session.tokens.reasoning_known, 6);
        assert_eq!(session.models.len(), 2);
        assert_eq!(session.daily.len(), 3);
        for model in &session.models {
            assert_eq!(model.efforts.len(), 1);
            assert_eq!(model.efforts[0].effort, Some(ReasoningEffort::High));
        }
        daily_assert_partition(session);
        assert!(resolve_session(&snapshot, &format!("{client}:{ROLLUP_CHILD}")).is_err());
        assert!(resolve_session(&snapshot, &format!("{client}:{ROLLUP_LEAF}")).is_err());
        assert_eq!(
            resolve_session(&snapshot, &format!("{client}:{ROLLUP_FORK}"))
                .unwrap()
                .tokens
                .total_tokens,
            10
        );
    }
    assert!(snapshot.diagnostics.is_empty());
}

#[test]
fn native_rollup_period_selection_keeps_usage_free_root_and_unfiltered_recency() {
    let dir = tempdir().unwrap();
    for client in [Client::Gjc, Client::Codex] {
        let root = rollup_source_fixture(dir.path(), client);
        let snapshot = aggregate_with_options(
            vec![parse_rollup(&root, client)],
            &AggregateOptions {
                time_selection: time::TimeSelection {
                    since: Some("2026-09-02T00:00:00Z".parse().unwrap()),
                    until: Some("2026-09-03T00:00:00Z".parse().unwrap()),
                },
                group_by: Some(GroupBy::Day),
            },
        )
        .unwrap();
        assert_eq!(snapshot.sessions.len(), 1);
        let session = &snapshot.sessions[0];
        assert_eq!(session.key.id.0, ROLLUP_ROOT);
        assert_eq!(session.name.as_deref(), Some("Rollup root"));
        assert_eq!(session.tokens.total_tokens, 20);
        assert_eq!(session.record_count, 1);
        assert_eq!(
            session.started_at,
            Some("2026-09-02T12:00:00Z".parse().unwrap())
        );
        assert_eq!(
            session.last_used_at,
            Some("2026-09-03T12:00:00Z".parse().unwrap())
        );
        assert_eq!(snapshot.source_counts.records_time_filtered, 3);
        assert_eq!(snapshot.timeline.len(), 1);
        assert_eq!(snapshot.timeline[0].tokens.total_tokens, 20);
        assert_eq!(snapshot.dates[0].sessions.len(), 1);
        daily_assert_partition(session);
    }
}

#[test]
fn cli_rollup_json_summary_and_root_selector_share_one_snapshot() {
    let dir = tempdir().unwrap();
    let gjc = rollup_source_fixture(dir.path(), Client::Gjc);
    let codex = rollup_source_fixture(dir.path(), Client::Codex);
    let mut command = assert_cmd::Command::cargo_bin("token-usage").unwrap();
    let output = command
        .args(["--client", "all", "--gjc-home"])
        .arg(&gjc)
        .arg("--codex-home")
        .arg(&codex)
        .arg("--opencode-db")
        .arg(dir.path().join("absent.db"))
        .arg("--json")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let json: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(json["totals"]["total_tokens"], 140);
    let sessions = json["sessions"].as_array().unwrap();
    assert_eq!(sessions.len(), 4);
    assert!(
        sessions
            .iter()
            .all(|session| session["key"]["id"] != ROLLUP_CHILD
                && session["key"]["id"] != ROLLUP_LEAF)
    );
    for client in [Client::Gjc, Client::Codex] {
        let root = if client == Client::Gjc { &gjc } else { &codex };
        let flag = if client == Client::Gjc {
            "--gjc-home"
        } else {
            "--codex-home"
        };
        let mut summary = assert_cmd::Command::cargo_bin("token-usage").unwrap();
        summary
            .args(["--client", &client.to_string(), flag])
            .arg(root)
            .assert()
            .success()
            .stdout(predicates::str::contains("Rollup root"))
            .stdout(predicates::str::contains(ROLLUP_CHILD).not());
        let mut detail = assert_cmd::Command::cargo_bin("token-usage").unwrap();
        detail
            .args(["--client", &client.to_string(), flag])
            .arg(root)
            .arg(format!("{client}:{ROLLUP_ROOT}"))
            .assert()
            .success()
            .stdout(predicates::str::contains("Rollup root"));
        let mut child = assert_cmd::Command::cargo_bin("token-usage").unwrap();
        child
            .args(["--client", &client.to_string(), flag])
            .arg(root)
            .arg(format!("{client}:{ROLLUP_CHILD}"))
            .assert()
            .failure();
    }
}

#[test]
fn cli_rollup_out_of_period_conflict_is_source_isolated_and_sticky() {
    use serde_json::json;
    let dir = tempdir().unwrap();
    let gjc = rollup_source_fixture(dir.path(), Client::Gjc);
    let codex = rollup_source_fixture(dir.path(), Client::Codex);
    for (client, root) in [(Client::Gjc, &gjc), (Client::Codex, &codex)] {
        let logs = if client == Client::Codex {
            root.join("sessions")
        } else {
            root.clone()
        };
        let path = logs.join(format!("{ROLLUP_CHILD}.jsonl"));
        let mut lines = fs::read_to_string(&path)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .collect::<Vec<_>>();
        lines.last_mut().unwrap()["timestamp"] = json!("2026-09-02T12:00:00Z");
        if client == Client::Gjc {
            let patches = [
                json!({"type":"header_patch","parent_session_id":ROLLUP_FORK,"timestamp":"2026-09-01T12:00:00Z"}),
                json!({"type":"header_patch","parent_session_id":ROLLUP_ROOT,"title":"Final child"}),
                json!({"type":"header_patch","parent_session_id":null}),
            ];
            lines.splice(1..1, patches);
        }
        fs::write(
            &path,
            lines.iter().map(|v| format!("{v}\n")).collect::<String>(),
        )
        .unwrap();
    }
    let mut command = assert_cmd::Command::cargo_bin("token-usage").unwrap();
    let output = command
        .args(["--client", "all", "--gjc-home"])
        .arg(&gjc)
        .arg("--codex-home")
        .arg(&codex)
        .arg("--opencode-db")
        .arg(dir.path().join("absent.db"))
        .args(["--since", "2026-09-02", "--until", "2026-09-02", "--json"])
        .env("TZ", "UTC")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let json: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(json["totals"]["total_tokens"], 60);
    let sessions = json["sessions"].as_array().unwrap();
    assert_eq!(sessions.len(), 2);
    for (client, id) in [("gjc", ROLLUP_CHILD), ("codex", ROLLUP_ROOT)] {
        let session = sessions
            .iter()
            .find(|s| s["key"]["client"] == client)
            .unwrap();
        assert_eq!(session["key"]["id"], id);
        assert_eq!(session["tokens"]["total_tokens"], 30);
        assert_eq!(session["record_count"], 2);
        assert_eq!(session["last_used_at"], "2026-09-03T12:00:00Z");
    }
    assert_eq!(json["source_counts"]["records_skipped"], 0);
    assert_eq!(json["source_counts"]["warnings"], 1);
    let conflicts = json["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["code"] == "GjcParentConflict")
        .collect::<Vec<_>>();
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0]["client"], "gjc");
}

#[test]
fn cli_rollup_self_cycle_entries_and_orphan_descendants_preserve_usage() {
    use serde_json::json;
    let dir = tempdir().unwrap();
    for client in [Client::Gjc, Client::Codex] {
        let root = dir.path().join(client.to_string());
        let logs = if client == Client::Codex {
            root.join("sessions")
        } else {
            root.clone()
        };
        fs::create_dir_all(&logs).unwrap();
        for (id, parent, total) in [
            ("self", "self", 7),
            ("entry", "self", 11),
            ("orphan", "missing", 13),
            ("orphan-leaf", "orphan", 17),
        ] {
            let lines = if client == Client::Codex {
                vec![
                    json!({"type":"session_meta","payload":{"id":id,"parent_thread_id":parent}}),
                    json!({"type":"turn_context","payload":{"model":"m"}}),
                    json!({"type":"event_msg","timestamp":"2026-09-02T12:00:00Z","payload":{"type":"token_count","info":{
                        "total_token_usage":{"total_tokens":total},
                        "last_token_usage":{"input_tokens":total-1,"output_tokens":1,"total_tokens":total}}}}),
                ]
            } else {
                vec![
                    json!({"type":"header","id":id,"parent_session_id":parent}),
                    json!({"type":"message","id":"m","timestamp":"2026-09-02T12:00:00Z",
                        "message":{"role":"assistant","model":"m","usage":{"input":total-1,"output":1,"totalTokens":total}}}),
                ]
            };
            fs::write(
                logs.join(format!("{id}.jsonl")),
                lines.iter().map(|v| format!("{v}\n")).collect::<String>(),
            )
            .unwrap();
        }
        let flag = if client == Client::Gjc {
            "--gjc-home"
        } else {
            "--codex-home"
        };
        let mut command = assert_cmd::Command::cargo_bin("token-usage").unwrap();
        let output = command
            .args(["--client", &client.to_string(), flag])
            .arg(&root)
            .arg("--json")
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        let json: serde_json::Value = serde_json::from_slice(&output).unwrap();
        assert_eq!(json["totals"]["total_tokens"], 48);
        assert_eq!(json["source_counts"]["records_emitted"], 4);
        assert_eq!(json["source_counts"]["records_skipped"], 0);
        assert_eq!(json["source_counts"]["warnings"], 2);
        let sessions = json["sessions"].as_array().unwrap();
        assert_eq!(sessions.len(), 3);
        for (id, total, count) in [("self", 7, 1), ("entry", 11, 1), ("orphan", 30, 2)] {
            let session = sessions.iter().find(|s| s["key"]["id"] == id).unwrap();
            assert_eq!(session["tokens"]["total_tokens"], total);
            assert_eq!(session["record_count"], count);
        }
        let codes = json["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| d["code"].as_str().unwrap())
            .collect::<Vec<_>>();
        let prefix = if client == Client::Gjc {
            "Gjc"
        } else {
            "Codex"
        };
        assert!(codes.contains(&format!("{prefix}SessionCycle").as_str()));
        assert!(codes.contains(&format!("{prefix}OrphanSession").as_str()));
    }
}

type DailyExpectedModel<'a> = (
    &'a str,
    TokenStats,
    u64,
    Vec<(Option<ReasoningEffort>, TokenStats, u64)>,
);

fn daily_assert_models(actual: &[ModelStats], expected: Vec<DailyExpectedModel<'_>>) {
    assert_eq!(actual.len(), expected.len());
    for (model, (name, tokens, count, efforts)) in actual.iter().zip(expected) {
        assert_eq!(model.model, name);
        assert_eq!(model.tokens, tokens, "model {name}");
        assert_eq!(model.record_count, count, "model {name}");
        assert_eq!(model.efforts.len(), efforts.len(), "model {name}");
        for (effort, (key, tokens, count)) in model.efforts.iter().zip(efforts) {
            assert_eq!(effort.effort, key, "model {name}");
            assert_eq!(effort.tokens, tokens, "model {name}, effort {key:?}");
            assert_eq!(effort.record_count, count, "model {name}, effort {key:?}");
        }
    }
}

fn daily_assert_partition(session: &SessionStats) {
    use std::collections::BTreeMap;
    let mut tokens = TokenStats::default();
    let mut count = 0;
    let mut models = BTreeMap::new();
    let mut efforts = BTreeMap::new();
    for day in &session.daily {
        tokens.checked_add_assign(&day.tokens).unwrap();
        count += day.record_count;
        for model in &day.models {
            let entry = models
                .entry(model.model.clone())
                .or_insert((TokenStats::default(), 0));
            entry.0.checked_add_assign(&model.tokens).unwrap();
            entry.1 += model.record_count;
            for effort in &model.efforts {
                let entry = efforts
                    .entry((model.model.clone(), effort.effort.clone()))
                    .or_insert((TokenStats::default(), 0));
                entry.0.checked_add_assign(&effort.tokens).unwrap();
                entry.1 += effort.record_count;
            }
        }
    }
    assert_eq!(tokens, session.tokens);
    assert_eq!(count, session.record_count);
    assert_eq!(models.len(), session.models.len());
    for model in &session.models {
        assert_eq!(
            models.remove(&model.model),
            Some((model.tokens.clone(), model.record_count))
        );
        for effort in &model.efforts {
            assert_eq!(
                efforts.remove(&(model.model.clone(), effort.effort.clone())),
                Some((effort.tokens.clone(), effort.record_count))
            );
        }
    }
    assert!(models.is_empty());
    assert!(efforts.is_empty());
}

#[test]
fn daily_session_canonical_partition_models_efforts_and_zero_records() {
    let a = daily_tokens([10, 7, 4, 2, 1, 3, 0], false);
    let b = daily_tokens([10, 6, 3, 2, 1, 4, 0], true);
    let c = daily_tokens([10, 5, 2, 2, 1, 5, 2], false);
    let d = daily_tokens([20, 14, 8, 4, 2, 6, 3], false);
    let known_zero = daily_tokens([0; 7], false);
    let unknown_zero = daily_tokens([0; 7], true);
    let custom = Some(ReasoningEffort::Custom("ultra".into()));
    let snapshot = aggregate(vec![daily_parsed(vec![
        daily_record(
            Client::Gjc,
            "daily",
            Some(daily_local_noon(11)),
            "alpha",
            None,
            a.clone(),
        ),
        daily_record(
            Client::Gjc,
            "daily",
            Some(daily_local_noon(11)),
            "alpha",
            custom.clone(),
            b.clone(),
        ),
        daily_record(
            Client::Gjc,
            "daily",
            Some(daily_local_noon(11)),
            "beta",
            None,
            c.clone(),
        ),
        daily_record(
            Client::Gjc,
            "daily",
            Some(daily_local_noon(12)),
            "alpha",
            Some(ReasoningEffort::High),
            d.clone(),
        ),
        daily_record(
            Client::Gjc,
            "daily",
            Some(daily_local_noon(12)),
            "zero",
            None,
            known_zero.clone(),
        ),
        daily_record(
            Client::Gjc,
            "daily",
            None,
            "alpha",
            custom.clone(),
            unknown_zero.clone(),
        ),
    ])])
    .unwrap();
    assert_eq!(snapshot.sessions.len(), 1);
    let session = &snapshot.sessions[0];
    assert_eq!(
        session.tokens,
        daily_tokens([50, 32, 17, 10, 5, 18, 5], true)
    );
    assert_eq!(session.record_count, 6);
    assert_eq!(
        session.daily.iter().map(|d| d.day).collect::<Vec<_>>(),
        vec![
            chrono::NaiveDate::from_ymd_opt(2026, 9, 12),
            chrono::NaiveDate::from_ymd_opt(2026, 9, 11),
            None,
        ]
    );
    daily_assert_models(
        &session.models,
        vec![
            (
                "alpha",
                daily_tokens([40, 27, 15, 8, 4, 13, 3], true),
                4,
                vec![
                    (Some(ReasoningEffort::High), d.clone(), 1),
                    (custom.clone(), b.clone(), 2),
                    (None, a.clone(), 1),
                ],
            ),
            ("beta", c.clone(), 1, vec![(None, c.clone(), 1)]),
            (
                "zero",
                known_zero.clone(),
                1,
                vec![(None, known_zero.clone(), 1)],
            ),
        ],
    );
    assert_eq!(session.daily[0].tokens, d);
    assert_eq!(session.daily[0].record_count, 2);
    daily_assert_models(
        &session.daily[0].models,
        vec![
            (
                "alpha",
                d.clone(),
                1,
                vec![(Some(ReasoningEffort::High), d, 1)],
            ),
            ("zero", known_zero.clone(), 1, vec![(None, known_zero, 1)]),
        ],
    );
    assert_eq!(
        session.daily[1].tokens,
        daily_tokens([30, 18, 9, 6, 3, 12, 2], true)
    );
    assert_eq!(session.daily[1].record_count, 3);
    daily_assert_models(
        &session.daily[1].models,
        vec![
            (
                "alpha",
                daily_tokens([20, 13, 7, 4, 2, 7, 0], true),
                2,
                vec![(custom.clone(), b, 1), (None, a, 1)],
            ),
            ("beta", c.clone(), 1, vec![(None, c, 1)]),
        ],
    );
    assert_eq!(session.daily[2].tokens, unknown_zero);
    assert_eq!(session.daily[2].record_count, 1);
    daily_assert_models(
        &session.daily[2].models,
        vec![(
            "alpha",
            unknown_zero.clone(),
            1,
            vec![(custom, unknown_zero, 1)],
        )],
    );
    daily_assert_partition(session);
}

#[test]
fn daily_session_three_sources_root_identity_partition_and_json_shape() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("fixture.db");
    {
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute_batch(include_str!("fixtures/opencode/schema.sql"))
            .unwrap();
        db.execute_batch(include_str!("fixtures/opencode/usage.sql"))
            .unwrap();
    }
    let codex = sources::codex::parse(Path::new("tests/fixtures/codex")).unwrap();
    let gjc = sources::gjc::parse(Path::new("tests/fixtures/gjc")).unwrap();
    let opencode = sources::opencode::parse(&path).unwrap();
    assert_eq!(opencode.records.len(), 4);
    assert!(
        opencode
            .records
            .iter()
            .all(|r| r.session_key.qualified() == "opencode:abc")
    );
    assert!(
        opencode
            .records
            .iter()
            .all(|r| r.parent_session_key.is_none())
    );
    let snapshot = aggregate(vec![codex, gjc, opencode]).unwrap();
    assert_eq!(snapshot.sessions.len(), 3);
    assert!(matches!(
        resolve_session(&snapshot, "abc"),
        Err(token_usage::aggregate::SelectorError::Ambiguous { .. })
    ));
    let codex = resolve_session(&snapshot, "codex:abc").unwrap();
    let gjc = resolve_session(&snapshot, "gjc:same").unwrap();
    let opencode = resolve_session(&snapshot, "opencode:abc").unwrap();
    // The cumulative total-only record does not supply reasoning, unlike the first record.
    let codex_tokens = daily_tokens([150, 100, 80, 20, 0, 40, 10], true);
    let gjc_tokens = daily_tokens([75, 50, 50, 0, 0, 25, 5], false);
    let opencode_tokens = daily_tokens([197, 141, 112, 24, 5, 56, 8], false);
    let anthropic = daily_tokens([192, 139, 110, 24, 5, 53, 8], false);
    let other = daily_tokens([5, 2, 2, 0, 0, 3, 0], false);
    assert_eq!(codex.tokens, codex_tokens);
    assert_eq!(codex.record_count, 2);
    assert_eq!(codex.daily.len(), 1);
    assert_eq!(codex.daily[0].day, None);
    daily_assert_models(
        &codex.daily[0].models,
        vec![(
            "gpt-5",
            codex_tokens.clone(),
            2,
            vec![(Some(ReasoningEffort::High), codex_tokens, 2)],
        )],
    );
    assert_eq!(gjc.tokens, gjc_tokens);
    assert_eq!(gjc.record_count, 1);
    assert_eq!(gjc.daily.len(), 1);
    assert_eq!(
        gjc.daily[0].day,
        Some(
            Utc.with_ymd_and_hms(2026, 9, 11, 0, 0, 0)
                .unwrap()
                .with_timezone(&chrono::Local)
                .date_naive()
        )
    );
    daily_assert_models(
        &gjc.daily[0].models,
        vec![(
            "claude",
            gjc_tokens.clone(),
            1,
            vec![(Some(ReasoningEffort::Medium), gjc_tokens, 1)],
        )],
    );
    assert_eq!(opencode.tokens, opencode_tokens);
    assert_eq!(opencode.record_count, 4);
    assert_eq!(opencode.name.as_deref(), Some("Root without usage"));
    assert_eq!(opencode.parent, None);
    assert_eq!(
        opencode.started_at,
        chrono::DateTime::<Utc>::from_timestamp_millis(0)
    );
    assert_eq!(opencode.daily.len(), 1);
    assert_eq!(
        opencode.daily[0].day,
        Some(
            chrono::DateTime::<Utc>::from_timestamp_millis(0)
                .unwrap()
                .with_timezone(&chrono::Local)
                .date_naive()
        )
    );
    daily_assert_models(
        &opencode.daily[0].models,
        vec![
            (
                "anthropic/model",
                anthropic.clone(),
                3,
                vec![(None, anthropic, 3)],
            ),
            ("other/model", other.clone(), 1, vec![(None, other, 1)]),
        ],
    );
    for session in &snapshot.sessions {
        daily_assert_partition(session);
        assert_eq!(session.daily[0].tokens, session.tokens);
        assert_eq!(session.daily[0].record_count, session.record_count);
    }

    let json = serde_json::to_value(&snapshot).unwrap();
    assert_eq!(json.as_object().unwrap().len(), 8);
    assert_eq!(
        json["totals"],
        serde_json::to_value(&snapshot.totals).unwrap()
    );
    assert_eq!(
        json["models"],
        serde_json::to_value(&snapshot.models).unwrap()
    );
    assert!(json.get("dates").is_none());
    for field in [
        "generated_at",
        "totals",
        "models",
        "sessions",
        "timeline",
        "periods",
        "diagnostics",
        "source_counts",
    ] {
        assert!(json.get(field).is_some(), "missing snapshot field {field}");
    }
    for (value, session) in json["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .zip(&snapshot.sessions)
    {
        assert_eq!(value.as_object().unwrap().len(), 9);
        assert!(value.get("daily").is_none());
        assert_eq!(value["key"], serde_json::to_value(&session.key).unwrap());
        assert_eq!(
            value["parent"],
            serde_json::to_value(&session.parent).unwrap()
        );
        assert_eq!(value["name"], serde_json::to_value(&session.name).unwrap());
        assert_eq!(
            value["workspace"],
            serde_json::to_value(&session.workspace).unwrap()
        );
        assert_eq!(
            value["started_at"],
            serde_json::to_value(session.started_at).unwrap()
        );
        assert_eq!(
            value["last_used_at"],
            serde_json::to_value(session.last_used_at).unwrap()
        );
        assert_eq!(
            value["tokens"],
            serde_json::to_value(&session.tokens).unwrap()
        );
        assert_eq!(value["record_count"], session.record_count);
        assert_eq!(
            value["models"],
            serde_json::to_value(&session.models).unwrap()
        );
        let model = &value["models"][0];
        assert!(model.get("daily").is_none());
        assert_eq!(model.as_object().unwrap().len(), 4);
        assert_eq!(model["tokens"].as_object().unwrap().len(), 8);
        assert_eq!(model["efforts"][0].as_object().unwrap().len(), 3);
    }
}

#[test]
fn daily_session_time_selection_partial_day_and_grouping_undated_counter() {
    let since = daily_local_noon(11);
    let until = since + chrono::Duration::hours(2);
    let a = daily_tokens([10, 7, 4, 2, 1, 3, 0], false);
    let b = daily_tokens([10, 6, 3, 2, 1, 4, 0], true);
    let c = daily_tokens([10, 5, 2, 2, 1, 5, 2], false);
    let d = daily_tokens([20, 14, 8, 4, 2, 6, 3], false);
    let parsed = daily_parsed(vec![
        daily_record(
            Client::Gjc,
            "dated",
            Some(since - chrono::Duration::milliseconds(1)),
            "alpha",
            None,
            a,
        ),
        daily_record(Client::Gjc, "dated", Some(since), "alpha", None, b.clone()),
        daily_record(
            Client::Gjc,
            "dated",
            Some(until - chrono::Duration::milliseconds(1)),
            "beta",
            None,
            c.clone(),
        ),
        daily_record(Client::Gjc, "dated", Some(until), "alpha", None, d),
        daily_record(
            Client::Gjc,
            "undated-only",
            None,
            "zero",
            None,
            daily_tokens([0; 7], true),
        ),
    ]);
    let filtered = aggregate_with_options(
        vec![parsed.clone()],
        &AggregateOptions {
            time_selection: time::TimeSelection {
                since: Some(since),
                until: Some(until),
            },
            group_by: Some(GroupBy::Day),
        },
    )
    .unwrap();
    assert_eq!(filtered.source_counts.records_time_filtered, 2);
    assert_eq!(filtered.source_counts.records_missing_timestamp_filtered, 1);
    assert_eq!(filtered.sessions.len(), 1);
    let session = &filtered.sessions[0];
    assert_eq!(session.tokens, daily_tokens([20, 11, 5, 4, 2, 9, 2], true));
    assert_eq!(session.record_count, 2);
    assert_eq!(session.daily.len(), 1);
    assert_eq!(
        session.daily[0].day,
        chrono::NaiveDate::from_ymd_opt(2026, 9, 11)
    );
    assert_eq!(
        session.daily[0].tokens,
        daily_tokens([20, 11, 5, 4, 2, 9, 2], true)
    );
    assert_eq!(session.daily[0].record_count, 2);
    daily_assert_models(
        &session.daily[0].models,
        vec![
            ("alpha", b.clone(), 1, vec![(None, b, 1)]),
            ("beta", c.clone(), 1, vec![(None, c, 1)]),
        ],
    );
    daily_assert_partition(session);
    assert_eq!(filtered.timeline.len(), 1);
    assert_eq!(filtered.timeline[0].tokens, session.tokens);
    assert_eq!(filtered.timeline[0].record_count, 2);

    let grouped = aggregate_with_options(
        vec![parsed],
        &AggregateOptions {
            time_selection: Default::default(),
            group_by: Some(GroupBy::Day),
        },
    )
    .unwrap();
    assert_eq!(grouped.source_counts.records_time_filtered, 0);
    assert_eq!(grouped.source_counts.records_missing_timestamp_filtered, 1);
    assert_eq!(grouped.sessions.len(), 2);
    assert_eq!(grouped.timeline.len(), 1);
    assert_eq!(
        grouped.timeline[0].tokens,
        daily_tokens([50, 32, 17, 10, 5, 18, 5], true)
    );
    assert_eq!(grouped.timeline[0].record_count, 4);
    let undated = resolve_session(&grouped, "gjc:undated-only").unwrap();
    assert_eq!(undated.tokens, daily_tokens([0; 7], true));
    assert_eq!(undated.record_count, 1);
    assert_eq!(undated.daily.len(), 1);
    assert_eq!(undated.daily[0].day, None);
    daily_assert_models(
        &undated.daily[0].models,
        vec![(
            "zero",
            daily_tokens([0; 7], true),
            1,
            vec![(None, daily_tokens([0; 7], true), 1)],
        )],
    );
    for session in &grouped.sessions {
        daily_assert_partition(session);
    }
}

#[test]
fn daily_session_fixed_instants_local_midnight_and_dst() {
    const CHILD_GUARD: &str = "TOKEN_USAGE_DAILY_TIMEZONE_TEST_CHILD";
    let zone = std::env::var("TZ").unwrap_or_default();
    if !matches!(zone.as_str(), "Asia/Seoul" | "America/New_York" | "UTC") {
        assert!(
            std::env::var_os(CHILD_GUARD).is_none(),
            "timezone test child has unsupported TZ={zone:?}"
        );
        let executable = std::env::current_exe().unwrap();
        for child_zone in ["Asia/Seoul", "America/New_York", "UTC"] {
            let output = std::process::Command::new(&executable)
                .args([
                    "--exact",
                    "daily_session_fixed_instants_local_midnight_and_dst",
                    "--nocapture",
                ])
                .env("TZ", child_zone)
                .env(CHILD_GUARD, "1")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                output.status.success(),
                "timezone test failed for TZ={child_zone}:\n{stdout}\n{stderr}"
            );
            assert!(
                stdout.contains("running 1 test") && stdout.contains("1 passed"),
                "timezone child did not execute exactly one passing test for TZ={child_zone}:\n{stdout}\n{stderr}"
            );
        }
        return;
    }
    let dates = match zone.as_str() {
        "Asia/Seoul" => [
            "2026-09-11",
            "2026-09-12",
            "2026-03-08",
            "2026-03-08",
            "2026-11-01",
            "2026-11-01",
        ],
        "America/New_York" | "UTC" => [
            "2026-09-11",
            "2026-09-11",
            "2026-03-08",
            "2026-03-08",
            "2026-11-01",
            "2026-11-01",
        ],
        other => panic!("unsupported TZ={other}; use Asia/Seoul, America/New_York or UTC"),
    };
    let instants = [
        "2026-09-11T14:59:59.999Z",
        "2026-09-11T15:00:00.001Z",
        "2026-03-08T06:59:59.999Z",
        "2026-03-08T07:00:00Z",
        "2026-11-01T05:30:00Z",
        "2026-11-01T06:30:00Z",
    ];
    let a = daily_tokens([10, 7, 4, 2, 1, 3, 0], false);
    let b = daily_tokens([10, 6, 3, 2, 1, 4, 0], true);
    let c = daily_tokens([10, 5, 2, 2, 1, 5, 2], false);
    let d = daily_tokens([20, 14, 8, 4, 2, 6, 3], false);
    let stats = [a.clone(), b.clone(), c, d, a.clone(), b.clone()];
    let records = instants
        .iter()
        .zip(&dates)
        .zip(stats)
        .map(|((instant, date), tokens)| {
            let timestamp = chrono::DateTime::parse_from_rfc3339(instant)
                .unwrap()
                .with_timezone(&Utc);
            assert_eq!(
                timestamp
                    .with_timezone(&chrono::Local)
                    .date_naive()
                    .to_string(),
                *date,
                "process timezone must match TZ={zone}"
            );
            daily_record(Client::Codex, "fixed", Some(timestamp), "m", None, tokens)
        })
        .collect();
    let snapshot = aggregate(vec![daily_parsed(records)]).unwrap();
    let session = &snapshot.sessions[0];
    let mut expected = vec![("2026-11-01", daily_tokens([20, 13, 7, 4, 2, 7, 0], true), 2)];
    if zone == "Asia/Seoul" {
        expected.push(("2026-09-12", b, 1));
        expected.push(("2026-09-11", a, 1));
    } else {
        expected.push(("2026-09-11", daily_tokens([20, 13, 7, 4, 2, 7, 0], true), 2));
    }
    expected.push((
        "2026-03-08",
        daily_tokens([30, 19, 10, 6, 3, 11, 5], false),
        2,
    ));
    assert_eq!(
        session.tokens,
        daily_tokens([70, 45, 24, 14, 7, 25, 5], true)
    );
    assert_eq!(session.record_count, 6);
    assert_eq!(session.daily.len(), expected.len());
    for (day, (date, tokens, count)) in session.daily.iter().zip(expected) {
        assert_eq!(day.day.unwrap().to_string(), date);
        assert_eq!(day.tokens, tokens);
        assert_eq!(day.record_count, count);
        daily_assert_models(
            &day.models,
            vec![("m", tokens.clone(), count, vec![(None, tokens, count)])],
        );
    }
    daily_assert_partition(session);
}

#[test]
fn cli_tui_rejects_unknown_session_selector_before_starting_tui() {
    let dir = tempdir().unwrap();
    fs::write(
        dir.path().join("session.jsonl"),
        format!(
            "{}\n{}\n",
            serde_json::json!({"type":"session","id":"alpha","title":"Alpha Session"}),
            serde_json::json!({
                "type":"message","id":"m1","timestamp":"2026-09-01T12:00:00Z",
                "message":{"role":"assistant","model":"m","usage":{"input":10,"output":5,"totalTokens":15}}
            }),
        ),
    )
    .unwrap();

    assert_cmd::Command::cargo_bin("token-usage")
        .unwrap()
        .args(["--client", "gjc", "--gjc-home"])
        .arg(dir.path())
        .args(["--tui", "nonexistent-session"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("session not found"));
}

#[test]
fn cli_group_by_with_session_scopes_timeline_and_rejects_unknown_session() {
    let dir = tempdir().unwrap();
    fs::write(
        dir.path().join("alpha.jsonl"),
        format!(
            "{}\n{}\n",
            serde_json::json!({"type":"session","id":"alpha","title":"Alpha Session"}),
            serde_json::json!({
                "type":"message","id":"a1","timestamp":"2026-09-01T12:00:00Z",
                "message":{"role":"assistant","model":"m","usage":{"input":100,"output":25,"totalTokens":125}}
            }),
        ),
    )
    .unwrap();
    fs::write(
        dir.path().join("beta.jsonl"),
        format!(
            "{}\n{}\n",
            serde_json::json!({"type":"session","id":"beta","title":"Beta Session"}),
            serde_json::json!({
                "type":"message","id":"b1","timestamp":"2026-09-02T12:00:00Z",
                "message":{"role":"assistant","model":"m","usage":{"input":400,"output":50,"totalTokens":450}}
            }),
        ),
    )
    .unwrap();

    let output = assert_cmd::Command::cargo_bin("token-usage")
        .unwrap()
        .args(["--client", "gjc", "--gjc-home"])
        .arg(dir.path())
        .args(["--group-by", "day", "gjc:alpha"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let stdout = String::from_utf8(output).unwrap();
    assert!(stdout.contains("2026-09-01"), "stdout:\n{stdout}");
    assert!(stdout.contains("125"), "stdout:\n{stdout}");
    assert!(!stdout.contains("2026-09-02"), "stdout:\n{stdout}");
    assert!(!stdout.contains("450"), "stdout:\n{stdout}");

    assert_cmd::Command::cargo_bin("token-usage")
        .unwrap()
        .args(["--client", "gjc", "--gjc-home"])
        .arg(dir.path())
        .args(["--group-by", "day", "missing-session"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("session not found"));
}

#[test]
fn cli_json_and_detail_include_workspace_for_codex_and_gjc() {
    use serde_json::json;
    let dir = tempdir().unwrap();

    let codex_home = dir.path().join("codex");
    let codex_sessions = codex_home.join("sessions");
    fs::create_dir_all(&codex_sessions).unwrap();
    fs::write(
        codex_sessions.join("root.jsonl"),
        format!(
            "{}\n{}\n",
            json!({"type":"session_meta","payload":{"id":"codex-root","cwd":"/work/codex-app"}}),
            json!({"type":"turn_context","payload":{"model":"gpt-5"}}),
        ),
    )
    .unwrap();
    fs::write(
        codex_sessions.join("child.jsonl"),
        format!(
            "{}\n{}\n{}\n",
            json!({"type":"session_meta","payload":{"id":"codex-child","parent_thread_id":"codex-root","cwd":"/work/codex-child"}}),
            json!({"type":"turn_context","payload":{"model":"gpt-5"}}),
            json!({"type":"event_msg","timestamp":"2026-09-01T12:00:00Z","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":7,"output_tokens":3,"total_tokens":10}}}}),
        ),
    )
    .unwrap();

    let gjc_home = dir.path().join("gjc");
    fs::create_dir_all(&gjc_home).unwrap();
    fs::write(
        gjc_home.join("root.jsonl"),
        format!(
            "{}\n",
            json!({"type":"header","id":"gjc-root","title":"GJC Root","cwd":"/work/gjc-app"}),
        ),
    )
    .unwrap();
    fs::write(
        gjc_home.join("child.jsonl"),
        format!(
            "{}\n{}\n",
            json!({"type":"header","id":"gjc-child","parent_session_id":"gjc-root","cwd":"/work/gjc-child"}),
            json!({"type":"message","id":"m1","timestamp":"2026-09-01T12:00:00Z","message":{"role":"assistant","model":"claude","usage":{"input":10,"output":5,"totalTokens":15}}}),
        ),
    )
    .unwrap();

    let json_output = assert_cmd::Command::cargo_bin("token-usage")
        .unwrap()
        .args(["--client", "all", "--codex-home"])
        .arg(&codex_home)
        .arg("--gjc-home")
        .arg(&gjc_home)
        .arg("--opencode-db")
        .arg(dir.path().join("absent.db"))
        .arg("--json")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let json: serde_json::Value = serde_json::from_slice(&json_output).unwrap();
    let sessions = json["sessions"].as_array().unwrap();
    assert_eq!(sessions.len(), 2);
    let codex_session = sessions
        .iter()
        .find(|s| s["key"]["client"] == "codex")
        .unwrap();
    assert_eq!(codex_session["key"]["id"], "codex-root");
    assert_eq!(codex_session["workspace"], "/work/codex-app");
    let gjc_session = sessions
        .iter()
        .find(|s| s["key"]["client"] == "gjc")
        .unwrap();
    assert_eq!(gjc_session["key"]["id"], "gjc-root");
    assert_eq!(gjc_session["workspace"], "/work/gjc-app");

    assert_cmd::Command::cargo_bin("token-usage")
        .unwrap()
        .args(["--client", "codex", "--codex-home"])
        .arg(&codex_home)
        .arg("codex:codex-root")
        .assert()
        .success()
        .stdout(predicates::str::contains("workspace /work/codex-app"));

    assert_cmd::Command::cargo_bin("token-usage")
        .unwrap()
        .args(["--client", "gjc", "--gjc-home"])
        .arg(&gjc_home)
        .arg("gjc:gjc-root")
        .assert()
        .success()
        .stdout(predicates::str::contains("workspace /work/gjc-app"));
}

#[test]
fn cli_json_since_7d_includes_scoped_top_level_models_without_efforts() {
    use chrono::Duration;
    use serde_json::json;

    let dir = tempdir().unwrap();
    let now = Utc::now();
    let recent_1 = (now - Duration::days(1)).to_rfc3339();
    let recent_2 = (now - Duration::hours(12)).to_rfc3339();
    let old = (now - Duration::days(30)).to_rfc3339();

    fs::write(
        dir.path().join("alpha.jsonl"),
        format!(
            "{}\n{}\n{}\n{}\n{}\n",
            json!({"type":"header","id":"alpha","title":"Alpha"}),
            json!({"type":"thinking_level_change","effort":"high"}),
            json!({"type":"message","id":"a1","timestamp":recent_1,
                "message":{"role":"assistant","model":"gpt-5","usage":{"input":70,"output":30,"totalTokens":100}}}),
            json!({"type":"thinking_level_change","effort":"low"}),
            json!({"type":"message","id":"a2","timestamp":recent_2,
                "message":{"role":"assistant","model":"gpt-5","usage":{"input":30,"output":20,"totalTokens":50}}}),
        ),
    )
    .unwrap();

    fs::write(
        dir.path().join("beta.jsonl"),
        format!(
            "{}\n{}\n{}\n{}\n{}\n",
            json!({"type":"header","id":"beta","title":"Beta"}),
            json!({"type":"thinking_level_change","effort":"medium"}),
            json!({"type":"message","id":"b1","timestamp":recent_1,
                "message":{"role":"assistant","model":"gpt-5","usage":{"input":20,"output":10,"totalTokens":30}}}),
            json!({"type":"thinking_level_change","effort":"high"}),
            json!({"type":"message","id":"b2","timestamp":recent_2,
                "message":{"role":"assistant","model":"claude-sonnet","usage":{"input":50,"output":30,"totalTokens":80}}}),
        ),
    )
    .unwrap();

    fs::write(
        dir.path().join("old.jsonl"),
        format!(
            "{}\n{}\n",
            json!({"type":"header","id":"old","title":"Old"}),
            json!({"type":"message","id":"o1","timestamp":old,
                "message":{"role":"assistant","model":"old-model","usage":{"input":600,"output":399,"totalTokens":999}}}),
        ),
    )
    .unwrap();

    let output = assert_cmd::Command::cargo_bin("token-usage")
        .unwrap()
        .args(["--client", "gjc", "--gjc-home"])
        .arg(dir.path())
        .args(["--since", "7d", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();

    let stdout = String::from_utf8(output).unwrap();
    let gen_pos = stdout.find("\"generated_at\"").unwrap();
    let totals_pos = stdout.find("\"totals\"").unwrap();
    let models_pos = stdout.find("\"models\"").unwrap();
    let sessions_pos = stdout.find("\"sessions\"").unwrap();
    assert!(gen_pos < totals_pos && totals_pos < models_pos && models_pos < sessions_pos);

    let json: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let models = json["models"].as_array().unwrap();
    assert_eq!(models.len(), 2);

    for entry in models {
        assert!(entry.get("model").is_some());
        assert!(entry.get("tokens").is_some());
        assert!(entry.get("record_count").is_some());
        assert!(entry.get("session_count").is_some());
        assert!(entry.get("efforts").is_none());
    }

    assert_eq!(models[0]["model"], "gpt-5");
    assert_eq!(models[0]["tokens"]["total_tokens"], 180);
    assert_eq!(models[0]["record_count"], 3);
    assert_eq!(models[0]["session_count"], 2);

    assert_eq!(models[1]["model"], "claude-sonnet");
    assert_eq!(models[1]["tokens"]["total_tokens"], 80);
    assert_eq!(models[1]["record_count"], 1);
    assert_eq!(models[1]["session_count"], 1);

    let model_total_sum: u64 = models
        .iter()
        .map(|m| m["tokens"]["total_tokens"].as_u64().unwrap())
        .sum();
    assert_eq!(
        model_total_sum,
        json["totals"]["total_tokens"].as_u64().unwrap()
    );
    assert_eq!(model_total_sum, 260);
}
