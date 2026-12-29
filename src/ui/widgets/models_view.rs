mod adaptive;
use super::{charts, scrollable_detail, table, treemap};
use crate::{
    aggregate::EffortStats,
    domain::Client,
    ui::{
        app::{App, DailyTrendPoint, ModelAggregateRow, ModelSort, PaneFocus, PeriodFilter},
        format,
        layout::AppLayout,
        theme::Theme,
    },
};
use chrono::{Days, NaiveDate};
use ratatui::{
    Frame,
    layout::{Margin, Rect},
    text::{Line, Span},
    widgets::{Block, List, ListItem, Paragraph, Wrap},
};
use std::collections::HashMap;

pub fn render(frame: &mut Frame<'_>, layout: AppLayout, app: &mut App, theme: &Theme) {
    // Search narrows the ranking and trend. Shares still use the entire client/period scope.
    let total = app.filtered_total_tokens();
    if let Some(chart_area) = layout.chart {
        if layout.adaptive_models {
            adaptive::trend(frame, chart_area, app, theme);
        } else if app.treemap {
            render_overview(frame, chart_area, app, theme, total);
        } else {
            let (history, map) = treemap::chart_split(chart_area);
            render_overview(frame, history, app, theme, total);
            treemap::render(frame, map, app, theme, false);
        }
    }
    if let Some(models_area) = layout.models {
        if app.treemap {
            treemap::render_expanded(frame, models_area, app, theme);
        } else {
            render_models_list(
                frame,
                models_area,
                app,
                theme,
                total,
                layout.adaptive_models,
            );
        }
    }
    render_model_detail(
        frame,
        layout.detail,
        app,
        theme,
        total,
        layout.adaptive_models,
    );
}

fn share_strip(
    rows: &[ModelAggregateRow],
    total: u64,
    width: usize,
    theme: &Theme,
) -> Line<'static> {
    charts::share_strip(
        rows.iter().map(|row| row.tokens.total_tokens),
        total,
        width,
        theme,
    )
}

fn scope(app: &App) -> String {
    let client = if app.is_claude_workspace() {
        "Claude"
    } else {
        app.client_filter.label()
    };
    match (client, app.period_filter) {
        ("All", PeriodFilter::All) => "All clients".to_owned(),
        ("All", period) => period.label().into_owned(),
        (_, PeriodFilter::All) => client.to_owned(),
        (_, period) => format!("{client} · {}", period.label()),
    }
}

fn render_overview(frame: &mut Frame<'_>, area: Rect, app: &App, theme: &Theme, total: u64) {
    let area = area.inner(Margin::new(2, 0));
    let width = area.width as usize;
    let scope = scope(app);
    let heading = Line::from(vec![
        Span::styled("MODEL SHARE", theme.title()),
        Span::styled(format!("  /  {scope}"), theme.muted_text()),
    ]);
    let mut legend = Line::default();
    let remaining = width.saturating_sub(heading.width() + 3);
    for (index, row) in app.model_rows.iter().take(3).enumerate() {
        let label = format!(
            "  {} {}",
            theme.series_mark(index),
            format::truncate_ellipsis(&row.model, 19)
        );
        if legend.width() + format::display_width(&label) > remaining {
            break;
        }
        legend.push_span(Span::styled(label, theme.series(index)));
    }
    let mut rows = area.rows();
    let Some(first) = rows.next() else { return };
    frame.render_widget(heading, first);
    frame.render_widget(legend.right_aligned(), first);
    let Some(second) = rows.next() else { return };
    frame.render_widget(share_strip(&app.model_rows, total, width, theme), second);
    if area.height >= 6 {
        rows.next();
    }
    let Some(header) = rows.next() else { return };
    let mut spans = vec![Span::styled("Daily Trend", theme.title())];
    let Some(peak) = app.trend_points.iter().max_by_key(|p| (p.tokens, p.day)) else {
        spans.push(Span::styled(
            "  No dated usage in current filter.",
            theme.muted_text(),
        ));
        frame.render_widget(Line::from(spans), header);
        return;
    };
    let (values, avg) = chart_values(&app.trend_points, app.period_filter, app.trend_today, width);
    let high = format!("peak {} {}", peak.day, format::token_count(peak.tokens));
    let average = format!("avg {}/d", format::token_count(avg));
    let metrics = Line::from(vec![
        Span::styled(high, theme.chart_peak()),
        Span::styled(format!("  ·  {average}"), theme.muted_text()),
    ]);
    let Some(chart) = rows.next() else { return };
    // Give short histories enough horizontal space to see changes. Preserve
    // one cell per day for longer windows, including days without records.
    let offset = metrics.width() + 5;
    let available = width.saturating_sub(offset);
    if values.len() >= 2 && available >= values.len().max(20) {
        frame.render_widget(Line::from(spans), header);
        frame.render_widget(metrics, chart);
        let plot = Rect::new(header.x + offset as u16, header.y, available as u16, 2);
        charts::trend(frame, plot, &values, theme);
    } else {
        if spans.iter().map(Span::width).sum::<usize>() + 2 + metrics.width() <= width {
            spans.push(Span::raw("  "));
            spans.extend(metrics.spans);
        } else if let Some(spark_row) = rows.next() {
            frame.render_widget(Line::from(spans), header);
            frame.render_widget(metrics, chart);
            frame.render_widget(
                Line::styled(charts::spark(&values), theme.chart_bar()),
                spark_row,
            );
            return;
        } else {
            spans.push(Span::styled(format!("  {average}"), theme.muted_text()));
        }
        frame.render_widget(Line::from(spans), header);
        frame.render_widget(
            Line::styled(charts::spark(&values), theme.chart_bar()),
            chart,
        );
    }
}

// Points are sorted by calendar day. Materialize only columns the chart can
// display, not an unbounded custom period or a large historical gap.
fn chart_values(
    points: &[DailyTrendPoint],
    period: PeriodFilter,
    today: NaiveDate,
    width: usize,
) -> (Vec<u64>, u64) {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return (Vec::new(), 0);
    };
    let (end, days) = match period {
        PeriodFilter::All => (last.day, (last.day - first.day).num_days() as u64 + 1),
        PeriodFilter::Today => (today, 1),
        PeriodFilter::SevenDays => (today, 7),
        PeriodFilter::ThirtyDays => (today, 30),
        PeriodFilter::CustomDays(days) => (today, u64::from(days)),
    };
    if days == 0 {
        return (Vec::new(), 0);
    }

    let total: u128 = points.iter().map(|p| u128::from(p.tokens)).sum();
    let avg = (total / u128::from(days)) as u64;
    let values = (0..days.min(width as u64))
        .rev()
        .map(|offset| {
            end.checked_sub_days(Days::new(offset))
                .and_then(|day| points.binary_search_by_key(&day, |p| p.day).ok())
                .map_or(0, |index| points[index].tokens)
        })
        .collect();
    (values, avg)
}

// Aggregate each day's buckets once for all matching models. The shared peak
// lets a cell be compared across rows as well as across calendar days.
fn model_activity<'a>(app: &'a App, days: &[NaiveDate]) -> (HashMap<&'a str, [u64; 7]>, u64) {
    let mut activity = HashMap::new();
    if days.is_empty() {
        return (activity, 0);
    }
    for row in &app.model_rows {
        activity.insert(row.model.as_str(), [0u64; 7]);
    }
    let mut peak = 0;
    let dates = &app.snapshot.dates;
    for (column, &day) in days.iter().enumerate() {
        let Ok(index) = dates.binary_search_by(|d| Some(day).cmp(&d.day)) else {
            continue;
        };
        for entry in &dates[index].sessions {
            let session = &app.snapshot.sessions[entry.session_index];
            if !app.client_filter.matches(session.key.client) {
                continue;
            }
            for model in &session.daily[entry.day_index].models {
                if let Some(values) = activity.get_mut(model.model.as_str()) {
                    values[column] = values[column].saturating_add(model.tokens.total_tokens);
                    peak = peak.max(values[column]);
                }
            }
        }
    }
    (activity, peak)
}

fn padded_name(name: &str, width: usize) -> String {
    let mut name = format::truncate_ellipsis(name, width);
    name.push_str(&" ".repeat(width.saturating_sub(format::display_width(&name))));
    name
}

fn spaced(area: Rect, count: usize) -> bool {
    count.saturating_mul(2) <= usize::from(table::body(area).height)
}

pub(in crate::ui) fn row_at(area: Rect, model_count: usize, row: u16) -> Option<usize> {
    let offset = table::row_at(area, row)?;
    if spaced(area, model_count) {
        (offset % 2 == 1 && offset / 2 < model_count).then_some(offset / 2)
    } else {
        (offset < model_count).then_some(offset)
    }
}

fn render_models_list(
    frame: &mut Frame<'_>,
    area: Rect,
    app: &mut App,
    theme: &Theme,
    total: u64,
    adaptive: bool,
) {
    let focused = app.focus == PaneFocus::Models;
    let selected = app.selected_model_position();
    let body = table::body(area);
    if body.is_empty() {
        return;
    }
    let width = body.width as usize;
    let mut title = format!("Models ({})", app.model_rows.len());
    if !app.search.query.is_empty() {
        title.push_str(&format!(" /{}", app.search.query));
    }
    let arrow = if app.model_sort == ModelSort::Name {
        "↑"
    } else {
        "↓"
    };
    let mut sort = format!("{} {arrow}", app.model_sort.label());
    if adaptive {
        sort = format!("{}  ·  {sort}", scope(app));
    }
    let sessions = app
        .model_rows
        .iter()
        .map(|row| row.session_count.to_string().len())
        .max()
        .unwrap_or(0)
        .max(if width >= 45 { 8 } else { 4 });
    let tokens = app
        .model_rows
        .iter()
        .map(|r| format::token_count(r.tokens.total_tokens).len())
        .max()
        .unwrap_or(0)
        .max(6);
    let rank = if width >= 45 {
        app.model_rows.len().to_string().len().max(2)
    } else {
        1
    };
    let gap = if rank == 1 { " " } else { "  " };
    // Reserve a gap before sessions, tokens and share, plus five cells for share.
    let room = width.saturating_sub(rank + gap.len() + sessions + tokens + 8);
    let mut days = app.recent_days();
    // Preserve a useful model name. In breakdown mode prioritize the token
    // components, then use the remaining room for the calendar.
    let extra = room.saturating_sub(15);
    // A rounded component (e.g. 1000.0M) can be wider than its total (1.00B).
    let components = |row: &ModelAggregateRow| {
        [
            row.tokens.input_total,
            row.tokens.output_total,
            row.tokens.cache_read,
        ]
    };
    let mut widths = [6; 3];
    for row in &app.model_rows {
        for (width, value) in widths.iter_mut().zip(components(row)) {
            *width = (*width).max(format::token_count(value).len());
        }
    }
    let part_width = |n| widths[..n].iter().sum::<usize>() + n;
    // The adaptive layout moves share beside the model, reserving room
    // for a proportional bar, a gap and two extra percentage digits.
    let parts = match extra {
        n if adaptive && app.breakdown && n >= part_width(3) + 10 => 3,
        n if adaptive && n >= part_width(2) + 10 => 2,
        _ if adaptive => 0,
        n if n >= part_width(3) + days.len() * 3 => 3,
        n if app.breakdown && n >= part_width(3) => 3,
        n if app.breakdown && n >= part_width(2) => 2,
        _ => 0,
    };
    let part_width = part_width(parts);
    let bar_width = if adaptive {
        (extra - part_width).saturating_sub(4).clamp(3, 18)
    } else {
        0
    };
    let share_extra = if adaptive { bar_width + 3 } else { 0 };
    let day_width = (extra - part_width)
        .saturating_sub(share_extra + if adaptive { 7 } else { 0 })
        .checked_div(days.len())
        .unwrap_or_default()
        .saturating_sub(1)
        .min(4);
    if day_width == 0 {
        days.clear();
    }
    let name_width = room.saturating_sub(days.len() * (day_width + 1) + part_width + share_extra);
    let spaced = adaptive && spaced(area, app.model_rows.len());
    let visible = table::visible_rows(
        &mut app.model_list_state,
        app.model_rows.len(),
        if spaced { body.height / 2 } else { body.height },
    );
    let (activity, peak) = model_activity(app, &days);
    let title = table::heading(&title, &sort, &days, width, focused, theme);
    let sorted = |column| {
        if app.model_sort == column {
            theme.selected_row()
        } else {
            theme.header()
        }
    };
    let mut labels = Line::from(vec![
        Span::styled(format!("{:>rank$}{gap}", "#"), theme.muted_text()),
        Span::styled(padded_name("Model", name_width), sorted(ModelSort::Name)),
    ]);
    if adaptive {
        labels.push_span(Span::styled(
            padded_name(" Token share", bar_width + 9),
            theme.header(),
        ));
    }
    if !days.is_empty() {
        labels.push_span(" ");
        labels
            .spans
            .extend(table::heat_labels(&days, day_width).spans);
    }
    labels.push_span(Span::styled(
        format!(
            " {:>sessions$}",
            if sessions >= 8 { "Sessions" } else { "Sess" }
        ),
        sorted(ModelSort::Sessions),
    ));
    for (label, width) in ["Input", "Output", "Cache"]
        .into_iter()
        .zip(widths)
        .take(parts)
    {
        labels.push_span(Span::styled(format!(" {label:>width$}"), theme.header()));
    }
    labels.push_span(Span::styled(
        format!(" {:>tokens$}", "Tokens"),
        sorted(ModelSort::Tokens),
    ));
    if !adaptive {
        labels.push_span(Span::styled(" Share", theme.header()));
    }
    table::render_header(frame, area, title, labels, theme);

    let items = visible.map(|pos| {
        let row = &app.model_rows[pos];
        let active = Some(pos) == selected;
        let style = |base| {
            if active {
                theme.selection(focused)
            } else {
                base
            }
        };
        let index = if active {
            "›".into()
        } else if rank == 1 {
            String::new()
        } else {
            format!("{:02}", pos + 1)
        };
        let color = if adaptive {
            theme
                .series(pos)
                .add_modifier(ratatui::style::Modifier::BOLD)
        } else {
            theme.primary_text()
        };
        let mut spans = vec![
            Span::styled(
                format!("{index:>rank$}{gap}"),
                style(if adaptive {
                    theme.series(pos)
                } else {
                    theme.muted_text()
                }),
            ),
            Span::styled(padded_name(&row.model, name_width), style(color)),
        ];
        if adaptive {
            let mut bar = Line::raw(" ");
            charts::share_bar(
                &mut bar,
                row.tokens.total_tokens,
                total,
                bar_width,
                pos,
                theme,
            );
            spans.extend(bar.spans);
            spans.push(Span::styled(
                format!(
                    " {:>7}",
                    charts::precise_percentage(row.tokens.total_tokens, total)
                ),
                theme.series(pos),
            ));
        }
        if let Some(values) = activity.get(row.model.as_str()) {
            spans.push(Span::raw(" "));
            spans.extend(table::heat_row(theme, &values[..days.len()], peak, day_width).spans);
        }
        spans.push(Span::styled(
            format!(" {:>sessions$}", row.session_count),
            style(theme.header()),
        ));
        let stats = &row.tokens;
        for (value, width) in components(row).into_iter().zip(widths).take(parts) {
            spans.push(Span::styled(
                format!(" {:>width$}", format::token_count(value)),
                style(theme.header()),
            ));
        }
        spans.push(Span::styled(
            format!(" {:>tokens$}", format::token_count(stats.total_tokens)),
            style(theme.number()),
        ));
        if !adaptive {
            spans.push(Span::styled(
                format!(" {:>5}", format::percentage(stats.total_tokens, total)),
                style(theme.series(pos)),
            ));
        }
        let line = Line::from(spans).style(style(theme.muted_text()));
        if spaced {
            ListItem::new(vec![Line::default(), line])
        } else {
            ListItem::new(line)
        }
    });
    frame.render_widget(List::new(items), body);
}

fn render_model_detail(
    frame: &mut Frame<'_>,
    area: Rect,
    app: &mut App,
    theme: &Theme,
    filtered_total: u64,
    adaptive: bool,
) {
    let inner = area.inner(Margin::new(2, 0));
    if inner.height < 3 || inner.width == 0 {
        return;
    }
    frame.render_widget(Block::default().style(theme.band()), area);
    let viewport_height = (inner.height - 2) as usize;
    let Some(row) = app.selected_model_row() else {
        app.set_detail_metrics(0, viewport_height);
        let msg = if app.snapshot.sessions.is_empty() {
            "No usage models found."
        } else {
            "No models match current filter. Press Esc to clear search or c/f to reset filters."
        };
        frame.render_widget(Paragraph::new(msg).wrap(Wrap { trim: false }), inner);
        return;
    };
    let width = usize::from(inner.width);
    let focused = app.focus == PaneFocus::Details;
    let mut title = format::truncate_ellipsis(&row.model, width);
    if adaptive {
        let pos = format!(
            "{:02} / {:02}",
            app.selected_model_position().unwrap_or(0) + 1,
            app.model_rows.len()
        );
        if format::display_width(&title) + pos.len() + 2 <= width {
            title = format!("{}{}", padded_name(&title, width - pos.len()), pos);
        }
    }
    frame.render_widget(
        Line::styled(
            title,
            if focused {
                theme.focused_title()
            } else {
                theme.title()
            },
        ),
        Rect::new(inner.x, inner.y, inner.width, 1),
    );
    let lines = model_detail_lines(
        app,
        row,
        filtered_total,
        theme,
        width,
        inner.height,
        adaptive,
    );
    let paragraph = scrollable_detail(app, lines, inner.width, viewport_height);
    frame.render_widget(
        paragraph,
        Rect::new(inner.x, inner.y + 1, inner.width, viewport_height as u16),
    );
    let status = Rect::new(inner.x, inner.bottom() - 1, inner.width, 1);
    super::render_scroll_indicator(frame, status, app, theme);
}

// Only the selected model needs daily lookups. Keep calendar gaps visible.
fn model_calendar(app: &App, model: &str, theme: &Theme) -> Option<Line<'static>> {
    let days = app.recent_days();
    let first = days.first()?;
    let last = days.last()?;
    let values: Vec<_> = days
        .iter()
        .map(|day| app.model_tokens_on(model, *day))
        .collect();
    let peak = values.iter().copied().max().unwrap_or_default();
    let mut heat = Line::styled(
        format!("{}–{}  ", first.format("%m/%d"), last.format("%m/%d")),
        theme.muted_text(),
    );
    for (day, value) in days.iter().zip(values) {
        heat.push_span(Span::styled(
            day.format("%d").to_string(),
            theme.heat(value, peak),
        ));
        heat.push_span(if theme.monochrome {
            theme.heat_marker(value, peak)
        } else {
            " "
        });
    }
    Some(heat)
}

fn model_detail_lines(
    app: &App,
    row: &ModelAggregateRow,
    filtered_total: u64,
    theme: &Theme,
    width: usize,
    height: u16,
    adaptive: bool,
) -> Vec<Line<'static>> {
    let roomy = height >= 10;
    let expanded = adaptive
        && !app.breakdown
        && usize::from(height) >= 24 + row.efforts.len() + row.top_sessions.len();
    let mut lines = Vec::new();
    let clients = row
        .clients
        .iter()
        .map(|c| c.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    if expanded {
        lines.push(Line::default());
    }
    let (amount, pct) = if adaptive {
        let amount = format!("{} tokens", format::with_commas(row.tokens.total_tokens));
        let pct = charts::precise_percentage(row.tokens.total_tokens, filtered_total);
        let pct = if amount.len() + pct.len() + 11 <= width {
            format!("{pct} of total")
        } else {
            pct
        };
        let padded = format::pad_left(&pct, width.saturating_sub(amount.len()).max(pct.len() + 1));
        (amount, padded)
    } else {
        (
            format!("{} tokens", row.tokens.total_tokens),
            format!(
                "  ·  {}",
                format::percentage(row.tokens.total_tokens, filtered_total)
            ),
        )
    };
    lines.push(Line::from(vec![
        Span::styled(amount, theme.selected_row()),
        Span::styled(
            pct,
            if adaptive {
                theme.bar_full()
            } else {
                theme.header()
            },
        ),
    ]));
    if app.breakdown && !adaptive {
        push_components(&mut lines, row, theme, width);
        lines.push(Line::default());
    }
    let metadata = Line::styled(
        format!(
            "{clients} · {} session{} · {} record{}",
            row.session_count,
            if row.session_count == 1 { "" } else { "s" },
            row.record_count,
            if row.record_count == 1 { "" } else { "s" }
        ),
        theme.muted_text(),
    );
    let mut metadata = std::iter::once(metadata).chain(model_calendar(app, &row.model, theme));
    if roomy {
        lines.extend(&mut metadata);
    }
    let divider = || Line::styled("─".repeat(width), theme.border());
    if expanded {
        lines.push(Line::default());
        lines.push(divider());
    }
    if adaptive {
        adaptive::mix(&mut lines, row, theme, width);
    }
    let cache_denom = row.tokens.input_total.max(
        row.tokens
            .input_uncached
            .saturating_add(row.tokens.cache_read),
    );
    let cache_hit =
        format::cache_hit_rate(row.tokens.cache_read, cache_denom).unwrap_or_else(|| "0%".into());
    lines.push(Line::styled(
        format!("Cache hit rate {cache_hit}"),
        theme.primary_text(),
    ));
    if expanded {
        lines.push(Line::default());
        lines.push(divider());
    }
    if roomy && (!adaptive || height >= 23) {
        lines.push(Line::default());
    }
    let heading = if adaptive {
        table::heading("Top Sessions", "Tokens Share", &[], width, true, theme)
    } else {
        Line::styled("Top Sessions", theme.title())
    };
    lines.push(heading);
    for (index, tokens) in &row.top_sessions {
        let session = &app.snapshot.sessions[*index];
        let tag = match session.key.client {
            Client::Codex => "C",
            Client::Gjc => "G",
            Client::OpenCode => "O",
            Client::Claude => "A",
        };
        let total = format::token_count(*tokens);
        let sess_pct = format::percentage(*tokens, row.tokens.total_tokens);
        let number_width = total.len().max(6);
        let avail = width.saturating_sub(2 + number_width + 5 + 2);
        lines.push(Line::from(vec![
            Span::styled(tag, theme.muted_text()),
            Span::raw(" "),
            Span::styled(
                padded_name(&format::session_label_at_width(session, avail), avail),
                theme.primary_text(),
            ),
            Span::raw(" "),
            Span::styled(format!("{total:>number_width$}"), theme.number()),
            Span::styled(format!(" {sess_pct:>5}"), theme.percentage()),
        ]));
    }
    lines.extend(metadata);
    if !adaptive || height >= 23 {
        lines.push(Line::default());
    }
    if format::display_width(&row.model) > width {
        lines.push(Line::styled(row.model.clone(), theme.title()));
    }
    if !adaptive && !app.breakdown {
        push_components(&mut lines, row, theme, width);
    }
    if !adaptive {
        lines.push(Line::default());
    }
    lines.push(Line::styled(
        "Effort Breakdown",
        if adaptive {
            theme.selected_row()
        } else {
            theme.title()
        },
    ));
    let reason = |effort: &EffortStats| {
        format::reasoning(
            effort.tokens.reasoning_known,
            effort.tokens.reasoning_has_unknown,
        )
    };
    let mut token_width = 8;
    let mut reason_width = 11;
    for effort in &row.efforts {
        token_width = token_width.max(format::token_count(effort.tokens.total_tokens).len() + 1);
        reason_width = reason_width.max(reason(effort).len() + 1);
    }
    let stacked = width < 6 + token_width + 6 + reason_width;
    let label_width =
        width.saturating_sub(token_width + 6 + if stacked { 0 } else { reason_width });
    lines.push(Line::styled(
        format!(
            "{:<label_width$}{:>token_width$}{:>6}{}",
            "Effort",
            "Tokens",
            "Share",
            if stacked {
                String::new()
            } else {
                format!("{:>reason_width$}", "Reasoning")
            }
        ),
        theme.muted_text(),
    ));
    for effort in &row.efforts {
        let label = effort
            .effort
            .as_ref()
            .map(|e| e.label())
            .unwrap_or_else(|| "none".into());
        let eff_pct = format::percentage(effort.tokens.total_tokens, row.tokens.total_tokens);
        let reason = reason(effort);
        let mut line = Line::from(vec![
            Span::styled(padded_name(&label, label_width), theme.primary_text()),
            Span::styled(
                format!(
                    "{:>token_width$}",
                    format::token_count(effort.tokens.total_tokens)
                ),
                theme.number(),
            ),
            Span::styled(format!("{eff_pct:>6}"), theme.percentage()),
        ]);
        if stacked {
            lines.push(line);
            lines.push(Line::styled(
                format!("  Reasoning {reason}"),
                theme.reasoning(),
            ));
        } else {
            line.push_span(Span::styled(
                format!("{reason:>reason_width$}"),
                theme.reasoning(),
            ));
            lines.push(line);
        }
        if app.breakdown {
            lines.push(Line::styled(
                format!(
                    "    in {} · cache-r {} · cache-w {} · out {}",
                    effort.tokens.input_total,
                    effort.tokens.cache_read,
                    effort.tokens.cache_write,
                    effort.tokens.output_total
                ),
                theme.muted_text(),
            ));
        }
    }

    lines
}

fn push_components(
    lines: &mut Vec<Line<'static>>,
    row: &ModelAggregateRow,
    theme: &Theme,
    width: usize,
) {
    for (label, value) in [
        ("Input", row.tokens.input_total),
        ("Uncached", row.tokens.input_uncached),
        ("Cache read", row.tokens.cache_read),
        ("Cache write", row.tokens.cache_write),
        ("Output", row.tokens.output_total),
    ] {
        lines.push(Line::from(vec![
            Span::styled(format!("{label:<14}"), theme.muted_text()),
            Span::styled(
                format!("{value:>width$}", width = width.saturating_sub(14)),
                theme.primary_text(),
            ),
        ]));
    }
    let reasoning = format!(
        "{}{}",
        row.tokens.reasoning_known,
        if row.tokens.reasoning_has_unknown {
            "+ (some unknown)"
        } else {
            ""
        }
    );
    lines.push(Line::from(vec![
        Span::styled(format!("{:<14}", "Reasoning"), theme.muted_text()),
        Span::styled(
            format!("{reasoning:>width$}", width = width.saturating_sub(14)),
            theme.reasoning(),
        ),
    ]));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn adaptive_ranking_tracks_pointer_rows_and_search_scope() {
        use crate::ui::{app::ViewTab, layout};
        use ratatui::{Terminal, backend::TestBackend};
        let mut app = App::new(crate::ui::app::daily_test_snapshot([true; 3]));
        app.switch_tab(ViewTab::Models);
        for (width, height) in [(110, 22), (160, 34)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            let layout = layout::for_app(Rect::new(0, 0, width, height), &app);
            let area = layout.models.unwrap();
            let result = terminal
                .draw(|frame| render(frame, layout, &mut app, &Theme::default()))
                .unwrap();
            let rows = result
                .buffer
                .content
                .chunks(width as usize)
                .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
                .collect::<Vec<_>>();
            let screen = rows.join("\n");
            for expected in [
                "Token share",
                "63.64%",
                "27.27%",
                "9.09%",
                "02/12 – 03/11",
                "28d",
                "Token mix",
                "03/05–03/11",
            ] {
                assert!(screen.contains(expected), "missing {expected} in {screen}");
            }
            for (i, row) in app.model_rows.iter().enumerate() {
                let y = rows
                    .iter()
                    .position(|l| {
                        l.chars()
                            .take(area.width as usize)
                            .collect::<String>()
                            .contains(&row.model)
                    })
                    .unwrap() as u16;
                assert_eq!(row_at(area, 3, y), Some(i));
                assert_eq!(row_at(area, 3, y - 1), None);
            }
        }
        app.start_search();
        for ch in "old".chars() {
            app.push_search_char(ch);
        }
        let mut terminal = Terminal::new(TestBackend::new(160, 34)).unwrap();
        let result = terminal
            .draw(|frame| {
                render(
                    frame,
                    layout::for_app(frame.area(), &app),
                    &mut app,
                    &Theme::default(),
                )
            })
            .unwrap();
        let screen = result
            .buffer
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>();
        for expected in ["9.09%", "Matching models", "peak 2026-03-10 100"] {
            assert!(screen.contains(expected), "{expected}");
        }
    }

    #[test]
    fn three_effort_levels_fit_the_inspector_without_scrolling() {
        use crate::{
            domain::ReasoningEffort,
            ui::{app::ViewTab, layout},
        };
        use ratatui::{Terminal, backend::TestBackend};
        let mut app = App::new(crate::ui::app::daily_test_snapshot([true; 3]));
        app.switch_tab(ViewTab::Models);
        let row = &mut app.model_rows[0];
        row.top_sessions = vec![(0, 300), (0, 250), (0, 150)];
        let effort = row.efforts[0].clone();
        row.efforts = [
            ReasoningEffort::High,
            ReasoningEffort::Medium,
            ReasoningEffort::Low,
        ]
        .into_iter()
        .zip([300, 250, 150])
        .map(|(level, tokens)| {
            let mut item = effort.clone();
            item.effort = Some(level);
            item.tokens.total_tokens = tokens;
            item
        })
        .collect();
        let mut terminal = Terminal::new(TestBackend::new(160, 34)).unwrap();
        let result = terminal
            .draw(|frame| {
                render(
                    frame,
                    layout::for_app(frame.area(), &app),
                    &mut app,
                    &Theme::default(),
                )
            })
            .unwrap();
        let screen = result
            .buffer
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>();
        for level in ["high", "medium", "low"] {
            assert!(screen.contains(level), "{level}");
        }
        assert_eq!(app.detail_max_scroll, 0);
    }

    #[test]
    fn tiny_and_extreme_shares_keep_nonzero_marks_and_exact_widths() {
        for (part, total, pct, marks) in [
            (1, u64::MAX, "<0.01%", "▏───"),
            (u64::MAX, u64::MAX, "100.00%", "━━━━"),
            (0, 0, "0.00%", "────"),
        ] {
            let mut line = Line::default();
            charts::share_bar(&mut line, part, total, 4, 0, &Theme::default());
            assert_eq!(line.to_string(), marks);
            assert_eq!(charts::precise_percentage(part, total), pct);
        }
    }

    #[test]
    fn top_sessions_keep_local_time_when_the_project_name_is_truncated() {
        let mut snapshot = crate::ui::app::daily_test_snapshot([true; 3]);
        let session = &mut snapshot.sessions[0];
        session.workspace = Some("/work/long-project-directory".into());
        let time = session
            .started_at
            .unwrap()
            .with_timezone(&chrono::Local)
            .format("%H:%M")
            .to_string();
        let mut app = App::new(snapshot);
        app.switch_tab(crate::ui::app::ViewTab::Models);
        let lines = model_detail_lines(
            &app,
            &app.model_rows[0],
            app.filtered_total_tokens(),
            &Theme::default(),
            36,
            9,
            false,
        );
        let pos = lines
            .iter()
            .position(|line| line.to_string() == "Top Sessions")
            .unwrap();
        let label = lines[pos + 1].to_string();
        assert!(label.contains("long") && label.contains(&time), "{label}");
    }

    #[test]
    fn share_strip_distributes_rounding_and_leaves_unmatched_usage_empty() {
        let mut app = App::new(crate::ui::app::daily_test_snapshot([true; 3]));
        app.switch_tab(crate::ui::app::ViewTab::Models);
        let theme = Theme::default();
        for row in &mut app.model_rows {
            row.tokens.total_tokens = u64::MAX / 3;
        }
        let strip = share_strip(&app.model_rows, u64::MAX, 10, &theme);
        assert_eq!(strip.width(), 10);
        assert_eq!(strip.spans[1], Span::styled("━━━━", theme.series(1)));
        assert_eq!(
            share_strip(&app.model_rows[..1], u64::MAX, 10, &theme).to_string(),
            "━━━───────"
        );
        assert_eq!(
            share_strip(&app.model_rows, 0, 4, &theme).to_string(),
            "────"
        );
    }

    #[test]
    fn large_trend_and_ranking_render_at_both_sizes() {
        use crate::ui::{app::ViewTab, layout};
        use ratatui::{Terminal, backend::TestBackend};
        let mut app = App::new(crate::ui::app::daily_test_snapshot([true; 3]));
        app.switch_tab(ViewTab::Models);
        app.trend_points[0].tokens = u64::MAX;
        for (width, height) in [(80, 14), (120, 30)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            let result = terminal
                .draw(|frame| {
                    render(
                        frame,
                        layout::calculate(frame.area(), ViewTab::Models),
                        &mut app,
                        &Theme::default(),
                    )
                })
                .unwrap();
            let screen = result
                .buffer
                .content
                .chunks(width as usize)
                .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
                .collect::<Vec<_>>()
                .join("\n");

            assert!(!screen.contains('░') && !screen.contains('┌'), "{screen}");
            if width >= 120 {
                assert!(screen.contains("03/05–03/11"), "{screen}");
            }
            for expected in [
                "MODEL SHARE",
                "Daily Trend",
                "Tokens Share",
                "Top Sessions",
                "› ",
                "day-unknown",
            ] {
                assert!(screen.contains(expected), "missing {expected}: {screen}");
            }
        }
    }

    #[test]
    fn extreme_totals_preserve_model_names_at_minimum_width() {
        use crate::ui::{app::ViewTab, layout};
        use ratatui::{Terminal, backend::TestBackend};
        let mut app = App::new(crate::ui::app::daily_test_snapshot([true; 3]));
        app.switch_tab(ViewTab::Models);
        app.model_rows[0].tokens.total_tokens = u64::MAX;
        let mut terminal = Terminal::new(TestBackend::new(80, 14)).unwrap();
        let result = terminal
            .draw(|frame| {
                render(
                    frame,
                    layout::calculate(frame.area(), ViewTab::Models),
                    &mut app,
                    &Theme::default(),
                )
            })
            .unwrap();
        let table: String = result
            .buffer
            .content
            .chunks(80)
            .flat_map(|row| row[..40].iter().map(|cell| cell.symbol()))
            .collect();
        assert!(
            table.contains("Model ") && table.contains("› day-"),
            "{table}"
        );
    }

    #[test]
    fn model_heat_uses_one_scale_and_matches_the_inspector() {
        let mut app = App::new(crate::ui::app::daily_test_snapshot([true; 3]));
        app.switch_tab(crate::ui::app::ViewTab::Models);
        let days = app.recent_days();
        let (rows, peak) = model_activity(&app, &days);
        assert_eq!(peak, 300);
        for (model, values) in rows {
            for (&day, value) in days.iter().zip(values) {
                assert_eq!(value, app.model_tokens_on(model, day));
            }
        }
        app.start_search();
        for c in "old".chars() {
            app.push_search_char(c);
        }
        let (rows, peak) = model_activity(&app, &app.recent_days());
        assert_eq!(rows.len(), 1);
        assert_eq!(peak, 100);
    }

    #[test]
    fn wider_components_keep_share_visible_at_unit_boundaries() {
        use ratatui::{Terminal, backend::TestBackend};
        let mut app = App::new(crate::ui::app::daily_test_snapshot([true; 3]));
        app.switch_tab(crate::ui::app::ViewTab::Models);
        app.breakdown = true;
        let mut terminal = Terminal::new(TestBackend::new(96, 6)).unwrap();
        for input in [999_999_999, u64::MAX] {
            app.model_rows[0].tokens.input_total = input;
            app.model_rows[0].tokens.output_total = 1;
            app.model_rows[0].tokens.total_tokens = 1_000_000_000;
            let result = terminal
                .draw(|frame| {
                    render_models_list(
                        frame,
                        frame.area(),
                        &mut app,
                        &Theme::default(),
                        1_000_000_000,
                        false,
                    );
                })
                .unwrap();
            let body = table::body(result.area);
            let row = (body.x..body.right())
                .map(|x| result.buffer[(x, body.y)].symbol())
                .collect::<String>();
            assert!(row.contains(&format::token_count(input)), "{row}");
            assert!(row.ends_with("1.00B  100%"), "{row}");
        }
    }

    #[test]
    fn extreme_effort_totals_stay_separated_on_both_layouts() {
        let mut app = App::new(crate::ui::app::daily_test_snapshot([true; 3]));
        app.switch_tab(crate::ui::app::ViewTab::Models);
        let row = &mut app.model_rows[0];
        row.tokens.total_tokens = u64::MAX;
        row.efforts[0].tokens.total_tokens = u64::MAX;
        row.efforts[0].tokens.reasoning_known = 1 << 62;
        for width in [36, 60] {
            let lines = model_detail_lines(
                &app,
                &app.model_rows[0],
                u64::MAX,
                &Theme::default(),
                width,
                20,
                false,
            );
            let rows = lines
                .iter()
                .skip_while(|l| l.to_string() != "Effort Breakdown")
                .collect::<Vec<_>>();
            assert!(rows.iter().all(|line| line.width() <= width));
            assert!(rows[2].to_string().contains("18446744073.71B  100%"));
            let reason_row = if width == 36 { 3 } else { 2 };
            assert!(rows[reason_row].to_string().contains(" 4611686018.43B"));
        }
    }

    #[test]
    fn model_columns_keep_their_right_edge_as_heat_and_components_change() {
        use ratatui::{Terminal, backend::TestBackend};
        let mut app = App::new(crate::ui::app::daily_test_snapshot([true; 3]));
        app.switch_tab(crate::ui::app::ViewTab::Models);
        app.select_model_at(1);
        let total = app.filtered_total_tokens();
        let theme = Theme::default();
        for (width, breakdown) in [
            (40, false),
            (62, false),
            (72, false),
            (72, true),
            (102, true),
        ] {
            app.breakdown = breakdown;
            let mut terminal = Terminal::new(TestBackend::new(width, 6)).unwrap();
            let result = terminal
                .draw(|frame| {
                    render_models_list(frame, frame.area(), &mut app, &theme, total, false);
                })
                .unwrap();
            let body = table::body(result.area);
            let text = |y| {
                (body.x..body.right())
                    .map(|x| result.buffer[(x, y)].symbol())
                    .collect::<String>()
            };
            let labels = text(body.y - 1);
            let selected = text(body.y + 1);
            assert!(labels.ends_with("Tokens Share"), "{labels}");
            assert!(selected.ends_with("300   27%"), "{selected}");
            assert_eq!(labels.contains("Output"), breakdown);
            if width == 72 && !breakdown {
                let day = labels.find("11").unwrap() as u16;
                assert_eq!(
                    Some(result.buffer[(body.x + day, body.y + 1)].bg),
                    theme.heat(300, 300).bg
                );
            }
        }
    }

    #[test]
    fn calendar_follows_the_selected_model_and_preserves_day_positions() {
        let mut app = App::new(crate::ui::app::daily_test_snapshot([true; 3]));
        app.switch_tab(crate::ui::app::ViewTab::Models);
        let theme = Theme::default();
        for (model, active_day) in [(1, "11"), (2, "10")] {
            app.select_model_at(model);
            let row = app.selected_model_row().unwrap();
            let calendar = model_calendar(&app, &row.model, &theme).unwrap();
            assert_eq!(
                calendar.to_string().trim_end(),
                "03/05–03/11  05 06 07 08 09 10 11"
            );
            for span in calendar.spans.iter().skip(1).step_by(2) {
                let level = u64::from(span.content == active_day);
                assert_eq!(span.style, theme.heat(level, 1));
            }
        }
    }

    #[test]
    fn chart_keeps_zero_usage_days_in_the_period_and_average() {
        let today = NaiveDate::from_ymd_opt(2026, 11, 23).unwrap();
        let points = [DailyTrendPoint {
            day: today - Days::new(3),
            tokens: 700,
            record_count: 1,
        }];

        assert_eq!(
            chart_values(&points, PeriodFilter::SevenDays, today, 10),
            (vec![0, 0, 0, 700, 0, 0, 0], 100),
        );
        assert_eq!(
            chart_values(&points, PeriodFilter::CustomDays(u32::MAX), today, 5),
            (vec![0, 700, 0, 0, 0], 0),
        );

        let mut history = points.to_vec();
        history.push(DailyTrendPoint {
            day: today - Days::new(1),
            tokens: 200,
            record_count: 1,
        });
        assert_eq!(
            chart_values(&history, PeriodFilter::All, today, 10),
            (vec![700, 0, 200], 300),
        );
    }
}
