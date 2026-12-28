use super::scrollable_detail;
use crate::{
    aggregate::{EffortStats, ModelStats, SessionStats},
    domain::{ReasoningEffort, TokenStats},
    ui::{
        app::{App, DetailScope, PaneFocus, PeriodFilter, ViewTab},
        format,
        layout::LayoutMode,
        theme::Theme,
    },
};
use chrono::Local;
use ratatui::{
    Frame,
    layout::Rect,
    text::{Line, Span},
    widgets::{Block, Padding, Paragraph, Wrap},
};

pub fn render(frame: &mut Frame<'_>, area: Rect, app: &mut App, theme: &Theme, mode: LayoutMode) {
    let focused = app.focus == PaneFocus::Details;
    let inset = if area.width >= 44 { 2 } else { 1 };
    let top = u16::from(area.height >= 12);
    let viewport_height = usize::from(area.height.saturating_sub(top + 1));
    let block = Block::default()
        .style(theme.band())
        .padding(Padding::new(inset, inset, top, 1));
    let inner_width = block.inner(area).width;

    if app.snapshot.sessions.is_empty() {
        app.set_detail_metrics(0, viewport_height);
        let text = vec![
            Line::styled("No usage sessions found.", theme.title()),
            Line::raw(""),
            Line::styled(
                if app.is_claude_workspace() {
                    "Local store: Claude."
                } else {
                    "Local stores: Codex, GJC, OpenCode."
                },
                theme.muted_text(),
            ),
            Line::styled("Press r to refresh.", theme.muted_text()),
        ];
        frame.render_widget(Paragraph::new(text).block(block), area);
        return;
    }

    let Some(session_idx) = app.selected_index() else {
        app.set_detail_metrics(0, viewport_height);
        frame.render_widget(
            Paragraph::new(
                "No matching sessions. Press Esc to clear search or c/f to reset filters.",
            )
            .wrap(Wrap { trim: false })
            .block(block),
            area,
        );
        return;
    };
    let session = &app.snapshot.sessions[session_idx];
    let periods = if app.detail_scope == DetailScope::All {
        app.session_period_totals(session_idx)
    } else {
        None
    };
    let scoped_all =
        if app.detail_scope == DetailScope::All && app.period_filter != PeriodFilter::All {
            app.filtered_session_detail(session_idx)
        } else {
            None
        };
    let trend = if app.tab == ViewTab::Sessions {
        super::charts::daily_title(app, theme, |day| {
            session
                .daily
                .iter()
                .find(|b| b.day == Some(day))
                .map_or(0, |b| b.tokens.total_tokens)
        })
    } else {
        None
    };
    // Search narrows the roster, while usage remains relative to the overview.
    // On Dates the pinned trend can differ from the whole day's usage.
    let usage = if app.tab == ViewTab::Dates {
        app.selected_date_position()
            .and_then(|i| app.client_date_tokens(app.visible_dates[i]))
            .map_or(0, |tokens| tokens.total_tokens)
    } else {
        app.filtered_total_tokens()
    };
    let inspector = Inspector {
        theme,
        breakdown: app.breakdown,
        trend,
        usage,
        width: usize::from(inner_width),
    };
    let lines = match &scoped_all {
        Some((tokens, models, record_count)) => detail_lines_with_data(
            session,
            Some(app.period_filter.label().into_owned()),
            tokens,
            models.as_slice(),
            *record_count,
            periods,
            inspector,
        ),
        None => detail_lines(session, app.detail_scope, periods, inspector),
    };
    let paragraph = scrollable_detail(app, lines, inner_width, viewport_height);
    frame.render_widget(paragraph.block(block), area);
    let status = Rect::new(
        area.x + inset,
        area.bottom().saturating_sub(1),
        inner_width,
        1,
    );
    let title = if mode == LayoutMode::Narrow
        && let Some(pos) = app.selected_filtered_position()
    {
        format!("Inspect [{}/{}]", pos + 1, app.filtered_sessions.len())
    } else if focused {
        "› Inspect".into()
    } else {
        String::new()
    };
    frame.render_widget(
        Line::styled(
            title,
            if focused {
                theme.focused_title()
            } else {
                theme.muted_text()
            },
        ),
        status,
    );
    super::render_scroll_indicator(frame, status, app, theme);
}

struct Inspector<'a> {
    theme: &'a Theme,
    breakdown: bool,
    trend: Option<Line<'static>>,
    usage: u64,
    width: usize,
}

fn detail_lines(
    session: &SessionStats,
    scope: DetailScope,
    periods: Option<crate::ui::app::SessionPeriodTotals>,
    inspector: Inspector<'_>,
) -> Vec<Line<'static>> {
    let (tokens, models, record_count) = match scope {
        DetailScope::All => (
            &session.tokens,
            session.models.as_slice(),
            session.record_count,
        ),
        scope => {
            let day = match scope {
                DetailScope::Day(day) => Some(day),
                _ => None,
            };
            let Some(bucket) = session.daily.iter().find(|bucket| bucket.day == day) else {
                return vec![
                    Line::styled(scope.label(), inspector.theme.title()),
                    Line::raw("No usage records in this date range."),
                ];
            };
            (
                &bucket.tokens,
                bucket.models.as_slice(),
                bucket.record_count,
            )
        }
    };

    detail_lines_with_data(
        session,
        (scope != DetailScope::All).then(|| scope.label()),
        tokens,
        models,
        record_count,
        periods,
        inspector,
    )
}

fn detail_lines_with_data(
    session: &SessionStats,
    scope_label: Option<String>,
    tokens: &TokenStats,
    models: &[ModelStats],
    record_count: u64,
    periods: Option<crate::ui::app::SessionPeriodTotals>,
    inspector: Inspector<'_>,
) -> Vec<Line<'static>> {
    let Inspector {
        theme,
        breakdown,
        trend,
        usage,
        width,
    } = inspector;
    let mut lines = Vec::new();
    let total = format!("Total {}", tokens.total_tokens);
    let name = format::session_label_at_width(session, width.saturating_sub(total.len() + 2));
    let name_width = format::display_width(&name);
    lines.push(Line::from(vec![
        Span::styled(name, theme.title()),
        Span::styled(
            format::pad_left(&total, width.saturating_sub(name_width)),
            theme.selected_row(),
        ),
    ]));
    let suffix = if record_count == 1 { "" } else { "s" };
    let mut summary = Line::styled(
        session.key.client.to_string().to_uppercase(),
        theme.muted_text(),
    );
    if usage != 0 {
        summary.push_span(Span::styled(" · ", theme.muted_text()));
        summary.push_span(Span::styled(
            format!(
                "{} of usage",
                format::percentage(tokens.total_tokens, usage)
            ),
            theme.header(),
        ));
    }
    let records = format!("{record_count} record{suffix}");
    let separate_records = summary.width() + records.len() + 2 > width;
    if !separate_records {
        summary.push_span(Span::styled(
            format::pad_left(&records, width - summary.width()),
            theme.muted_text(),
        ));
    }
    lines.push(summary);
    if let Some(scope) = scope_label {
        lines.push(Line::styled(scope, theme.muted_text()));
    }
    if separate_records {
        lines.push(Line::styled(records, theme.muted_text()));
    }
    lines.push(Line::default());
    if breakdown {
        push_exact_components(&mut lines, tokens, theme);
        lines.push(Line::default());
    }
    if let [model] = models {
        let name = format::truncate_ellipsis(&model.model, width.saturating_sub(7));
        lines.push(Line::from(vec![
            Span::styled("Model", theme.muted_text()),
            Span::styled(
                format::pad_left(&name, width.saturating_sub(5)),
                theme.primary_text(),
            ),
        ]));
        if let [effort] = model.efforts.as_slice() {
            lines.push(effort_summary(effort, width, theme));
        }
    }
    if let Some(trend) = trend {
        let padding = width.saturating_sub(5 + trend.width());
        let mut daily = Line::styled("Daily", theme.muted_text());
        daily.push_span(" ".repeat(padding));
        daily.spans.extend(trend.spans);
        lines.push(daily);
    }
    if models.len() > 1 {
        let count = models.len().to_string();
        lines.push(Line::from(vec![
            Span::styled("Models", theme.muted_text()),
            Span::styled(
                format::pad_left(&count, width.saturating_sub(6)),
                theme.primary_text(),
            ),
        ]));
    }
    push_mix(&mut lines, tokens, width, theme);
    if tokens.cache_read <= tokens.input_total
        && let Some(hit) = format::cache_hit_rate(tokens.cache_read, tokens.input_total)
    {
        lines.push(Line::from(vec![
            Span::styled("Cache hit", theme.muted_text()),
            Span::styled(
                format::pad_left(&hit, width.saturating_sub(9)),
                theme.header(),
            ),
        ]));
    }
    if models.len() > 1 || breakdown {
        lines.push(Line::default());
        for (idx, model) in models.iter().enumerate() {
            if idx > 0 && breakdown {
                lines.push(Line::raw(""));
            }
            push_model(
                &mut lines,
                model,
                tokens.total_tokens,
                theme,
                breakdown,
                width,
            );
        }
    } else if let [model] = models
        && model.efforts.len() > 1
    {
        for effort in &model.efforts {
            push_effort(
                &mut lines,
                &effort.effort,
                &effort.tokens,
                model.tokens.total_tokens,
                theme,
                false,
                width,
            );
        }
    }
    if models.is_empty() {
        lines.push(Line::styled(
            "No model usage records in this session.",
            theme.muted_text(),
        ));
    }
    lines.push(Line::styled("─".repeat(width), theme.border()));
    let workspace = session.workspace.as_deref().map(format::single_line);
    if let Some(workspace) = &workspace {
        lines.push(Line::styled(
            format::truncate_ellipsis(
                &format!("Workspace {}", format::shorten_home(workspace)),
                width,
            ),
            theme.muted_text(),
        ));
    }
    if let Some(p) = periods {
        let mut period_text = format!(
            "today {} · 7d {} · 30d {}",
            format::token_count(p.today),
            format::token_count(p.seven_days),
            format::token_count(p.thirty_days),
        );
        if let Some((days, custom_total)) = p.custom
            && !matches!(days, 1 | 7 | 30)
        {
            period_text.push_str(&format!(" · {days}d {}", format::token_count(custom_total)));
        }
        period_text.push_str(&format!(" · all {}", format::token_count(p.all)));
        lines.push(Line::from(vec![
            Span::styled("Periods  ", theme.muted_text()),
            Span::styled(period_text, theme.primary_text()),
        ]));
    }

    if let Some(last) = session.last_used_at {
        lines.push(Line::styled(
            format!(
                "Last used {}",
                last.with_timezone(&Local).format("%Y-%m-%d %H:%M")
            ),
            theme.muted_text(),
        ));
    }
    if let Some(started) = session.started_at {
        lines.push(Line::styled(
            format!(
                "Started {}",
                started.with_timezone(&Local).format("%Y-%m-%d %H:%M")
            ),
            theme.muted_text(),
        ));
    }
    let full_name = format::session_label(session);
    if name_width < format::display_width(&full_name) {
        lines.push(Line::styled(full_name, theme.primary_text()));
    }
    if let Some(workspace) = &workspace
        && format::display_width(&format::shorten_home(workspace)) + 10 > width
    {
        lines.push(Line::styled(workspace.clone(), theme.muted_text()));
    }
    lines.push(Line::styled(
        format!("ID {}", format::single_line(&session.key.id.0)),
        theme.muted_text(),
    ));
    lines
}

fn push_mix(lines: &mut Vec<Line<'static>>, tokens: &TokenStats, width: usize, theme: &Theme) {
    let total = tokens.total_tokens;
    // Cache reads are part of input, reasoning is part of output. Writes can
    // already be included in input depending on the source.
    if total == 0
        || tokens.cache_read > tokens.input_total
        || tokens.input_total.checked_add(tokens.output_total) != Some(total)
    {
        lines.push(Line::styled("Token mix unavailable", theme.muted_text()));
        return;
    }
    let parts = [
        ("Cache read", tokens.cache_read),
        ("New input", tokens.input_total - tokens.cache_read),
        ("Output", tokens.output_total),
    ];
    lines.push(super::charts::share_strip(
        parts.iter().map(|p| p.1),
        total,
        width,
        theme,
    ));
    for (index, (label, count)) in parts.into_iter().enumerate() {
        let value = format::token_count(count);
        let pct = format!("{:>7}", format::percentage(count, total));
        lines.push(Line::from(vec![
            Span::styled(
                if theme.monochrome {
                    format!("{} ", theme.series_mark(index))
                } else {
                    "▪ ".to_owned()
                },
                theme.series(index),
            ),
            Span::styled(label, theme.muted_text()),
            Span::styled(
                format::pad_left(&value, width.saturating_sub(label.len() + 2 + pct.len())),
                theme.primary_text(),
            ),
            Span::styled(pct, theme.muted_text()),
        ]));
    }
}

fn effort_summary(effort: &EffortStats, width: usize, theme: &Theme) -> Line<'static> {
    let label = format!("Effort {}", effort_label(&effort.effort));
    let reason = format!("reasoning {}", reasoning(&effort.tokens));
    let label = format::truncate_ellipsis(&label, width.saturating_sub(reason.len() + 2));
    let remaining = width.saturating_sub(format::display_width(&label));
    Line::from(vec![
        Span::styled(label, theme.muted_text()),
        Span::styled(format::pad_left(&reason, remaining), theme.muted_text()),
    ])
}

fn push_model(
    lines: &mut Vec<Line<'static>>,
    model: &ModelStats,
    session_total: u64,
    theme: &Theme,
    breakdown: bool,
    width: usize,
) {
    let pct = format!(
        "{:>7}",
        format::percentage(model.tokens.total_tokens, session_total)
    );
    let total = format::token_count(model.tokens.total_tokens);
    let left_width = width.saturating_sub(total.len() + pct.len() + 2).max(1);
    let name = format::truncate_ellipsis(&model.model, left_width);
    let remaining = width.saturating_sub(format::display_width(&name) + pct.len());
    lines.push(Line::from(vec![
        Span::styled(name, theme.model_name()),
        Span::styled(format::pad_left(&total, remaining), theme.primary_text()),
        Span::styled(pct, theme.muted_text()),
    ]));
    if !breakdown && let [effort] = model.efforts.as_slice() {
        lines.push(effort_summary(effort, width, theme));
        return;
    }
    if breakdown && format::display_width(&model.model) > left_width {
        lines.push(Line::styled(model.model.clone(), theme.muted_text()));
    }
    let fits_columns = |effort: &EffortStats| {
        let t = &effort.tokens;
        format::token_count(t.total_tokens).len() < 8
            && [t.input_total, t.cache_read, t.cache_write, t.output_total]
                .into_iter()
                .all(|value| format::token_count(value).len() < 9)
            && reasoning(t).len() < 11
    };
    if breakdown && width >= 72 && model.efforts.iter().all(fits_columns) {
        lines.push(Line::styled(
            "  EFFORT        TOTAL    INPUT  CACHE-R  CACHE-W   OUTPUT  REASONING",
            theme.muted_text(),
        ));
        for effort in &model.efforts {
            let label = effort_label(&effort.effort);
            lines.push(Line::from(vec![
                Span::raw("  "),
                Span::styled(
                    format!("{:<10}", format::truncate_ellipsis(&label, 10)),
                    theme.primary_text(),
                ),
                Span::styled(
                    format!("{:>8}", format::token_count(effort.tokens.total_tokens)),
                    theme.number(),
                ),
                Span::styled(
                    format!("{:>9}", format::token_count(effort.tokens.input_total)),
                    theme.primary_text(),
                ),
                Span::styled(
                    format!("{:>9}", format::token_count(effort.tokens.cache_read)),
                    theme.primary_text(),
                ),
                Span::styled(
                    format!("{:>9}", format::token_count(effort.tokens.cache_write)),
                    theme.primary_text(),
                ),
                Span::styled(
                    format!("{:>9}", format::token_count(effort.tokens.output_total)),
                    theme.primary_text(),
                ),
                Span::styled(
                    format!("{:>11}", reasoning(&effort.tokens)),
                    theme.reasoning(),
                ),
            ]));
        }
    } else {
        for effort in &model.efforts {
            push_effort(
                lines,
                &effort.effort,
                &effort.tokens,
                model.tokens.total_tokens,
                theme,
                breakdown,
                width,
            );
        }
    }
    if breakdown {
        lines.push(Line::styled(
            format!("  Model exact total {}", model.tokens.total_tokens),
            theme.number(),
        ));
        push_exact_components(lines, &model.tokens, theme);
        for effort in &model.efforts {
            lines.push(Line::styled(
                format!(
                    "  Effort {} exact total {}",
                    effort_label(&effort.effort),
                    effort.tokens.total_tokens
                ),
                theme.number(),
            ));
            push_exact_components(lines, &effort.tokens, theme);
        }
    }
}

fn push_exact_components(lines: &mut Vec<Line<'static>>, tokens: &TokenStats, theme: &Theme) {
    for (indent, label, value, style) in [
        ("  ", "INPUT", tokens.input_total, theme.primary_text()),
        (
            "    ",
            "Uncached",
            tokens.input_uncached,
            theme.muted_text(),
        ),
        ("    ", "Cache read", tokens.cache_read, theme.muted_text()),
        (
            "    ",
            "Cache write",
            tokens.cache_write,
            theme.muted_text(),
        ),
        ("  ", "OUTPUT", tokens.output_total, theme.primary_text()),
    ] {
        lines.push(Line::styled(format!("{indent}{label} {value}"), style));
    }
    lines.push(Line::styled(
        format!(
            "  REASONING {}{}",
            tokens.reasoning_known,
            if tokens.reasoning_has_unknown {
                "+ (some unknown)"
            } else {
                ""
            }
        ),
        theme.reasoning(),
    ));
}

fn push_effort(
    lines: &mut Vec<Line<'static>>,
    effort: &Option<ReasoningEffort>,
    tokens: &TokenStats,
    model_total: u64,
    theme: &Theme,
    breakdown: bool,
    width: usize,
) {
    let label = effort_label(effort);
    let total = format::token_count(tokens.total_tokens);
    let pct = format::percentage(tokens.total_tokens, model_total);
    let reason = format!("  reasoning {}", reasoning(tokens));
    let values = format!("{total:>6} {pct:>5}");
    let left = width.saturating_sub(reason.len() + values.len() + 2).max(6);
    let label = format::truncate_ellipsis(&label, left.saturating_sub(1));
    let gap = left.saturating_sub(format::display_width(&label));
    lines.push(Line::from(vec![
        Span::raw("  "),
        Span::styled(label, theme.muted_text()),
        Span::raw(" ".repeat(gap)),
        Span::styled(values, theme.primary_text()),
        Span::styled(reason, theme.muted_text()),
    ]));
    if breakdown {
        let meta = format!(
            "    in {} · cache-r {} · cache-w {} · out {}",
            format::token_count(tokens.input_total),
            format::token_count(tokens.cache_read),
            format::token_count(tokens.cache_write),
            format::token_count(tokens.output_total)
        );
        lines.push(Line::styled(
            format::truncate_ellipsis(&meta, width),
            theme.muted_text(),
        ));
    }
}

fn effort_label(effort: &Option<ReasoningEffort>) -> String {
    effort
        .as_ref()
        .map(|e| e.label())
        .unwrap_or_else(|| "none".into())
}

fn reasoning(tokens: &TokenStats) -> String {
    format::reasoning(tokens.reasoning_known, tokens.reasoning_has_unknown)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_panes_fall_back_to_labeled_values_when_numbers_outgrow_columns() {
        let tokens = TokenStats {
            total_tokens: u64::MAX,
            input_total: 1 << 63,
            output_total: u64::MAX >> 1,
            reasoning_known: 1 << 62,
            ..Default::default()
        };
        let model = ModelStats {
            model: "large".into(),
            tokens: tokens.clone(),
            record_count: 1,
            efforts: vec![EffortStats {
                effort: None,
                tokens,
                record_count: 1,
            }],
        };
        let mut lines = Vec::new();
        push_model(&mut lines, &model, u64::MAX, &Theme::default(), true, 76);
        assert!(
            lines[1]
                .to_string()
                .contains("100%  reasoning 4611686018.43B")
        );
        assert!(lines[2].to_string().contains("in 9223372036.85B"));
    }

    #[test]
    fn mix_uses_distinct_buckets_and_exact_bar_width() {
        let tokens = TokenStats {
            total_tokens: 1000,
            input_total: 800,
            input_uncached: 100,
            cache_read: 500,
            cache_write: 200,
            output_total: 200,
            reasoning_known: 150,
            reasoning_has_unknown: true,
        };
        let mut lines = Vec::new();
        let theme = Theme::default();
        push_mix(&mut lines, &tokens, 37, &theme);
        assert_eq!(lines.len(), 4);
        for line in &lines {
            assert_eq!(line.width(), 37);
        }
        for (i, (size, value)) in [(19, "50%"), (11, "30%"), (7, "20%")]
            .into_iter()
            .enumerate()
        {
            assert_eq!(lines[0].spans[i].width(), size);
            assert_eq!(lines[0].spans[i].style, theme.series(i));
            assert_eq!(lines[i + 1].spans[0].style, theme.series(i));
            assert!(lines[i + 1].to_string().ends_with(value));
        }
    }

    #[test]
    fn mix_hides_unknown_or_inconsistent_proportions_without_overflow() {
        for (total, input, read, out) in [
            (0, 0, 0, 0),
            (1, 0, 0, 0),
            (5, 4, 5, 1),
            (u64::MAX, u64::MAX, 0, 1),
        ] {
            let mut lines = Vec::new();
            push_mix(
                &mut lines,
                &TokenStats {
                    total_tokens: total,
                    input_total: input,
                    cache_read: read,
                    output_total: out,
                    ..Default::default()
                },
                40,
                &Theme::default(),
            );
            assert_eq!(lines.len(), 1);
            assert!(lines[0].to_string().contains("unavailable"));
        }
    }

    #[test]
    fn partial_reasoning_has_marker() {
        let tokens = TokenStats {
            reasoning_known: 91_000,
            reasoning_has_unknown: true,
            ..Default::default()
        };
        assert_eq!(reasoning(&tokens), "91K+");
    }

    #[test]
    fn unknown_effort_renders_as_none() {
        assert_eq!(effort_label(&None), "none");
    }

    #[test]
    fn detail_contains_model_and_effort_without_plain_formatter() {
        let session = SessionStats {
            key: crate::domain::SessionKey {
                client: crate::domain::Client::Gjc,
                id: crate::domain::SessionId("s".into()),
            },
            parent: None,
            name: Some("session".into()),
            workspace: None,
            started_at: None,
            last_used_at: None,
            tokens: TokenStats {
                total_tokens: 100,
                ..Default::default()
            },
            models: vec![ModelStats {
                model: "gpt".into(),
                tokens: TokenStats {
                    total_tokens: 100,
                    ..Default::default()
                },
                record_count: 1,
                efforts: vec![EffortStats {
                    effort: Some(ReasoningEffort::Custom("xhigh".into())),
                    tokens: TokenStats {
                        total_tokens: 100,
                        reasoning_known: 25,
                        ..Default::default()
                    },
                    record_count: 1,
                }],
            }],
            record_count: 1,
            daily: vec![],
        };
        let lines = detail_lines(
            &session,
            DetailScope::All,
            None,
            Inspector {
                theme: &Theme::default(),
                breakdown: false,
                trend: None,
                width: 80,
                usage: 400,
            },
        );
        let text = lines
            .iter()
            .map(|l| l.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("gpt"));
        assert!(text.contains("xhigh"));
        assert!(text.contains("reasoning"));
        assert!(text.contains("1 record"));
        assert!(text.contains("GJC · 25% of usage"));
        assert!(text.contains("ID s"));
    }

    #[test]
    fn daily_detail_uses_scoped_models_denominators_and_breakdown() {
        let snapshot = crate::ui::app::daily_test_snapshot([true; 3]);
        let session = &snapshot.sessions[0];
        let day = session.daily[0].day.unwrap();
        let text = |scope, breakdown, width| {
            detail_lines(
                session,
                scope,
                None,
                Inspector {
                    theme: &Theme::default(),
                    breakdown,
                    trend: None,
                    width,
                    usage: match scope {
                        DetailScope::All => session.tokens.total_tokens,
                        DetailScope::Day(_) => 300,
                        DetailScope::Undated => 700,
                    },
                },
            )
            .iter()
            .map(|l| l.to_string())
            .collect::<Vec<_>>()
            .join("\n")
        };
        let all = text(DetailScope::All, false, 100);
        assert!(all.contains("day-old") && all.contains("day-new") && all.contains("day-unknown"));
        assert!(all.contains("27%"));
        assert!(all.contains("3 records"));
        assert!(all.contains("Cache hit"));
        let selected = text(DetailScope::Day(day), true, 100);
        assert!(
            selected.contains("Local") && selected.contains("day-new") && selected.contains("300")
        );
        assert!(
            selected.contains("100%") && selected.contains("INPUT") && selected.contains("20+")
        );
        assert!(
            !selected.contains("day-old")
                && !selected.contains("day-unknown")
                && !selected.contains("27%")
        );
        let undated = text(DetailScope::Undated, true, 38);
        assert!(
            undated.contains("Unknown date")
                && undated.contains("day-unknown")
                && undated.contains("0+")
        );
        assert!(!undated.contains("day-new") && !undated.contains("day-old"));
        let missing = text(
            DetailScope::Day(day + chrono::Duration::days(10)),
            false,
            100,
        );
        assert!(missing.contains("No usage records"));
        assert!(!missing.contains("day-new"));
    }

    #[test]
    fn usage_share_tracks_the_selected_day_and_client_scope() {
        use ratatui::{Terminal, backend::TestBackend};
        let mut snapshot = crate::ui::app::daily_test_snapshot([true; 3]);
        // Simulate other clients in the day aggregate, leaving the session intact.
        snapshot.dates[0].tokens.total_tokens = 1200;
        let mut app = App::new(snapshot);
        let mut terminal = Terminal::new(TestBackend::new(40, 12)).unwrap();
        let mut summary = |app: &mut App| {
            terminal
                .draw(|frame| {
                    render(
                        frame,
                        frame.area(),
                        app,
                        &Theme::default(),
                        LayoutMode::Narrow,
                    );
                })
                .unwrap();
            terminal
                .backend()
                .buffer()
                .content()
                .iter()
                .map(|cell| cell.symbol())
                .collect::<String>()
        };
        assert!(summary(&mut app).contains("100% of usage"));
        app.switch_tab(ViewTab::Dates);
        assert!(summary(&mut app).contains("25% of usage"));
        app.client_filter = crate::ui::app::ClientScope::Gjc;
        assert!(summary(&mut app).contains("100% of usage"));
    }

    #[test]
    fn narrow_inspector_wraps_full_id_at_end_of_scrollable_metadata() {
        use ratatui::{Terminal, backend::TestBackend};
        let mut snapshot = crate::ui::app::daily_test_snapshot([true; 3]);
        let uuid = "01234567-abcd-4987-ba98-0123456789ab";
        snapshot.sessions[0].key.id.0 = uuid.into();
        let mut app = App::new(snapshot);
        app.detail_scroll = usize::MAX;
        let mut terminal = Terminal::new(TestBackend::new(30, 10)).unwrap();
        terminal
            .draw(|frame| {
                render(
                    frame,
                    frame.area(),
                    &mut app,
                    &Theme::default(),
                    LayoutMode::Medium,
                )
            })
            .unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert!(
            text.replace(' ', "").contains(&format!("ID{uuid}")),
            "{text}"
        );
    }

    #[test]
    fn narrow_title_shows_position_and_scroll_indicator_appears_when_overflowing() {
        use ratatui::{Terminal, backend::TestBackend};

        let mut app = App::new(crate::ui::app::daily_test_snapshot([true; 3]));
        app.breakdown = true;
        let mut terminal = Terminal::new(TestBackend::new(44, 10)).unwrap();
        terminal
            .draw(|frame| {
                render(
                    frame,
                    frame.area(),
                    &mut app,
                    &Theme::default(),
                    LayoutMode::Narrow,
                )
            })
            .unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(text.contains("[1/1]"), "missing narrow position: {text}");
        assert!(text.contains("L1-"), "missing scroll indicator: {text}");
    }
}
