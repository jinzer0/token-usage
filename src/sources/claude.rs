use crate::{
    diagnostics::Diagnostic,
    domain::{Client, MessageId, SessionId, SessionKey, TokenStats, UsageRecord},
    scan::{ParseResult, ScanSummary, SessionMetadata},
};
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::File,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};
use walkdir::WalkDir;

const READ_BUF_CAPACITY: usize = 64 * 1024;

#[derive(Default)]
struct FileOutput {
    entries: Vec<DedupEntry>,
    session_metadata: Vec<SessionMetadata>,
    diagnostics: Vec<Diagnostic>,
    files_scanned: u64,
    lines_read: u64,
    records_skipped: u64,
}

struct DedupEntry {
    dedup_key: String,
    record: UsageRecord,
}

pub fn default_roots() -> Vec<PathBuf> {
    if let Ok(raw) = std::env::var("CLAUDE_CONFIG_DIR") {
        let mut roots = Vec::new();
        for part in raw.split(',') {
            let trimmed = part.trim();
            if trimmed.is_empty() {
                continue;
            }
            roots.push(resolve_projects_root(Path::new(trimmed)));
        }
        if !roots.is_empty() {
            return dedup_paths(roots);
        }
    }

    let home = dirs::home_dir().unwrap_or_default();
    let primary = home.join(".claude").join("projects");
    let xdg = home.join(".config").join("claude").join("projects");

    let mut roots = Vec::new();
    if primary.exists() {
        roots.push(primary.clone());
    }
    if xdg.exists() {
        roots.push(xdg);
    }
    if roots.is_empty() {
        roots.push(primary);
    }
    dedup_paths(roots)
}

pub fn resolve_projects_root(root: &Path) -> PathBuf {
    let projects = root.join("projects");
    if projects.is_dir() {
        projects
    } else {
        root.to_path_buf()
    }
}

fn dedup_paths(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(paths.len());
    for path in paths {
        if seen.insert(path.clone()) {
            out.push(path);
        }
    }
    out
}

pub fn parse(root: &Path) -> Result<ParseResult> {
    let resolved = resolve_projects_root(root);
    parse_roots(&[resolved])
}

pub fn parse_roots(roots: &[PathBuf]) -> Result<ParseResult> {
    let mut summary = ScanSummary {
        client: Some(Client::Claude),
        ..Default::default()
    };

    let mut paths: Vec<PathBuf> = Vec::new();
    let mut seen_files: HashSet<PathBuf> = HashSet::new();

    for root in roots {
        if !root.exists() {
            summary.missing_roots.push(root.clone());
            continue;
        }
        summary.roots_scanned.push(root.clone());

        let mut root_files: Vec<PathBuf> = WalkDir::new(root)
            .into_iter()
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_file())
            .filter(|e| e.path().extension().and_then(|v| v.to_str()) == Some("jsonl"))
            .map(|e| e.into_path())
            .collect();
        root_files.sort();

        if root_files.is_empty() {
            summary.empty_roots.push(root.clone());
            continue;
        }

        for file in root_files {
            if seen_files.insert(file.clone()) {
                paths.push(file);
            }
        }
    }

    if paths.is_empty() {
        return Ok(ParseResult {
            records: vec![],
            session_metadata: vec![],
            diagnostics: vec![],
            summary,
        });
    }

    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .min(paths.len());

    let slots: Vec<Mutex<Option<Result<FileOutput>>>> =
        (0..paths.len()).map(|_| Mutex::new(None)).collect();

    if workers <= 1 {
        for (slot, path) in slots.iter().zip(&paths) {
            *slot.lock().expect("slot lock not poisoned") = Some(parse_file(path));
        }
    } else {
        let next_idx = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| {
                    loop {
                        let idx = next_idx.fetch_add(1, Ordering::Relaxed);
                        if idx >= paths.len() {
                            break;
                        }
                        let res = parse_file(&paths[idx]);
                        *slots[idx].lock().expect("slot lock not poisoned") = Some(res);
                    }
                });
            }
        });
    }

    let mut deduped: HashMap<String, usize> = HashMap::new();
    let mut records: Vec<UsageRecord> = Vec::new();
    let mut session_metadata: Vec<SessionMetadata> = Vec::new();
    let mut diagnostics: Vec<Diagnostic> = Vec::new();

    for slot in slots {
        let output = slot
            .into_inner()
            .expect("slot lock not poisoned")
            .expect("every path slot populated")?;
        session_metadata.extend(output.session_metadata);
        diagnostics.extend(output.diagnostics);
        summary.files_scanned += output.files_scanned;
        summary.lines_read += output.lines_read;
        summary.records_skipped += output.records_skipped;

        for entry in output.entries {
            if let Some(&existing_idx) = deduped.get(&entry.dedup_key) {
                if should_replace(&records[existing_idx], &entry.record) {
                    records[existing_idx] = entry.record;
                }
            } else {
                let idx = records.len();
                deduped.insert(entry.dedup_key, idx);
                records.push(entry.record);
            }
        }
    }

    summary.records_emitted = records.len() as u64;

    Ok(ParseResult {
        records,
        session_metadata,
        diagnostics,
        summary,
    })
}

fn should_replace(existing: &UsageRecord, candidate: &UsageRecord) -> bool {
    let existing_key = (
        existing.tokens.output_total,
        existing.tokens.total_tokens,
        existing.started_at,
    );
    let candidate_key = (
        candidate.tokens.output_total,
        candidate.tokens.total_tokens,
        candidate.started_at,
    );
    candidate_key >= existing_key
}

fn parse_file(path: &Path) -> Result<FileOutput> {
    let mut output = FileOutput {
        files_scanned: 1,
        ..Default::default()
    };
    let file = match File::open(path) {
        Ok(file) => file,
        Err(err) => {
            output.records_skipped += 1;
            output.diagnostics.push(Diagnostic::error(
                Client::Claude,
                "ClaudeFileReadError",
                format!("failed to open {}: {err}", path.display()),
                Some(path.to_path_buf()),
                None,
            ));
            return Ok(output);
        }
    };
    let mut reader = BufReader::with_capacity(READ_BUF_CAPACITY, file);

    let fallback_session_id = path
        .file_stem()
        .and_then(|v| v.to_str())
        .unwrap_or("unknown")
        .to_string();

    let mut session_id = fallback_session_id;
    let mut custom_title: Option<String> = None;
    let mut summary_title: Option<String> = None;
    let mut ai_title: Option<String> = None;
    let mut slug: Option<String> = None;
    let mut workspace: Option<String> = None;
    let mut metadata: BTreeMap<SessionKey, SessionMetadata> = BTreeMap::new();
    let mut file_dedup: HashMap<String, usize> = HashMap::new();

    let mut raw_line = Vec::new();
    let mut line_no: u64 = 0;

    loop {
        raw_line.clear();
        match reader.read_until(b'\n', &mut raw_line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(err) => {
                output.records_skipped += 1;
                output.diagnostics.push(Diagnostic::error(
                    Client::Claude,
                    "ClaudeFileReadError",
                    format!("failed to read {}: {err}", path.display()),
                    Some(path.to_path_buf()),
                    Some(line_no.saturating_add(1)),
                ));
                break;
            }
        }
        line_no += 1;
        output.lines_read += 1;

        let line = match std::str::from_utf8(&raw_line) {
            Ok(line) => line,
            Err(err) => {
                output.records_skipped += 1;
                output.diagnostics.push(Diagnostic::warning(
                    Client::Claude,
                    "ClaudeInvalidUtf8",
                    format!("invalid utf-8 line skipped: {err}"),
                    Some(path.to_path_buf()),
                    Some(line_no),
                ));
                continue;
            }
        };

        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let parsed: ClaudeLine = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(err) => {
                output.records_skipped += 1;
                output.diagnostics.push(Diagnostic::warning(
                    Client::Claude,
                    "ClaudeInvalidJson",
                    format!("malformed jsonl line skipped: {err}"),
                    Some(path.to_path_buf()),
                    Some(line_no),
                ));
                continue;
            }
        };

        if let Some(sid) = non_empty(parsed.session_id.as_deref()) {
            session_id = sid.to_string();
        }
        if let Some(cwd) = non_empty(parsed.cwd.as_deref()) {
            workspace = Some(cwd.to_string());
        }
        if let Some(title) = non_empty(parsed.custom_title.as_deref()) {
            custom_title = Some(title.to_string());
        }
        if let Some(title) = non_empty(parsed.summary.as_deref()) {
            summary_title = Some(title.to_string());
        }
        if let Some(title) = non_empty(parsed.ai_title.as_deref()) {
            ai_title = Some(title.to_string());
        }
        if slug.is_none()
            && let Some(s) = non_empty(parsed.slug.as_deref())
        {
            slug = Some(s.to_string());
        }

        let key = SessionKey {
            client: Client::Claude,
            id: SessionId(session_id.clone()),
        };
        let resolved_name = custom_title
            .clone()
            .or_else(|| summary_title.clone())
            .or_else(|| ai_title.clone())
            .or_else(|| slug.clone());
        if resolved_name.is_some() || workspace.is_some() {
            let meta = metadata
                .entry(key.clone())
                .or_insert_with(|| SessionMetadata {
                    key: key.clone(),
                    parent_candidates: BTreeMap::new(),
                    name: None,
                    workspace: None,
                    source_path: path.to_path_buf(),
                    source_line: Some(line_no),
                });
            if resolved_name.is_some() {
                meta.name = resolved_name.clone();
            }
            if workspace.is_some() {
                meta.workspace = workspace.clone();
            }
        }

        let is_assistant = parsed.entry_type.as_deref() == Some("assistant")
            || parsed.message.as_ref().and_then(|m| m.role.as_deref()) == Some("assistant");
        if !is_assistant {
            continue;
        }

        let Some(message) = parsed.message.as_ref() else {
            continue;
        };
        let Some(usage) = message.usage.as_ref() else {
            continue;
        };
        let Some(model) = non_empty(message.model.as_deref()) else {
            output.records_skipped += 1;
            output.diagnostics.push(Diagnostic::warning(
                Client::Claude,
                "ClaudeMissingModel",
                "assistant usage skipped because model is missing",
                Some(path.to_path_buf()),
                Some(line_no),
            ));
            continue;
        };
        if model == "<synthetic>" {
            continue;
        }

        let tokens = match usage.to_token_stats() {
            Ok(tokens) => tokens,
            Err(err) => {
                output.records_skipped += 1;
                output.diagnostics.push(Diagnostic::error(
                    Client::Claude,
                    "ClaudeTokenOverflow",
                    err.to_string(),
                    Some(path.to_path_buf()),
                    Some(line_no),
                ));
                continue;
            }
        };
        if tokens.total_tokens == 0 {
            continue;
        }

        let started_at = parsed.timestamp.as_deref().and_then(parse_timestamp);

        let msg_id = non_empty(message.id.as_deref()).map(str::to_string);
        let req_id = non_empty(parsed.request_id.as_deref()).map(str::to_string);
        let dedup_key = match (&msg_id, &req_id) {
            (Some(m), Some(r)) => format!("{m}:{r}"),
            (Some(m), None) => format!("msg:{m}"),
            (None, Some(r)) => format!("req:{r}"),
            (None, None) => format!("{}:{line_no}", path.display()),
        };

        let record = UsageRecord {
            session_key: key,
            parent_session_key: None,
            message_id: msg_id.or(req_id).map(MessageId),
            source_path: path.to_path_buf(),
            source_line: Some(line_no),
            started_at,
            session_name: resolved_name,
            workspace: workspace.clone(),
            model: model.to_string(),
            reasoning_effort: None,
            tokens,
        };

        if let Some(&idx) = file_dedup.get(&dedup_key) {
            if should_replace(&output.entries[idx].record, &record) {
                output.entries[idx].record = record;
            }
        } else {
            let idx = output.entries.len();
            file_dedup.insert(dedup_key.clone(), idx);
            output.entries.push(DedupEntry { dedup_key, record });
        }
    }

    // Backfill resolved session name / workspace onto earlier records in the same file
    let final_name = custom_title.or(summary_title).or(ai_title).or(slug);
    for entry in &mut output.entries {
        if final_name.is_some() {
            entry.record.session_name = final_name.clone();
        }
        if entry.record.workspace.is_none() {
            entry.record.workspace = workspace.clone();
        }
    }

    output.session_metadata = metadata.into_values().collect();
    Ok(output)
}

fn non_empty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|s| !s.is_empty())
}

fn parse_timestamp(raw: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

#[derive(Deserialize)]
struct ClaudeLine {
    #[serde(rename = "type", default)]
    entry_type: Option<String>,
    #[serde(rename = "sessionId", default)]
    session_id: Option<String>,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    timestamp: Option<String>,
    #[serde(rename = "requestId", default)]
    request_id: Option<String>,
    #[serde(default)]
    summary: Option<String>,
    #[serde(rename = "customTitle", default)]
    custom_title: Option<String>,
    #[serde(rename = "aiTitle", default)]
    ai_title: Option<String>,
    #[serde(default)]
    slug: Option<String>,
    #[serde(default)]
    message: Option<ClaudeMessage>,
}

#[derive(Deserialize)]
struct ClaudeMessage {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    usage: Option<ClaudeUsage>,
}

#[derive(Deserialize)]
struct ClaudeOutputTokenDetails {
    #[serde(default)]
    thinking_tokens: Option<u64>,
    #[serde(default)]
    reasoning_tokens: Option<u64>,
}

#[derive(Deserialize)]
struct ClaudeUsage {
    #[serde(default)]
    input_tokens: Option<u64>,
    #[serde(default)]
    cache_creation_input_tokens: Option<u64>,
    #[serde(default)]
    cache_read_input_tokens: Option<u64>,
    #[serde(default)]
    output_tokens: Option<u64>,
    #[serde(default)]
    output_tokens_details: Option<ClaudeOutputTokenDetails>,
}

impl ClaudeUsage {
    fn to_token_stats(&self) -> Result<TokenStats> {
        let input_uncached = self.input_tokens.unwrap_or(0);
        let cache_read = self.cache_read_input_tokens.unwrap_or(0);
        let cache_write = self.cache_creation_input_tokens.unwrap_or(0);
        let output_total = self.output_tokens.unwrap_or(0);
        let reasoning = self
            .output_tokens_details
            .as_ref()
            .and_then(|d| d.thinking_tokens.or(d.reasoning_tokens));

        let input_total = input_uncached
            .checked_add(cache_read)
            .and_then(|v| v.checked_add(cache_write))
            .context("claude token overflow in input_total")?;
        let total_tokens = input_total
            .checked_add(output_total)
            .context("claude token overflow in total_tokens")?;

        Ok(TokenStats {
            cache_input_inconsistent: false,
            input_uncached,
            input_total,
            cache_read,
            cache_write,
            output_total,
            reasoning_known: reasoning.unwrap_or(0),
            reasoning_has_unknown: reasoning.is_none(),
            total_tokens,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn parses_claude_projects_dedupes_streaming_and_rolls_up_subagents() {
        let dir = tempfile::tempdir().unwrap();
        let proj = dir.path().join("projects").join("-Users-dev-myapp");
        let subagents = proj.join("sess-1").join("subagents");
        fs::create_dir_all(&subagents).unwrap();

        let main_file = proj.join("sess-1.jsonl");
        let main_content = [
            r#"{"type":"user","sessionId":"sess-1","cwd":"/Users/dev/myapp","timestamp":"2026-03-11T10:00:00Z","message":{"role":"user","content":"hello"}}"#,
            // Streaming chunk 1 (partial output)
            r#"{"type":"assistant","sessionId":"sess-1","cwd":"/Users/dev/myapp","timestamp":"2026-03-11T10:00:01Z","requestId":"req_1","message":{"id":"msg_1","role":"assistant","model":"claude-sonnet-4-5-20250929","usage":{"input_tokens":100,"cache_creation_input_tokens":50,"cache_read_input_tokens":200,"output_tokens":10}}}"#,
            // Streaming chunk 2 (final output for same msg_1 + req_1)
            r#"{"type":"assistant","sessionId":"sess-1","cwd":"/Users/dev/myapp","timestamp":"2026-03-11T10:00:05Z","requestId":"req_1","message":{"id":"msg_1","role":"assistant","model":"claude-sonnet-4-5-20250929","usage":{"input_tokens":100,"cache_creation_input_tokens":50,"cache_read_input_tokens":200,"output_tokens":75}}}"#,
            // Synthetic entry should be ignored
            r#"{"type":"assistant","sessionId":"sess-1","timestamp":"2026-03-11T10:00:06Z","requestId":"req_syn","message":{"id":"msg_syn","role":"assistant","model":"<synthetic>","usage":{"input_tokens":999,"output_tokens":999}}}"#,
            // Summary line sets session name
            r#"{"type":"summary","sessionId":"sess-1","summary":"Refactor auth middleware"}"#,
        ]
        .join("\n");
        fs::write(&main_file, main_content).unwrap();

        let sub_file = subagents.join("agent-a1.jsonl");
        let sub_content = r#"{"type":"assistant","isSidechain":true,"sessionId":"sess-1","cwd":"/Users/dev/myapp","timestamp":"2026-03-11T10:01:00Z","requestId":"req_sub1","message":{"id":"msg_sub1","role":"assistant","model":"claude-haiku-4-5-20251001","usage":{"input_tokens":40,"cache_creation_input_tokens":0,"cache_read_input_tokens":10,"output_tokens":20}}}"#;
        fs::write(&sub_file, sub_content).unwrap();

        let result = parse(dir.path()).unwrap();
        assert_eq!(result.summary.client, Some(Client::Claude));
        assert_eq!(result.summary.files_scanned, 2);
        assert_eq!(result.records.len(), 2);
        assert!(result.diagnostics.is_empty());

        let main_rec = result
            .records
            .iter()
            .find(|r| r.model == "claude-sonnet-4-5-20250929")
            .unwrap();
        assert_eq!(main_rec.session_key.client, Client::Claude);
        assert_eq!(main_rec.session_key.id.0, "sess-1");
        assert_eq!(
            main_rec.session_name.as_deref(),
            Some("Refactor auth middleware")
        );
        assert_eq!(main_rec.workspace.as_deref(), Some("/Users/dev/myapp"));
        assert_eq!(main_rec.tokens.input_uncached, 100);
        assert_eq!(main_rec.tokens.cache_write, 50);
        assert_eq!(main_rec.tokens.cache_read, 200);
        assert_eq!(main_rec.tokens.input_total, 350);
        assert_eq!(main_rec.tokens.output_total, 75);
        assert_eq!(main_rec.tokens.total_tokens, 425);
        assert!(main_rec.tokens.reasoning_has_unknown);

        let sub_rec = result
            .records
            .iter()
            .find(|r| r.model == "claude-haiku-4-5-20251001")
            .unwrap();
        assert_eq!(sub_rec.session_key.id.0, "sess-1");
        assert_eq!(sub_rec.tokens.total_tokens, 70);
    }

    #[test]
    fn missing_and_empty_roots_report_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("does-not-exist");
        let res = parse(&missing).unwrap();
        assert_eq!(res.summary.missing_roots, vec![missing]);
        assert!(res.records.is_empty());

        let empty = dir.path().join("empty");
        fs::create_dir_all(&empty).unwrap();
        let res = parse(&empty).unwrap();
        assert_eq!(res.summary.empty_roots, vec![empty]);
        assert!(res.records.is_empty());
    }

    #[test]
    fn malformed_json_and_overflow_emit_diagnostics_without_aborting() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("bad.jsonl");
        let content = [
            "not valid json",
            r#"{"type":"assistant","sessionId":"s1","message":{"id":"m1","role":"assistant","model":"claude-opus-4-6","usage":{"input_tokens":18446744073709551615,"output_tokens":5}}}"#,
            r#"{"type":"assistant","sessionId":"s1","message":{"id":"m2","role":"assistant","model":"claude-opus-4-6","usage":{"input_tokens":10,"output_tokens":5}}}"#,
        ]
        .join("\n");
        fs::write(&file, content).unwrap();

        let res = parse(dir.path()).unwrap();
        assert_eq!(res.records.len(), 1);
        assert_eq!(res.records[0].tokens.total_tokens, 15);
        assert_eq!(res.summary.records_skipped, 2);
        assert_eq!(res.diagnostics.len(), 2);
        assert_eq!(res.diagnostics[0].code, "ClaudeInvalidJson");
        assert_eq!(res.diagnostics[1].code, "ClaudeTokenOverflow");
    }

    #[test]
    fn parses_ai_title_and_thinking_tokens_details() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("s1.jsonl");
        let content = [
            r#"{"type":"assistant","sessionId":"s1","slug":"random-slug","timestamp":"2026-03-11T10:00:00Z","requestId":"r1","message":{"id":"m1","role":"assistant","model":"claude-opus-5-5","usage":{"input_tokens":10,"cache_read_input_tokens":90,"cache_creation_input_tokens":20,"output_tokens":500,"output_tokens_details":{"thinking_tokens":320}}}}"#,
            r#"{"type":"ai-title","sessionId":"s1","aiTitle":"Fix token parser"}"#,
        ]
        .join("\n");
        fs::write(&file, content).unwrap();

        let res = parse(dir.path()).unwrap();
        assert_eq!(res.records.len(), 1);
        let rec = &res.records[0];
        assert_eq!(rec.session_name.as_deref(), Some("Fix token parser"));
        assert_eq!(rec.tokens.reasoning_known, 320);
        assert!(!rec.tokens.reasoning_has_unknown);
        assert_eq!(rec.tokens.total_tokens, 620);
    }

    #[test]
    fn invalid_utf8_line_emits_diagnostic_and_preserves_valid_lines() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("mixed-utf8.jsonl");
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&[0xff, 0xfe, b'\n']);
        bytes.extend_from_slice(
            br#"{"type":"assistant","sessionId":"s-utf8","timestamp":"2026-03-11T10:00:00Z","requestId":"r1","message":{"id":"m1","role":"assistant","model":"claude-sonnet-4-5-20250929","usage":{"input_tokens":12,"output_tokens":8}}}"#,
        );
        bytes.push(b'\n');
        fs::write(&file, bytes).unwrap();

        let res = parse(dir.path()).unwrap();
        assert_eq!(res.records.len(), 1);
        assert_eq!(res.records[0].tokens.total_tokens, 20);
        assert_eq!(res.diagnostics.len(), 1);
        assert_eq!(res.diagnostics[0].code, "ClaudeInvalidUtf8");
    }
}
