use crate::{
    diagnostics::{Diagnostic, Severity},
    domain::{Client, ReasoningEffort, SessionKey, TokenStats},
    scan::{ParseResult, SessionMetadata, SourceCounts},
    time::{GroupBy, TimeMatch, TimeSelection, bucket_start},
};
use anyhow::{Context, Result};
use chrono::{DateTime, Duration, Local, NaiveDate, Utc};
use serde::Serialize;
use std::collections::BTreeMap;

mod tokscale;

#[derive(Clone, Debug, Serialize)]
pub struct EffortStats {
    pub effort: Option<ReasoningEffort>,
    pub tokens: TokenStats,
    pub record_count: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct ModelStats {
    pub model: String,
    pub tokens: TokenStats,
    pub efforts: Vec<EffortStats>,
    pub record_count: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct ModelTotalStats {
    pub model: String,
    pub tokens: TokenStats,
    pub record_count: u64,
    pub session_count: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct SessionStats {
    pub key: SessionKey,
    pub parent: Option<SessionKey>,
    pub name: Option<String>,
    pub workspace: Option<String>,
    pub started_at: Option<DateTime<Utc>>,
    pub last_used_at: Option<DateTime<Utc>>,
    pub tokens: TokenStats,
    pub models: Vec<ModelStats>,
    pub record_count: u64,
    #[serde(skip_serializing)]
    pub daily: Vec<SessionDayStats>,
}

#[derive(Clone, Debug)]
pub struct SessionDayStats {
    pub day: Option<NaiveDate>,
    pub tokens: TokenStats,
    pub models: Vec<ModelStats>,
    pub record_count: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct AggregateSnapshot {
    pub generated_at: DateTime<Utc>,
    pub totals: TokenStats,
    pub models: Vec<ModelTotalStats>,
    pub sessions: Vec<SessionStats>,
    #[serde(skip_serializing)]
    pub dates: Vec<DateStats>,
    pub timeline: Vec<TimeBucket>,
    pub periods: PeriodUsage,
    pub diagnostics: Vec<Diagnostic>,
    pub source_counts: SourceCounts,
}

#[derive(Clone, Debug)]
pub struct SessionDayRef {
    pub session_index: usize,
    pub day_index: usize,
}

#[derive(Clone, Debug)]
pub struct DateStats {
    pub day: Option<NaiveDate>,
    pub tokens: TokenStats,
    pub record_count: u64,
    pub sessions: Vec<SessionDayRef>,
}

#[derive(Clone, Debug, Serialize)]
pub struct TimeBucket {
    pub start: DateTime<Utc>,
    pub tokens: TokenStats,
    pub record_count: u64,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct PeriodUsage {
    pub today: TokenStats,
    pub seven_days: TokenStats,
    pub thirty_days: TokenStats,
}

#[derive(Clone, Debug, Default)]
pub struct AggregateOptions {
    pub time_selection: TimeSelection,
    pub group_by: Option<GroupBy>,
}

#[derive(Debug, thiserror::Error)]
pub enum SelectorError {
    #[error("session not found: {0}")]
    NotFound(String),
    #[error("ambiguous session selector {selector}; candidates: {candidates:?}")]
    Ambiguous {
        selector: String,
        candidates: Vec<String>,
    },
}

pub fn aggregate(results: Vec<ParseResult>) -> Result<AggregateSnapshot> {
    aggregate_with_options(results, &AggregateOptions::default())
}

pub fn aggregate_with_options(
    results: Vec<ParseResult>,
    options: &AggregateOptions,
) -> Result<AggregateSnapshot> {
    let mut source_counts = SourceCounts::default();
    let mut diagnostics = Vec::new();
    let graph = collect_sessions(&results);
    let roots = resolve_roots(&graph, &mut diagnostics)?;
    checked_count(
        &mut source_counts.warnings,
        diagnostics.len() as u64,
        "warnings",
    )?;
    let mut by_session: BTreeMap<SessionKey, tokscale::SessionAccumulator> = BTreeMap::new();
    let mut model_names = tokscale::ModelNames::default();
    let mut timeline: BTreeMap<DateTime<Utc>, TimeBucket> = BTreeMap::new();
    let mut periods = PeriodUsage::default();
    let now = Local::now();
    let today_start = crate::time::build_selection(true, None, None, now)?.since;
    let seven_days_start = now
        .checked_sub_signed(Duration::days(7))
        .context("seven-day period start overflow")?
        .with_timezone(&Utc);
    let thirty_days_start = now
        .checked_sub_signed(Duration::days(30))
        .context("thirty-day period start overflow")?
        .with_timezone(&Utc);

    for result in results {
        merge_source_counts(&mut source_counts, &result)?;
        diagnostics.extend(result.diagnostics);
        for record in result.records {
            let root = roots.get(&record.session_key);
            let key = root.unwrap_or(&record.session_key);
            // Clone the key and resolved metadata only once per session, even
            // when thousands of child messages are attributed to the same root.
            let session = match by_session.get_mut(key) {
                Some(session) => session,
                None => by_session.entry(key.clone()).or_insert_with(|| {
                    tokscale::SessionAccumulator::new(root.map(|root| &graph[root]))
                }),
            };
            session.observe_timestamp(record.started_at);
            match options.time_selection.contains(record.started_at) {
                TimeMatch::Included => {}
                TimeMatch::MissingTimestamp => {
                    checked_count(
                        &mut source_counts.records_missing_timestamp_filtered,
                        1,
                        "missing timestamp filtered",
                    )?;
                    continue;
                }
                TimeMatch::OutsideRange => {
                    checked_count(&mut source_counts.records_time_filtered, 1, "time filtered")?;
                    continue;
                }
            }
            if let Some(group_by) = options.group_by
                && let Some(started_at) = record.started_at
            {
                let start = bucket_start(started_at, group_by)?;
                let bucket = timeline.entry(start).or_insert_with(|| TimeBucket {
                    start,
                    tokens: TokenStats::default(),
                    record_count: 0,
                });
                bucket
                    .tokens
                    .checked_add_assign(&record.tokens)
                    .context("timeline bucket")?;
                checked_count(&mut bucket.record_count, 1, "timeline records")?;
            } else if options.group_by.is_some() {
                checked_count(
                    &mut source_counts.records_missing_timestamp_filtered,
                    1,
                    "missing timestamp filtered",
                )?;
            }
            if let Some(started_at) = record.started_at {
                if today_start.is_some_and(|start| started_at >= start) {
                    periods
                        .today
                        .checked_add_assign(&record.tokens)
                        .context("today period")?;
                }
                if started_at >= seven_days_start {
                    periods
                        .seven_days
                        .checked_add_assign(&record.tokens)
                        .context("seven-day period")?;
                }
                if started_at >= thirty_days_start {
                    periods
                        .thirty_days
                        .checked_add_assign(&record.tokens)
                        .context("thirty-day period")?;
                }
            }
            session
                .add_message(&record, &mut model_names)
                .with_context(|| format!("session {}", key.qualified()))?;
        }
    }

    drop(model_names);
    let mut sessions = by_session
        .into_iter()
        .map(|(key, accumulator)| accumulator.finish(key))
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    sessions.sort_by(|a, b| {
        b.tokens
            .total_tokens
            .cmp(&a.tokens.total_tokens)
            .then_with(|| a.key.qualified().cmp(&b.key.qualified()))
    });

    let mut totals = TokenStats::default();
    let mut dates: BTreeMap<Option<NaiveDate>, DateStats> = BTreeMap::new();
    for (session_index, session) in sessions.iter().enumerate() {
        totals
            .checked_add_assign(&session.tokens)
            .context("snapshot totals")?;
        for (day_index, day) in session.daily.iter().enumerate() {
            let date = dates.entry(day.day).or_insert_with(|| DateStats {
                day: day.day,
                tokens: TokenStats::default(),
                record_count: 0,
                sessions: Vec::new(),
            });
            date.tokens
                .checked_add_assign(&day.tokens)
                .context("global date totals")?;
            checked_count(
                &mut date.record_count,
                day.record_count,
                "global date records",
            )?;
            date.sessions.push(SessionDayRef {
                session_index,
                day_index,
            });
        }
    }
    let models = aggregate_models(&sessions)?;
    Ok(AggregateSnapshot {
        generated_at: Utc::now(),
        totals,
        models,
        sessions,
        dates: dates.into_values().rev().collect(),
        timeline: timeline.into_values().collect(),
        periods,
        diagnostics,
        source_counts,
    })
}

fn aggregate_models(sessions: &[SessionStats]) -> Result<Vec<ModelTotalStats>> {
    let mut by_model: BTreeMap<&str, ModelTotalStats> = BTreeMap::new();
    for session in sessions {
        for model_stat in &session.models {
            let entry = by_model
                .entry(model_stat.model.as_str())
                .or_insert_with(|| ModelTotalStats {
                    model: model_stat.model.clone(),
                    tokens: TokenStats::default(),
                    record_count: 0,
                    session_count: 0,
                });
            entry
                .tokens
                .checked_add_assign(&model_stat.tokens)
                .context("snapshot model totals")?;
            checked_count(
                &mut entry.record_count,
                model_stat.record_count,
                "snapshot model records",
            )?;
            entry.session_count = entry
                .session_count
                .checked_add(1)
                .context("snapshot model session count")?;
        }
    }
    let mut models: Vec<_> = by_model.into_values().collect();
    models.sort_by(|a, b| {
        b.tokens
            .total_tokens
            .cmp(&a.tokens.total_tokens)
            .then_with(|| a.model.cmp(&b.model))
    });
    Ok(models)
}

fn rollup_client(client: Client) -> bool {
    matches!(client, Client::Gjc | Client::Codex)
}

fn collect_sessions(results: &[ParseResult]) -> BTreeMap<SessionKey, SessionMetadata> {
    let mut graph = BTreeMap::<&SessionKey, SessionMetadata>::new();
    // Complete metadata titles first, so earlier usage cannot hide late patches.
    let mut metadata = results
        .iter()
        .flat_map(|r| &r.session_metadata)
        .collect::<Vec<_>>();
    metadata.sort_by(|a, b| {
        (&a.source_path, a.source_line, &a.name, &a.workspace).cmp(&(
            &b.source_path,
            b.source_line,
            &b.name,
            &b.workspace,
        ))
    });
    for item in metadata {
        if !rollup_client(item.key.client) {
            continue;
        }
        let entry = graph.entry(&item.key).or_insert_with(|| item.clone());
        if entry.name.is_none() {
            entry.name = item.name.clone();
        }
        if entry.workspace.is_none() {
            entry.workspace = item.workspace.clone();
        }
        for (parent, (path, line)) in &item.parent_candidates {
            entry.add_parent(parent.clone(), path.clone(), *line);
        }
    }
    let mut records = results
        .iter()
        .flat_map(|r| &r.records)
        .filter(|r| rollup_client(r.session_key.client))
        .collect::<Vec<_>>();
    records.sort_by(|a, b| {
        (&a.source_path, a.source_line, &a.session_name, &a.workspace).cmp(&(
            &b.source_path,
            b.source_line,
            &b.session_name,
            &b.workspace,
        ))
    });
    for record in records {
        let entry = graph
            .entry(&record.session_key)
            .or_insert_with(|| SessionMetadata {
                key: record.session_key.clone(),
                parent_candidates: BTreeMap::new(),
                name: None,
                workspace: None,
                source_path: record.source_path.clone(),
                source_line: record.source_line,
            });
        if entry.name.is_none() {
            entry.name = record.session_name.clone();
        }
        if entry.workspace.is_none() {
            entry.workspace = record.workspace.clone();
        }
        if let Some(parent) = &record.parent_session_key {
            entry.add_parent(
                parent.clone(),
                record.source_path.clone(),
                record.source_line,
            );
        }
    }
    graph
        .into_iter()
        .map(|(key, item)| (key.clone(), item))
        .collect()
}

fn resolve_roots(
    graph: &BTreeMap<SessionKey, SessionMetadata>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<BTreeMap<SessionKey, SessionKey>> {
    let mut edges = BTreeMap::new();
    for (key, item) in graph {
        let prefix = if key.client == Client::Gjc {
            "Gjc"
        } else {
            "Codex"
        };
        if item.parent_candidates.len() > 1 {
            let (path, line) = item
                .parent_candidates
                .values()
                .min()
                .expect("multiple parent candidates");
            let parents = item
                .parent_candidates
                .keys()
                .map(SessionKey::qualified)
                .collect::<Vec<_>>();
            diagnostics.push(Diagnostic::warning(
                key.client,
                format!("{prefix}ParentConflict"),
                format!(
                    "{} has conflicting parents {parents:?}; outgoing edge excluded",
                    key.qualified()
                ),
                Some(path.clone()),
                *line,
            ));
        } else if let Some((parent, (path, line))) = item.parent_candidates.iter().next() {
            if parent.client == key.client && graph.contains_key(parent) {
                edges.insert(key.clone(), parent.clone());
            } else {
                diagnostics.push(Diagnostic::warning(
                    key.client,
                    format!("{prefix}OrphanSession"),
                    format!(
                        "{} parent {} is missing; retaining last existing ancestor",
                        key.qualified(),
                        parent.qualified()
                    ),
                    Some(path.clone()),
                    *line,
                ));
            }
        }
    }
    // None means the chain reaches a cycle: every such start retains its own ID.
    let mut memo = BTreeMap::<SessionKey, Option<SessionKey>>::new();
    for start in graph.keys() {
        if memo.contains_key(start) {
            continue;
        }
        let mut path = Vec::new();
        let mut positions = BTreeMap::new();
        let mut current = start.clone();
        let resolution = loop {
            if let Some(resolved) = memo.get(&current) {
                break resolved.clone();
            }
            if let Some(&position) = positions.get(&current) {
                let cycle: &[SessionKey] = &path[position..];
                let representative = cycle.iter().min().expect("cycle is nonempty");
                let item = &graph[representative];
                let (source_path, source_line) = item
                    .parent_candidates
                    .values()
                    .next()
                    .expect("cycle node has a parent");
                let prefix = if representative.client == Client::Gjc {
                    "Gjc"
                } else {
                    "Codex"
                };
                diagnostics.push(Diagnostic::warning(representative.client, format!("{prefix}SessionCycle"),
                    format!("parent cycle containing {}; cycle-reaching sessions retain original identities", representative.qualified()),
                    Some(source_path.clone()), *source_line));
                break None;
            }
            positions.insert(current.clone(), path.len());
            path.push(current.clone());
            match edges.get(&current) {
                Some(parent) => current = parent.clone(),
                None => break Some(current),
            }
        };
        for key in path {
            memo.insert(key, resolution.clone());
        }
    }
    Ok(memo
        .into_iter()
        .map(|(key, root)| {
            let root = root.unwrap_or_else(|| key.clone());
            (key, root)
        })
        .collect())
}

fn checked_count(sum: &mut u64, value: u64, field: &str) -> Result<()> {
    *sum = sum
        .checked_add(value)
        .ok_or_else(|| anyhow::anyhow!("count overflow in {field}: {sum} + {value}"))?;
    Ok(())
}

fn merge_source_counts(counts: &mut SourceCounts, result: &ParseResult) -> Result<()> {
    let summary = &result.summary;
    counts.roots_scanned.extend(summary.roots_scanned.clone());
    counts.missing_roots.extend(summary.missing_roots.clone());
    counts.empty_roots.extend(summary.empty_roots.clone());
    checked_count(
        &mut counts.files_scanned,
        summary.files_scanned,
        "files_scanned",
    )?;
    checked_count(&mut counts.lines_read, summary.lines_read, "lines_read")?;
    checked_count(
        &mut counts.records_emitted,
        summary.records_emitted,
        "records_emitted",
    )?;
    checked_count(
        &mut counts.records_skipped,
        summary.records_skipped,
        "records_skipped",
    )?;
    checked_count(
        &mut counts.records_time_filtered,
        summary.records_time_filtered,
        "records_time_filtered",
    )?;
    checked_count(
        &mut counts.records_missing_timestamp_filtered,
        summary.records_missing_timestamp_filtered,
        "records_missing_timestamp_filtered",
    )?;
    for diagnostic in &result.diagnostics {
        match diagnostic.severity {
            Severity::Warning => checked_count(&mut counts.warnings, 1, "warnings")?,
            Severity::Error => checked_count(&mut counts.errors, 1, "errors")?,
        }
    }
    Ok(())
}

fn effort_label(effort: &Option<ReasoningEffort>) -> String {
    effort
        .as_ref()
        .map(|v| v.label())
        .unwrap_or_else(|| "~none".into())
}

pub fn resolve_session<'a>(
    snapshot: &'a AggregateSnapshot,
    selector: &str,
) -> Result<&'a SessionStats, SelectorError> {
    if let Some((client, id)) = selector.split_once(':')
        && let Some(found) = snapshot
            .sessions
            .iter()
            .find(|s| s.key.client.to_string() == client && s.key.id.0 == id)
    {
        return Ok(found);
    }
    let matches = snapshot
        .sessions
        .iter()
        .filter(|s| {
            s.key.id.0 == selector
                || s.key.id.0.starts_with(selector)
                || s.name
                    .as_deref()
                    .is_some_and(|n| n == selector || n.starts_with(selector))
        })
        .collect::<Vec<_>>();
    match matches.as_slice() {
        [one] => Ok(one),
        [] => Err(SelectorError::NotFound(selector.into())),
        many => Err(SelectorError::Ambiguous {
            selector: selector.into(),
            candidates: many.iter().map(|s| s.key.qualified()).collect(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{Client, SessionId, UsageRecord};

    fn fixture_record(
        client: Client,
        id: &str,
        at: Option<DateTime<Utc>>,
        tokens: TokenStats,
    ) -> UsageRecord {
        UsageRecord {
            session_key: SessionKey {
                client,
                id: SessionId(id.into()),
            },
            parent_session_key: None,
            message_id: None,
            source_path: "fixture".into(),
            source_line: None,
            started_at: at,
            session_name: None,
            workspace: None,
            model: "raw-model".into(),
            reasoning_effort: None,
            tokens,
        }
    }

    fn fixture(records: Vec<UsageRecord>) -> ParseResult {
        let mut result = ParseResult::empty(Client::Gjc, "fixture".into());
        result.records = records;
        result
    }

    fn metadata(client: Client, id: &str, parents: &[&str], name: Option<&str>) -> SessionMetadata {
        let mut item = SessionMetadata {
            key: SessionKey {
                client,
                id: SessionId(id.into()),
            },
            parent_candidates: BTreeMap::new(),
            name: name.map(str::to_string),
            workspace: None,
            source_path: "metadata".into(),
            source_line: Some(1),
        };
        for parent in parents {
            item.add_parent(
                SessionKey {
                    client,
                    id: SessionId((*parent).into()),
                },
                "metadata".into(),
                Some(1),
            );
        }
        item
    }

    #[test]
    fn candidate_union_is_sticky_and_locations_are_minimum() {
        let mut first = fixture(Vec::new());
        let mut child = metadata(Client::Gjc, "child", &["a", "b"], Some("Child"));
        child.add_parent(
            metadata(Client::Gjc, "a", &[], None).key,
            "aaa".into(),
            Some(9),
        );
        first.session_metadata = vec![
            child,
            metadata(Client::Gjc, "a", &[], None),
            metadata(Client::Gjc, "b", &[], None),
        ];
        let mut record = fixture_record(Client::Gjc, "child", None, field_tokens(6, 3));
        record.parent_session_key = Some(metadata(Client::Gjc, "a", &[], None).key);
        let mut second = fixture(vec![
            record,
            fixture_record(Client::Gjc, "grandchild", None, field_tokens(6, 4)),
        ]);
        second.session_metadata = vec![
            metadata(Client::Gjc, "child", &["a"], None),
            metadata(Client::Gjc, "grandchild", &["child"], None),
        ];
        let graph = collect_sessions(&[first.clone(), second.clone()]);
        let child_key = metadata(Client::Gjc, "child", &[], None).key;
        assert_eq!(graph[&child_key].parent_candidates.len(), 2);
        assert_eq!(
            graph[&child_key].parent_candidates[&metadata(Client::Gjc, "a", &[], None).key],
            ("aaa".into(), Some(9))
        );
        let mut diagnostics = Vec::new();
        let roots = resolve_roots(&graph, &mut diagnostics).unwrap();
        assert_eq!(
            roots[&metadata(Client::Gjc, "grandchild", &[], None).key],
            child_key
        );
        for results in [vec![first.clone(), second.clone()], vec![second, first]] {
            let snapshot = aggregate(results).unwrap();
            assert_eq!(snapshot.sessions.len(), 1);
            assert_eq!(snapshot.sessions[0].key, child_key);
            assert_eq!(snapshot.sessions[0].record_count, 2);
            assert_eq!(snapshot.source_counts.warnings, 1);
            assert_eq!(snapshot.source_counts.records_skipped, 0);
            assert_eq!(snapshot.totals.total_tokens, 7);
            assert_eq!(snapshot.diagnostics[0].code, "GjcParentConflict");
            assert_eq!(snapshot.diagnostics[0].path, Some("aaa".into()));
            assert_eq!(snapshot.diagnostics[0].line, Some(9));
        }
    }

    #[test]
    fn iterative_resolver_handles_deep_chains_cycle_entries_orphans_and_mixed_keys() {
        let mut result = fixture(Vec::new());
        result
            .session_metadata
            .push(metadata(Client::Gjc, "0", &[], Some("Root")));
        for index in 1..2000 {
            result.session_metadata.push(metadata(
                Client::Gjc,
                &index.to_string(),
                &[&(index - 1).to_string()],
                None,
            ));
        }
        result.session_metadata.extend([
            metadata(Client::Codex, "0", &[], Some("Other source")),
            metadata(Client::Gjc, "a", &["b"], None),
            metadata(Client::Gjc, "b", &["a"], None),
            metadata(Client::Gjc, "entry", &["a"], None),
            metadata(Client::Gjc, "orphan", &["missing"], None),
            metadata(Client::Gjc, "orphan-child", &["orphan"], None),
        ]);
        let graph = collect_sessions(&[result]);
        let mut diagnostics = Vec::new();
        let roots = resolve_roots(&graph, &mut diagnostics).unwrap();
        let key = |client, id| metadata(client, id, &[], None).key;
        assert_eq!(roots[&key(Client::Gjc, "1999")], key(Client::Gjc, "0"));
        assert_eq!(roots[&key(Client::Codex, "0")], key(Client::Codex, "0"));
        for id in ["a", "b", "entry"] {
            assert_eq!(roots[&key(Client::Gjc, id)], key(Client::Gjc, id));
        }
        assert_eq!(
            roots[&key(Client::Gjc, "orphan-child")],
            key(Client::Gjc, "orphan")
        );
        assert_eq!(
            diagnostics
                .iter()
                .filter(|d| d.code == "GjcSessionCycle")
                .count(),
            1
        );
        assert_eq!(
            diagnostics
                .iter()
                .filter(|d| d.code == "GjcOrphanSession")
                .count(),
            1
        );
    }

    #[test]
    fn lineage_and_root_recency_are_resolved_before_time_filtering() {
        let early: DateTime<Utc> = "2026-03-10T12:00:00Z".parse().unwrap();
        let late = early + Duration::days(2);
        let mut result = fixture(vec![
            fixture_record(Client::Gjc, "child", Some(early), field_tokens(6, 7)),
            fixture_record(Client::Gjc, "root", Some(late), field_tokens(6, u64::MAX)),
        ]);
        result.session_metadata = vec![
            metadata(Client::Gjc, "root", &[], Some("Root title")),
            metadata(Client::Gjc, "child", &["root"], Some("Child title")),
        ];
        let snapshot = aggregate_with_options(
            vec![result],
            &AggregateOptions {
                time_selection: TimeSelection {
                    since: Some(early),
                    until: Some(early + Duration::seconds(1)),
                },
                group_by: Some(GroupBy::Day),
            },
        )
        .unwrap();
        assert_eq!(snapshot.sessions.len(), 1);
        let session = &snapshot.sessions[0];
        assert_eq!(session.key.id.0, "root");
        assert_eq!(session.name.as_deref(), Some("Root title"));
        assert_eq!(session.started_at, Some(early));
        assert_eq!(session.last_used_at, Some(late));
        assert_eq!(session.tokens.total_tokens, 7);
        assert_eq!(snapshot.timeline[0].tokens.total_tokens, 7);
        assert_eq!(snapshot.dates[0].tokens.total_tokens, 7);
        assert_eq!(snapshot.source_counts.records_time_filtered, 1);
    }

    #[test]
    fn rollup_preserves_periods_tokens_titles_and_overflow() {
        let at = Utc::now() + Duration::seconds(1);
        let mut record = fixture_record(Client::Gjc, "child", Some(at), field_tokens(6, 7));
        record.session_name = Some("Child must not leak".into());
        record.reasoning_effort = Some(ReasoningEffort::High);
        let mut result = fixture(vec![record.clone()]);
        result.session_metadata = vec![
            metadata(Client::Gjc, "root", &[], None),
            metadata(Client::Gjc, "child", &["root"], Some("Child")),
        ];
        let snapshot = aggregate(vec![result.clone()]).unwrap();
        assert_eq!(snapshot.sessions[0].key.id.0, "root");
        assert!(snapshot.sessions[0].name.is_none());
        assert!(snapshot.sessions[0].parent.is_none());
        assert_eq!(
            snapshot.sessions[0].models[0].efforts[0].effort,
            Some(ReasoningEffort::High)
        );
        assert_eq!(snapshot.totals, record.tokens);
        assert_eq!(snapshot.periods.today, record.tokens);
        assert_eq!(snapshot.periods.seven_days, record.tokens);
        assert_eq!(snapshot.periods.thirty_days, record.tokens);
        result.records[0].tokens.total_tokens = u64::MAX;
        result.records[0].started_at = None;
        record.started_at = None;
        record.tokens.total_tokens = 1;
        result.records.push(record);
        assert!(format!("{:#}", aggregate(vec![result]).unwrap_err()).contains("total_tokens"));
    }

    fn field_tokens(field: usize, value: u64) -> TokenStats {
        let mut tokens = TokenStats::default();
        let fields = [
            &mut tokens.input_uncached,
            &mut tokens.input_total,
            &mut tokens.cache_read,
            &mut tokens.cache_write,
            &mut tokens.output_total,
            &mut tokens.reasoning_known,
            &mut tokens.total_tokens,
        ];
        *fields.into_iter().nth(field).unwrap() = value;
        tokens
    }

    #[test]
    fn inconsistent_cache_survives_day_and_session_merges_but_respects_time_filters() {
        let last = Utc::now();
        let first = last - Duration::days(2);
        // The second record's separate cache writes leave room for the first
        // record's excess reads to disappear in a totals-only check.
        let bad = fixture_record(
            Client::Claude,
            "same",
            Some(first),
            TokenStats {
                input_total: 5,
                cache_read: 8,
                total_tokens: 5,
                ..Default::default()
            },
        );
        let good = fixture_record(
            Client::Claude,
            "same",
            Some(last),
            TokenStats {
                input_total: 20,
                input_uncached: 10,
                cache_write: 10,
                total_tokens: 20,
                ..Default::default()
            },
        );
        let data = fixture(vec![bad, good]);
        let snapshot = aggregate_with_options(
            vec![data.clone()],
            &AggregateOptions {
                group_by: Some(GroupBy::Day),
                ..Default::default()
            },
        )
        .unwrap();
        let session = &snapshot.sessions[0];
        for tokens in [
            &snapshot.totals,
            &snapshot.models[0].tokens,
            &session.tokens,
            &session.models[0].tokens,
            &session.models[0].efforts[0].tokens,
            &snapshot.periods.seven_days,
        ] {
            assert_eq!(
                (
                    tokens.total_tokens,
                    tokens.input_total,
                    tokens.cache_read,
                    tokens.input_uncached
                ),
                (25, 25, 8, 10)
            );
            assert!(!tokens.valid_cache_input());
        }
        assert!(session.daily[0].tokens.valid_cache_input());
        assert!(!session.daily[1].tokens.valid_cache_input());
        assert!(!snapshot.timeline[0].tokens.valid_cache_input());
        assert!(snapshot.timeline[1].tokens.valid_cache_input());
        assert!(
            !serde_json::to_value(&snapshot.totals)
                .unwrap()
                .as_object()
                .unwrap()
                .contains_key("cache_input_inconsistent")
        );
        let recent = aggregate_with_options(
            vec![data],
            &AggregateOptions {
                time_selection: TimeSelection {
                    since: Some(last),
                    until: None,
                },
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(recent.totals.total_tokens, 20);
        assert!(recent.totals.valid_cache_input());
    }

    #[test]
    fn all_clients_accept_max_and_reject_max_plus_one_in_every_field() {
        for client in [Client::Codex, Client::Gjc, Client::OpenCode] {
            for field in 0..7 {
                let mut records = vec![
                    fixture_record(client, "one", None, field_tokens(field, u64::MAX - 1)),
                    fixture_record(client, "two", None, field_tokens(field, 1)),
                ];
                assert!(aggregate(vec![fixture(records.clone())]).is_ok());
                records.push(fixture_record(
                    client,
                    "three",
                    None,
                    field_tokens(field, 1),
                ));
                assert!(aggregate(vec![fixture(records)]).is_err());
            }
        }
    }

    #[test]
    fn recency_is_pre_filter_but_usage_and_start_are_filtered() {
        let early: DateTime<Utc> = "2026-03-10T12:00:00.123456789Z".parse().unwrap();
        let late = early + Duration::days(2);
        let tokens = TokenStats {
            total_tokens: 7,
            ..Default::default()
        };
        let result = fixture(vec![
            fixture_record(Client::Gjc, "kept", Some(early), tokens.clone()),
            fixture_record(Client::Gjc, "kept", Some(late), field_tokens(6, u64::MAX)),
            fixture_record(Client::Gjc, "removed", Some(late), tokens),
            fixture_record(Client::Gjc, "kept", None, field_tokens(6, 1)),
        ]);
        let snapshot = aggregate_with_options(
            vec![result],
            &AggregateOptions {
                time_selection: TimeSelection {
                    since: Some(early),
                    until: Some(early + Duration::seconds(1)),
                },
                group_by: Some(GroupBy::Day),
            },
        )
        .unwrap();
        assert_eq!(snapshot.sessions.len(), 1);
        assert_eq!(snapshot.sessions[0].started_at, Some(early));
        assert_eq!(snapshot.sessions[0].last_used_at, Some(late));
        assert_eq!(snapshot.totals.total_tokens, 7);
        assert_eq!(snapshot.timeline[0].tokens.total_tokens, 7);
        assert_eq!(snapshot.source_counts.records_time_filtered, 2);
        assert_eq!(snapshot.source_counts.records_missing_timestamp_filtered, 1);
    }

    #[test]
    fn global_dates_reference_sorted_sessions_and_conserve_unknown_and_zero_records() {
        let at: DateTime<Utc> = "2026-03-10T12:00:00Z".parse().unwrap();
        let snapshot = aggregate(vec![fixture(vec![
            fixture_record(Client::Gjc, "low", Some(at), field_tokens(6, 3)),
            fixture_record(Client::Codex, "high", Some(at), field_tokens(6, 9)),
            fixture_record(
                Client::Gjc,
                "low",
                None,
                TokenStats {
                    reasoning_has_unknown: true,
                    ..Default::default()
                },
            ),
            fixture_record(Client::OpenCode, "zero", None, TokenStats::default()),
        ])])
        .unwrap();
        assert_eq!(snapshot.sessions[0].key.id.0, "high");
        assert_eq!(snapshot.dates.len(), 2);
        assert_eq!(
            snapshot.dates[0].day,
            Some(at.with_timezone(&Local).date_naive())
        );
        assert_eq!(snapshot.dates[1].day, None);
        assert_eq!(snapshot.dates[1].record_count, 2);
        assert!(snapshot.dates[1].tokens.reasoning_has_unknown);
        let mut total = TokenStats::default();
        for date in &snapshot.dates {
            total.checked_add_assign(&date.tokens).unwrap();
            let mut day_total = TokenStats::default();
            let mut count = 0;
            for reference in &date.sessions {
                let day = &snapshot.sessions[reference.session_index].daily[reference.day_index];
                assert_eq!(day.day, date.day);
                day_total.checked_add_assign(&day.tokens).unwrap();
                count += day.record_count;
            }
            assert_eq!(day_total, date.tokens);
            assert_eq!(count, date.record_count);
        }
        assert_eq!(total, snapshot.totals);
        assert_eq!(total.total_tokens, 12);
        assert!(total.reasoning_has_unknown);
    }

    #[test]
    fn summary_and_count_overflows_are_errors() {
        let mut first = fixture(Vec::new());
        first.summary.records_emitted = u64::MAX;
        let mut second = fixture(Vec::new());
        second.summary.records_emitted = 1;
        assert!(aggregate(vec![first, second]).is_err());
        let mut count = u64::MAX;
        assert!(checked_count(&mut count, 1, "test records").is_err());
        assert_eq!(count, u64::MAX);
    }

    #[test]
    fn timeline_and_period_overflows_propagate_context() {
        let at = Utc::now() + Duration::seconds(1);
        let records = vec![
            fixture_record(Client::Codex, "one", Some(at), field_tokens(6, u64::MAX)),
            fixture_record(Client::Gjc, "two", Some(at), field_tokens(6, 1)),
        ];
        let timeline_error = aggregate_with_options(
            vec![fixture(records.clone())],
            &AggregateOptions {
                group_by: Some(GroupBy::Day),
                ..Default::default()
            },
        )
        .unwrap_err();
        assert_eq!(timeline_error.to_string(), "timeline bucket");
        assert!(format!("{timeline_error:#}").contains("total_tokens"));
        let period_error = aggregate(vec![fixture(records)]).unwrap_err();
        assert_eq!(period_error.to_string(), "today period");
        assert!(format!("{period_error:#}").contains("total_tokens"));
    }

    #[test]
    fn daily_keeps_local_dates_midnight_and_dst() {
        let zone = std::env::var("TZ").unwrap_or_default();
        let cases: Vec<(&str, NaiveDate)> = match zone.as_str() {
            "Asia/Seoul" => vec![
                (
                    "2026-03-10T14:59:59.999Z",
                    NaiveDate::from_ymd_opt(2026, 3, 10).unwrap(),
                ),
                (
                    "2026-03-10T15:00:00Z",
                    NaiveDate::from_ymd_opt(2026, 3, 11).unwrap(),
                ),
            ],
            "America/New_York" => vec![
                (
                    "2026-03-08T06:59:59.999Z",
                    NaiveDate::from_ymd_opt(2026, 3, 8).unwrap(),
                ),
                (
                    "2026-03-08T07:00:00Z",
                    NaiveDate::from_ymd_opt(2026, 3, 8).unwrap(),
                ),
                (
                    "2026-11-01T05:30:00Z",
                    NaiveDate::from_ymd_opt(2026, 11, 1).unwrap(),
                ),
                (
                    "2026-11-01T06:30:00Z",
                    NaiveDate::from_ymd_opt(2026, 11, 1).unwrap(),
                ),
                (
                    "2026-10-10T03:59:59.999Z",
                    NaiveDate::from_ymd_opt(2026, 10, 9).unwrap(),
                ),
                (
                    "2026-10-10T04:00:00Z",
                    NaiveDate::from_ymd_opt(2026, 10, 10).unwrap(),
                ),
            ],
            "America/Sao_Paulo" => vec![(
                "2018-11-04T03:30:00Z",
                NaiveDate::from_ymd_opt(2018, 11, 4).unwrap(),
            )],
            _ => {
                let time = "2026-03-10T12:00:00Z".parse::<DateTime<Utc>>().unwrap();
                vec![(
                    "2026-03-10T12:00:00Z",
                    time.with_timezone(&Local).date_naive(),
                )]
            }
        };
        let mut result = ParseResult::empty(Client::Gjc, "timezone-fixture".into());
        let mut expected: BTreeMap<NaiveDate, u64> = BTreeMap::new();
        for (time, day) in &cases {
            *expected.entry(*day).or_default() += 1;
            result.records.push(UsageRecord {
                session_key: SessionKey {
                    client: Client::Gjc,
                    id: SessionId("timezone".into()),
                },
                parent_session_key: None,
                message_id: None,
                source_path: "timezone-fixture".into(),
                source_line: None,
                started_at: Some(time.parse().unwrap()),
                session_name: None,
                workspace: None,
                model: "timezone-model".into(),
                reasoning_effort: None,
                tokens: TokenStats {
                    cache_input_inconsistent: false,
                    total_tokens: 10,
                    input_total: 8,
                    input_uncached: 4,
                    cache_read: 3,
                    cache_write: 1,
                    output_total: 2,
                    reasoning_known: 1,
                    reasoning_has_unknown: false,
                },
            });
        }
        let snapshot = aggregate(vec![result]).unwrap();
        let session = &snapshot.sessions[0];
        assert_eq!(session.daily.len(), expected.len(), "zone {zone}");
        for bucket in &session.daily {
            let count = expected.remove(&bucket.day.unwrap()).unwrap();
            assert_eq!(bucket.record_count, count);
            assert_eq!(
                bucket.tokens,
                TokenStats {
                    cache_input_inconsistent: false,
                    total_tokens: count * 10,
                    input_total: count * 8,
                    input_uncached: count * 4,
                    cache_read: count * 3,
                    cache_write: count,
                    output_total: count * 2,
                    reasoning_known: count,
                    reasoning_has_unknown: false
                }
            );
            assert_eq!(bucket.models[0].record_count, count);
        }
        assert!(expected.is_empty());
        assert_eq!(session.record_count, cases.len() as u64);
    }

    #[test]
    fn rollup_preserves_root_workspace_and_does_not_leak_child_workspace() {
        let mut child_record = fixture_record(Client::Gjc, "child", None, field_tokens(6, 5));
        child_record.workspace = Some("/work/child-leak".into());
        let mut child_meta = metadata(Client::Gjc, "child", &["root"], Some("Child"));
        child_meta.workspace = Some("/work/child-leak".into());

        // Case 1: root has no workspace, child has workspace -> root remains None.
        let mut no_root_ws = fixture(vec![child_record.clone()]);
        no_root_ws.session_metadata = vec![
            metadata(Client::Gjc, "root", &[], Some("Root")),
            child_meta.clone(),
        ];
        let snap1 = aggregate(vec![no_root_ws]).unwrap();
        assert_eq!(snap1.sessions.len(), 1);
        assert_eq!(snap1.sessions[0].key.id.0, "root");
        assert_eq!(snap1.sessions[0].workspace, None);

        // Case 2: root has workspace, child has different workspace -> root keeps its own workspace.
        let mut root_meta = metadata(Client::Gjc, "root", &[], Some("Root"));
        root_meta.workspace = Some("/work/root-dir".into());
        let mut with_root_ws = fixture(vec![child_record]);
        with_root_ws.session_metadata = vec![root_meta, child_meta];
        let snap2 = aggregate(vec![with_root_ws]).unwrap();
        assert_eq!(snap2.sessions.len(), 1);
        assert_eq!(snap2.sessions[0].key.id.0, "root");
        assert_eq!(
            snap2.sessions[0].workspace.as_deref(),
            Some("/work/root-dir")
        );
    }

    #[test]
    fn top_level_models_merge_across_sessions_and_efforts_ignoring_effort() {
        let mut r1 = fixture_record(
            Client::Gjc,
            "s1",
            None,
            TokenStats {
                cache_input_inconsistent: false,
                input_uncached: 50,
                input_total: 70,
                cache_read: 15,
                cache_write: 5,
                output_total: 30,
                reasoning_known: 10,
                reasoning_has_unknown: false,
                total_tokens: 100,
            },
        );
        r1.model = "gpt-5".into();
        r1.reasoning_effort = Some(ReasoningEffort::High);

        let mut r2 = fixture_record(
            Client::Gjc,
            "s1",
            None,
            TokenStats {
                cache_input_inconsistent: false,
                input_uncached: 20,
                input_total: 25,
                cache_read: 5,
                cache_write: 0,
                output_total: 15,
                reasoning_known: 0,
                reasoning_has_unknown: true,
                total_tokens: 40,
            },
        );
        r2.model = "gpt-5".into();
        r2.reasoning_effort = Some(ReasoningEffort::Low);

        let mut r_child = fixture_record(Client::Gjc, "s1-child", None, field_tokens(6, 10));
        r_child.model = "gpt-5".into();
        r_child.reasoning_effort = Some(ReasoningEffort::Medium);

        let mut r3 = fixture_record(Client::Codex, "s2", None, field_tokens(6, 60));
        r3.model = "gpt-5".into();
        r3.reasoning_effort = None;

        let mut r4 = fixture_record(Client::Codex, "s2", None, field_tokens(6, 50));
        r4.model = "claude-sonnet".into();
        r4.reasoning_effort = Some(ReasoningEffort::Medium);

        let mut gjc_res = fixture(vec![r1, r2, r_child]);
        gjc_res.session_metadata = vec![
            metadata(Client::Gjc, "s1", &[], Some("S1")),
            metadata(Client::Gjc, "s1-child", &["s1"], Some("S1 Child")),
        ];
        let codex_res = ParseResult {
            records: vec![r3, r4],
            ..ParseResult::empty(Client::Codex, "codex-fixture".into())
        };

        let snapshot = aggregate(vec![gjc_res, codex_res]).unwrap();
        assert_eq!(snapshot.models.len(), 2);

        let gpt5 = &snapshot.models[0];
        assert_eq!(gpt5.model, "gpt-5");
        assert_eq!(gpt5.record_count, 4);
        assert_eq!(gpt5.session_count, 2);
        assert_eq!(
            gpt5.tokens,
            TokenStats {
                cache_input_inconsistent: false,
                input_uncached: 70,
                input_total: 95,
                cache_read: 20,
                cache_write: 5,
                output_total: 45,
                reasoning_known: 10,
                reasoning_has_unknown: true,
                total_tokens: 210,
            }
        );

        let claude = &snapshot.models[1];
        assert_eq!(claude.model, "claude-sonnet");
        assert_eq!(claude.record_count, 1);
        assert_eq!(claude.session_count, 1);
        assert_eq!(claude.tokens.total_tokens, 50);

        let json_str = serde_json::to_string(&snapshot).unwrap();
        let totals_pos = json_str.find("\"totals\":").unwrap();
        let models_pos = json_str.find("\"models\":").unwrap();
        let sessions_pos = json_str.find("\"sessions\":").unwrap();
        assert!(totals_pos < models_pos && models_pos < sessions_pos);

        let json_val: serde_json::Value = serde_json::from_str(&json_str).unwrap();
        for model_entry in json_val["models"].as_array().unwrap() {
            assert!(model_entry.get("efforts").is_none());
        }
    }

    #[test]
    fn top_level_models_respect_time_filtering() {
        let t_old: DateTime<Utc> = "2026-03-01T12:00:00Z".parse().unwrap();
        let t_in: DateTime<Utc> = "2026-03-10T12:00:00Z".parse().unwrap();
        let t_after: DateTime<Utc> = "2026-03-20T12:00:00Z".parse().unwrap();

        let mut old_only = fixture_record(Client::Gjc, "s-old", Some(t_old), field_tokens(6, 500));
        old_only.model = "old-only-model".into();

        let mut in_window_1 = fixture_record(Client::Gjc, "s1", Some(t_in), field_tokens(6, 30));
        in_window_1.model = "shared-model".into();

        let mut out_window_2 =
            fixture_record(Client::Gjc, "s2", Some(t_after), field_tokens(6, 900));
        out_window_2.model = "shared-model".into();

        let mut missing_ts = fixture_record(Client::Gjc, "s3", None, field_tokens(6, 200));
        missing_ts.model = "missing-ts-model".into();

        let snapshot = aggregate_with_options(
            vec![fixture(vec![
                old_only,
                in_window_1,
                out_window_2,
                missing_ts,
            ])],
            &AggregateOptions {
                time_selection: TimeSelection {
                    since: Some(t_in),
                    until: Some(t_in + Duration::days(1)),
                },
                group_by: None,
            },
        )
        .unwrap();

        assert_eq!(snapshot.models.len(), 1);
        assert_eq!(snapshot.models[0].model, "shared-model");
        assert_eq!(snapshot.models[0].tokens.total_tokens, 30);
        assert_eq!(snapshot.models[0].record_count, 1);
        assert_eq!(snapshot.models[0].session_count, 1);
        assert_eq!(snapshot.totals.total_tokens, 30);
    }

    #[test]
    fn top_level_models_sort_deterministically_and_propagate_overflow() {
        let mut r_beta = fixture_record(Client::Gjc, "s1", None, field_tokens(6, 50));
        r_beta.model = "beta".into();
        let mut r_alpha = fixture_record(Client::Gjc, "s2", None, field_tokens(6, 50));
        r_alpha.model = "alpha".into();
        let mut r_zeta = fixture_record(Client::Gjc, "s3", None, field_tokens(6, 100));
        r_zeta.model = "zeta".into();

        let snapshot = aggregate(vec![fixture(vec![r_beta, r_alpha, r_zeta])]).unwrap();
        let names: Vec<&str> = snapshot.models.iter().map(|m| m.model.as_str()).collect();
        assert_eq!(names, vec!["zeta", "alpha", "beta"]);

        // Overflow propagated through aggregate
        let mut o1 = fixture_record(Client::Gjc, "o1", None, field_tokens(6, u64::MAX));
        o1.model = "same".into();
        let mut o2 = fixture_record(Client::Gjc, "o2", None, field_tokens(6, 1));
        o2.model = "same".into();
        let err = aggregate(vec![fixture(vec![o1, o2])]).unwrap_err();
        assert!(format!("{err:#}").contains("total_tokens"));

        // Direct aggregate_models check for token overflow context and record count overflow
        let mk_session = |id: &str, total: u64, records: u64| SessionStats {
            key: SessionKey {
                client: Client::Gjc,
                id: SessionId(id.into()),
            },
            parent: None,
            name: None,
            workspace: None,
            started_at: None,
            last_used_at: None,
            tokens: field_tokens(6, total),
            models: vec![ModelStats {
                model: "same".into(),
                tokens: field_tokens(6, total),
                efforts: Vec::new(),
                record_count: records,
            }],
            record_count: records,
            daily: Vec::new(),
        };
        let token_err =
            aggregate_models(&[mk_session("a", u64::MAX, 1), mk_session("b", 1, 1)]).unwrap_err();
        assert_eq!(token_err.to_string(), "snapshot model totals");
        assert!(format!("{token_err:#}").contains("total_tokens"));

        let record_err =
            aggregate_models(&[mk_session("a", 1, u64::MAX), mk_session("b", 1, 1)]).unwrap_err();
        assert!(record_err.to_string().contains("snapshot model records"));
    }
}
