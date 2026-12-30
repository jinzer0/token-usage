// Derived from junhoyeo/tokscale, crates/tokscale-core/src/aggregator.rs,
// originally pinned at d4d1c751856e25913bce97bfbd7b254308863239.
// Follow-up review at c9a2fe2c18da4ca380149ae19d67a7f08d594fb6:
// share repeated model names within a scan and validate cache inputs before folding.
// Adapted symbols: aggregate_by_session entry-fold, DailyFold::{add, finish},
// DayAccumulator::{add_message, merge, into_contribution}, and SessionAccumulator
// first/last-seen tracking. Sequential BTreeMap folds replace rayon reductions;
// UsageRecord, typed model/effort keys, local Option dates and precise timestamps
// replace UnifiedMessage/string identities/sentinels. Checked u64 explicit totals
// replace signed saturation. Cost/provider/canonicalization/intensity are omitted.
// Day merges build session totals on the real execution path. Global dates hold
// only totals and references, not another copy of model/effort details.
//
// MIT License
//
// Copyright (c) 2025 Junho Yeo
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in all
// copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.

use super::{EffortStats, ModelStats, SessionDayStats, SessionStats, checked_count, effort_label};
use crate::domain::{ReasoningEffort, SessionKey, TokenStats, UsageRecord};
use crate::scan::SessionMetadata;
use anyhow::{Context, Result};
use chrono::{DateTime, Local, NaiveDate, Utc};
use std::{
    collections::{BTreeMap, HashSet},
    rc::Rc,
};

/// Scan-local, exact UTF-8 keys. No global cache or change to serialized names.
#[derive(Default)]
pub(super) struct ModelNames(HashSet<Rc<str>>);

impl ModelNames {
    fn intern(&mut self, model: &str) -> Rc<str> {
        if let Some(name) = self.0.get(model) {
            return Rc::clone(name);
        }
        let name: Rc<str> = Rc::from(model);
        self.0.insert(Rc::clone(&name));
        name
    }
}

#[derive(Default)]
struct DayAccumulator {
    tokens: TokenStats,
    record_count: u64,
    contributions: BTreeMap<(Rc<str>, Option<ReasoningEffort>), (TokenStats, u64)>,
}

impl DayAccumulator {
    fn add_message(&mut self, record: &UsageRecord, names: &mut ModelNames) -> Result<()> {
        self.tokens.checked_add_assign(&record.tokens)?;
        checked_count(&mut self.record_count, 1, "day records")?;
        let (tokens, count) = self
            .contributions
            .entry((names.intern(&record.model), record.reasoning_effort.clone()))
            .or_default();
        tokens.checked_add_assign(&record.tokens)?;
        checked_count(count, 1, "model/effort records")
    }

    fn merge(&mut self, other: &Self) -> Result<()> {
        self.tokens.checked_add_assign(&other.tokens)?;
        checked_count(&mut self.record_count, other.record_count, "merged records")?;
        for (key, (tokens, count)) in &other.contributions {
            let entry = self.contributions.entry(key.clone()).or_default();
            entry.0.checked_add_assign(tokens)?;
            checked_count(&mut entry.1, *count, "merged model/effort records")?;
        }
        Ok(())
    }

    fn into_contribution(self, day: Option<NaiveDate>) -> Result<SessionDayStats> {
        let mut models: Vec<ModelStats> = Vec::new();
        for ((model, effort), (tokens, record_count)) in self.contributions {
            // The key sorts by model first, so its effort buckets are adjacent.
            if models
                .last()
                .is_none_or(|last| last.model != model.as_ref())
            {
                models.push(ModelStats {
                    model: model.to_string(),
                    tokens: TokenStats::default(),
                    efforts: Vec::new(),
                    record_count: 0,
                });
            }
            let entry = models.last_mut().expect("model bucket just created");
            entry.tokens.checked_add_assign(&tokens)?;
            checked_count(&mut entry.record_count, record_count, "model records")?;
            entry.efforts.push(EffortStats {
                effort,
                tokens,
                record_count,
            });
        }
        for model in &mut models {
            model.efforts.sort_by(|a, b| {
                b.tokens
                    .total_tokens
                    .cmp(&a.tokens.total_tokens)
                    .then_with(|| effort_label(&a.effort).cmp(&effort_label(&b.effort)))
            });
        }
        models.sort_by(|a, b| {
            b.tokens
                .total_tokens
                .cmp(&a.tokens.total_tokens)
                .then_with(|| a.model.cmp(&b.model))
        });
        Ok(SessionDayStats {
            day,
            tokens: self.tokens,
            models,
            record_count: self.record_count,
        })
    }
}

#[derive(Default)]
struct DailyFold {
    days: BTreeMap<Option<NaiveDate>, DayAccumulator>,
}

impl DailyFold {
    fn add(&mut self, record: &UsageRecord, names: &mut ModelNames) -> Result<()> {
        let day = record
            .started_at
            .map(|at| at.with_timezone(&Local).date_naive());
        self.days.entry(day).or_default().add_message(record, names)
    }

    fn finish(self) -> Result<(SessionDayStats, Vec<SessionDayStats>)> {
        let mut all = DayAccumulator::default();
        let mut contributions = Vec::with_capacity(self.days.len());
        for (day, accumulator) in self.days.into_iter().rev() {
            all.merge(&accumulator)?;
            contributions.push(accumulator.into_contribution(day)?);
        }
        Ok((all.into_contribution(None)?, contributions))
    }
}

#[derive(Default)]
pub(super) struct SessionAccumulator {
    days: DailyFold,
    rooted: bool,
    parent: Option<SessionKey>,
    name: Option<String>,
    workspace: Option<String>,
    first_seen: Option<DateTime<Utc>>,
    last_seen: Option<DateTime<Utc>>,
}

impl SessionAccumulator {
    pub(super) fn new(root: Option<&SessionMetadata>) -> Self {
        Self {
            rooted: root.is_some(),
            name: root.and_then(|m| m.name.clone()),
            workspace: root.and_then(|m| m.workspace.clone()),
            ..Self::default()
        }
    }

    // Called before time selection: recency includes excluded usage records.
    pub(super) fn observe_timestamp(&mut self, at: Option<DateTime<Utc>>) {
        if let Some(at) = at {
            self.last_seen = Some(self.last_seen.map_or(at, |last| last.max(at)));
        }
    }

    pub(super) fn add_message(
        &mut self,
        record: &UsageRecord,
        names: &mut ModelNames,
    ) -> Result<()> {
        self.days.add(record, names)?;
        // Never fill absent root metadata with a child's title or workspace.
        if !self.rooted {
            self.parent = self
                .parent
                .take()
                .or_else(|| record.parent_session_key.clone());
            self.name = self.name.take().or_else(|| record.session_name.clone());
            self.workspace = self.workspace.take().or_else(|| record.workspace.clone());
        }
        if let Some(at) = record.started_at {
            self.first_seen = Some(self.first_seen.map_or(at, |first| first.min(at)));
        }
        Ok(())
    }

    pub(super) fn finish(self, key: SessionKey) -> Result<Option<SessionStats>> {
        if self.days.days.is_empty() {
            return Ok(None);
        }
        let (all, daily) = self
            .days
            .finish()
            .with_context(|| format!("session {}", key.qualified()))?;
        Ok(Some(SessionStats {
            key,
            parent: self.parent,
            name: self.name,
            workspace: self.workspace,
            started_at: self.first_seen,
            last_used_at: self.last_seen,
            tokens: all.tokens,
            models: all.models,
            record_count: all.record_count,
            daily,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{Client, SessionId};

    fn record(total: u64, model: &str, unknown: bool) -> UsageRecord {
        UsageRecord {
            session_key: SessionKey {
                client: Client::Gjc,
                id: SessionId("s".into()),
            },
            parent_session_key: None,
            message_id: None,
            source_path: "fixture".into(),
            source_line: None,
            started_at: None,
            session_name: None,
            workspace: None,
            model: model.into(),
            reasoning_effort: Some(ReasoningEffort::Custom("exact".into())),
            tokens: TokenStats {
                total_tokens: total,
                reasoning_has_unknown: unknown,
                ..Default::default()
            },
        }
    }

    #[test]
    fn partition_merge_matches_direct_fold_without_normalizing_models_or_totals() {
        let records = [
            record(7, "Model", false),
            record(11, "model", true),
            record(0, "Model", false),
        ];
        let mut direct = DayAccumulator::default();
        let mut names = ModelNames::default();
        let mut left = DayAccumulator::default();
        let mut right = DayAccumulator::default();
        for record in &records {
            direct.add_message(record, &mut names).unwrap();
        }
        left.add_message(&records[0], &mut names).unwrap();
        for record in &records[1..] {
            right.add_message(record, &mut names).unwrap();
        }
        left.merge(&right).unwrap();
        assert_eq!(left.tokens, direct.tokens);
        assert_eq!(left.contributions, direct.contributions);
        assert_eq!(left.record_count, 3);
        let finished = left.into_contribution(None).unwrap();
        assert_eq!(finished.tokens.total_tokens, 18);
        assert_eq!(finished.tokens.input_total, 0);
        assert!(finished.tokens.reasoning_has_unknown);
        assert_eq!(finished.models.len(), 2);
    }

    #[test]
    fn repeated_model_names_share_storage_without_changing_case_or_effort() {
        let mut names = ModelNames::default();
        let mut first = DayAccumulator::default();
        let mut second = DayAccumulator::default();
        first
            .add_message(&record(1, "Model", false), &mut names)
            .unwrap();
        let mut other = record(4, "Model", false);
        other.reasoning_effort = Some(ReasoningEffort::Low);
        second.add_message(&other, &mut names).unwrap();
        let a = &first.contributions.keys().next().unwrap().0;
        let b = &second.contributions.keys().next().unwrap().0;
        assert!(Rc::ptr_eq(a, b));
        second
            .add_message(&record(7, "model", false), &mut names)
            .unwrap();
        assert_eq!(names.0.len(), 2);
        drop(names);
        first.merge(&second).unwrap();
        let result = first.into_contribution(None).unwrap();
        assert_eq!(result.models[0].model, "model");
        assert_eq!(result.models[1].model, "Model");
        assert_eq!(result.models[1].tokens.total_tokens, 5);
        assert_eq!(result.models[1].efforts.len(), 2);
        assert_eq!(
            result.models[1].efforts[0].effort,
            Some(ReasoningEffort::Low)
        );
    }

    #[test]
    fn merge_rejects_overflow() {
        let mut names = ModelNames::default();
        let mut left = DayAccumulator::default();
        let mut right = DayAccumulator::default();
        left.add_message(&record(u64::MAX, "m", false), &mut names)
            .unwrap();
        right
            .add_message(&record(1, "m", false), &mut names)
            .unwrap();
        assert!(left.merge(&right).is_err());
    }
}
