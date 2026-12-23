use super::scrollable_detail;
use crate::{
    domain::Client,
    ui::{
        app::{App, DailyTrendPoint, ModelAggregateRow, PaneFocus, PeriodFilter},
        format,
        layout::AppLayout,
        theme::Theme,
    },
};
use chrono::{Days, NaiveDate};
use ratatui::{
    Frame,
    layout::Rect,
    text::{Line, Span},
    widgets::{Block, Borders, List, ListItem, Paragraph, Sparkline, Wrap},
};

pub fn render(frame: &mut Frame<'_>, layout: AppLayout, app: &mut App, theme: &Theme) {
    // Search narrows the ranking and trend. Shares still use the entire client/period scope.
    let total = app.filtered_total_tokens();
    if let Some(chart_area) = layout.chart {
        render_overview(frame, chart_area, app, theme, total);
    }
    if let Some(models_area) = layout.models {
        render_models_list(frame, models_area, app, theme, total);
    }
    render_model_detail(frame, layout.detail, app, theme, total);
}

fn share_strip(
    rows: &[ModelAggregateRow],
    total: u64,
    width: usize,
    theme: &Theme,
) -> Line<'static> {
    super::charts::share_strip(
        rows.iter().map(|row| row.tokens.total_tokens),
        total,
        width,
        theme,
    )
}

fn render_overview(frame: &mut Frame<'_>, area: Rect, app: &App, theme: &Theme, total: u64) {
    let area = area.inner(ratatui::layout::Margin::new(1, 0));
    let width = area.width as usize;
    let client = if app.is_claude_workspace() {
        "Claude"
    } else {
        app.client_filter.label()
    };
    let scope = format!("{client} / {}", app.period_filter.label());
    let heading = Line::from(vec![
        Span::styled("MODEL SHARE", theme.title()),
        Span::styled(format!("  /  {scope}"), theme.muted_text()),
    ]);
    let count = Line::from(vec![
        Span::styled(format::token_count(total), theme.number()),
        Span::styled(" tokens", theme.muted_text()),
    ])
    .right_aligned();
    let mut rows = area.rows();
    let Some(first) = rows.next() else { return };
    frame.render_widget(heading, first);
    frame.render_widget(count, first);
    let Some(second) = rows.next() else { return };
    frame.render_widget(share_strip(&app.model_rows, total, width, theme), second);
    if area.height >= 5
        && let Some(axis) = rows.next()
    {
        for label in [
            Line::raw("0%"),
            Line::raw("50%").centered(),
            Line::raw("100%").right_aligned(),
        ] {
            frame.render_widget(label.style(theme.muted_text()), axis);
        }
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
    spans.extend([
        Span::styled(
            format!("  peak {} {}", peak.day, format::token_count(peak.tokens)),
            theme.chart_peak(),
        ),
        Span::styled(
            format!("  ·  avg {}/d", format::token_count(avg)),
            theme.muted_text(),
        ),
    ]);
    frame.render_widget(Line::from(spans), header);
    if let Some(start) = rows.next() {
        let chart = Rect::new(start.x, start.y, start.width, area.bottom() - start.y);
        // Expand short histories into separated bars, keeping long ones at one day per column.
        let columns = values.len();
        let data = if columns > 0 && width >= 3 * columns {
            (0..width)
                .map(|x| {
                    let day = x * columns / width;
                    if (x + 1) * columns / width != day {
                        0
                    } else {
                        values[day]
                    }
                })
                .collect()
        } else {
            values
        };
        frame.render_widget(
            Sparkline::default().data(&data).style(theme.chart_bar()),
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

// Use a second line for each meter when at least three complete items fit.
fn list_geometry(area: Rect) -> (Rect, u16) {
    let mut body = area.inner(ratatui::layout::Margin::new(1, 1));
    body.y += 1;
    body.height = body.height.saturating_sub(1);
    let height = if body.height >= 6 { 2 } else { 1 };
    body.height -= body.height % height;
    (body, height)
}

pub(crate) fn row_at(area: Rect, row: u16) -> Option<usize> {
    let (body, height) = list_geometry(area);
    (body.y..body.bottom())
        .contains(&row)
        .then(|| ((row - body.y) / height) as usize)
}

// Fractional blocks keep small shares visible even in the compact table.
fn meter_bar(part: u64, total: u64, width: usize) -> String {
    let ticks = if total == 0 {
        0
    } else {
        (u128::from(part.min(total)) * width as u128 * 8 / u128::from(total)) as usize
    };
    let mut bar = "█".repeat(ticks / 8);
    if !ticks.is_multiple_of(8) {
        bar.push([' ', '▏', '▎', '▍', '▌', '▋', '▊', '▉'][ticks % 8]);
    }
    bar.push_str(&"░".repeat(width - ticks.div_ceil(8)));
    bar
}

fn padded_name(name: &str, width: usize) -> String {
    let mut name = format::truncate_ellipsis(name, width);
    name.push_str(&" ".repeat(width.saturating_sub(format::display_width(&name))));
    name
}

fn render_models_list(frame: &mut Frame<'_>, area: Rect, app: &mut App, theme: &Theme, total: u64) {
    let focused = app.focus == PaneFocus::Models;
    let selected = app.selected_model_position();
    let (body, height) = list_geometry(area);
    let width = body.width as usize;
    let search = if app.search.query.is_empty() {
        String::new()
    } else {
        format!(" /{}", app.search.query)
    };
    let arrow = if app.model_sort == crate::ui::app::ModelSort::Name {
        "↑"
    } else {
        "↓"
    };
    let title = format!(
        " Models{search} ({}) · {} {arrow} ",
        app.model_rows.len(),
        app.model_sort.label()
    );
    frame.render_widget(
        Block::bordered()
            .style(theme.surface())
            .border_style(if focused {
                theme.border_focused()
            } else {
                theme.border()
            })
            .title(title),
        area,
    );

    let compact = height == 1;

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
    let available = width.saturating_sub(2 + sessions + tokens + 5 + 3);
    // Keep the model identifiable before adding an inline bar.
    let meter = if compact && available >= 17 {
        (available - 12).min(12)
    } else {
        0
    };
    let name_width = available - meter - usize::from(meter > 0);
    let header = format!(
        "  {}{} {:>sessions$} {:>tokens$} Share",
        padded_name("Model", name_width),
        " ".repeat(meter + usize::from(meter > 0)),
        if sessions >= 8 { "Sessions" } else { "Sess" },
        "Tokens"
    );
    frame.render_widget(
        Line::styled(header, theme.muted_text()),
        Rect::new(body.x, body.y - 1, body.width, 1),
    );

    let highlight = if focused {
        theme.selected_row_focused()
    } else {
        theme.selected_row_unfocused()
    };
    let items = app.model_rows.iter().enumerate().map(|(pos, row)| {
        let active = Some(pos) == selected;
        let color = theme.series(pos);
        let mut spans = vec![
            Span::styled(if active { "▶ " } else { "■ " }, color),
            Span::styled(
                padded_name(&row.model, name_width),
                if active {
                    theme.title()
                } else {
                    theme.primary_text()
                },
            ),
        ];
        let amount = row.tokens.total_tokens;
        if meter > 0 {
            spans.push(Span::styled(
                format!(" {}", meter_bar(amount, total, meter)),
                color,
            ));
        }
        spans.extend([
            Span::styled(
                format!(" {:>sessions$}", row.session_count),
                theme.muted_text(),
            ),
            Span::styled(
                format!(" {:>tokens$}", format::token_count(amount)),
                theme.number(),
            ),
            Span::styled(format!(" {:>5}", format::percentage(amount, total)), color),
        ]);
        if active {
            for span in &mut spans {
                span.style = span.style.patch(highlight);
            }
        }
        let mut lines = vec![Line::from(spans)];
        if !compact {
            let tags = format_client_tags(&row.clients);
            let bar = meter_bar(amount, total, width.saturating_sub(3 + tags.len()));
            lines.push(Line::from(vec![
                Span::styled(format!("  {bar} "), color),
                Span::styled(tags, theme.muted_text()),
            ]));
        }
        ListItem::new(lines)
    });
    frame.render_stateful_widget(List::new(items), body, &mut app.model_list_state);
}

fn render_model_detail(
    frame: &mut Frame<'_>,
    area: Rect,
    app: &mut App,
    theme: &Theme,
    filtered_total: u64,
) {
    let viewport_height = area.height.saturating_sub(2) as usize;
    let inner_width = area.width.saturating_sub(2);
    let Some(row) = app.selected_model_row() else {
        app.set_detail_metrics(0, viewport_height);
        let msg = if app.snapshot.sessions.is_empty() {
            "No usage models found."
        } else {
            "No models match current filter. Press Esc to clear search or c/f to reset filters."
        };
        frame.render_widget(
            Paragraph::new(msg).wrap(Wrap { trim: false }).block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(if app.focus == PaneFocus::Details {
                        theme.border_focused()
                    } else {
                        theme.border()
                    })
                    .title("Model Detail"),
            ),
            area,
        );
        return;
    };

    let color = theme.series(app.selected_model_position().unwrap_or_default());
    let title = format::truncate_ellipsis(&row.model, area.width.saturating_sub(4) as usize);
    let lines = model_detail_lines(
        row,
        filtered_total,
        app.breakdown,
        theme,
        inner_width as usize,
        color,
    );
    let mut block = Block::default()
        .borders(Borders::ALL)
        .border_style(if app.focus == PaneFocus::Details {
            theme.border_focused()
        } else {
            theme.border()
        })
        .style(theme.surface())
        .title(Line::styled(format!(" {title} "), color));
    if format::display_width(&title) + 27 <= area.width as usize
        && let Some(trend) =
            super::charts::daily_title(app, theme, |day| app.model_tokens_on(&row.model, day))
    {
        block = block.title(trend);
    }
    let paragraph = scrollable_detail(app, lines, inner_width, viewport_height);
    let total_lines = app.detail_total_lines;
    if viewport_height > 0 && total_lines > viewport_height {
        let start = (app.detail_scroll + 1).min(total_lines);
        let end = app
            .detail_scroll
            .saturating_add(viewport_height)
            .min(total_lines);
        let arrow = match (app.detail_scroll > 0, end < total_lines) {
            (true, true) => " ↕",
            (false, true) => " ↓",
            (true, false) => " ↑",
            (false, false) => "",
        };
        block = block.title_bottom(
            Line::from(format!(" L{start}-{end}/{total_lines}{arrow} "))
                .right_aligned()
                .style(theme.muted_text()),
        );
    }
    frame.render_widget(paragraph.block(block), area);
}

fn model_detail_lines(
    row: &ModelAggregateRow,
    filtered_total: u64,
    breakdown: bool,
    theme: &Theme,
    width: usize,
    color: ratatui::style::Style,
) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    let clients = row
        .clients
        .iter()
        .map(|c| c.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    let pct = format::percentage(row.tokens.total_tokens, filtered_total);
    if format::display_width(&row.model) > width.saturating_sub(2) {
        lines.push(Line::styled(row.model.clone(), color));
    }
    lines.push(Line::from(vec![
        Span::styled(
            format!(
                "Total {} ({})",
                row.tokens.total_tokens,
                format::token_count(row.tokens.total_tokens)
            ),
            theme.number(),
        ),
        Span::styled(format!("  ·  {pct}"), color),
    ]));
    lines.push(Line::styled(
        format!(
            "{clients} · {} session{} · {} record{}",
            row.session_count,
            if row.session_count == 1 { "" } else { "s" },
            row.record_count,
            if row.record_count == 1 { "" } else { "s" }
        ),
        theme.muted_text(),
    ));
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
    lines.push(Line::styled("Top Sessions", theme.title()));
    for (key, name, tokens) in &row.top_sessions {
        let tag = match key.client {
            Client::Codex => "C",
            Client::Gjc => "G",
            Client::OpenCode => "O",
            Client::Claude => "A",
        };
        let label = name.as_deref().unwrap_or(&key.id.0);
        let total = format::token_count(*tokens);
        let sess_pct = format::percentage(*tokens, row.tokens.total_tokens);
        let meter = (width / 5).clamp(4, 16);
        let number_width = total.len().max(6);
        let avail = width.saturating_sub(4 + meter + number_width + 5 + 3);
        let bar = meter_bar(*tokens, row.tokens.total_tokens, meter);
        lines.push(Line::from(vec![
            Span::raw("["),
            Span::styled(
                tag,
                match key.client {
                    Client::Codex => theme.client_codex(),
                    Client::Gjc => theme.client_gjc(),
                    Client::OpenCode => theme.client_opencode(),
                    Client::Claude => theme.client_claude(),
                },
            ),
            Span::raw("] "),
            Span::styled(padded_name(label, avail), theme.primary_text()),
            Span::styled(format!(" {bar} "), color),
            Span::styled(format!("{total:>number_width$}"), theme.number()),
            Span::styled(format!(" {sess_pct:>5}"), theme.percentage()),
        ]));
    }
    lines.push(Line::raw(""));

    for (label, value) in [
        ("INPUT", row.tokens.input_total),
        ("Uncached", row.tokens.input_uncached),
        ("Cache read", row.tokens.cache_read),
        ("Cache write", row.tokens.cache_write),
        ("OUTPUT", row.tokens.output_total),
    ] {
        lines.push(Line::styled(
            format!("{label} {value}"),
            theme.primary_text(),
        ));
    }
    lines.push(Line::styled(
        format!(
            "REASONING {}{}",
            row.tokens.reasoning_known,
            if row.tokens.reasoning_has_unknown {
                "+ (some unknown)"
            } else {
                ""
            }
        ),
        theme.reasoning(),
    ));

    lines.push(Line::raw(""));
    lines.push(Line::styled("Effort Breakdown", theme.title()));
    for effort in &row.efforts {
        let label = effort
            .effort
            .as_ref()
            .map(|e| e.label())
            .unwrap_or_else(|| "none".into());
        let eff_pct = format::percentage(effort.tokens.total_tokens, row.tokens.total_tokens);
        let reason = format::reasoning(
            effort.tokens.reasoning_known,
            effort.tokens.reasoning_has_unknown,
        );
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
            Span::styled(format!("{:>6}", eff_pct), theme.percentage()),
            Span::raw("   reasoning "),
            Span::styled(format!("{:>8}", reason), theme.reasoning()),
        ]));
        if breakdown {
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

fn format_client_tags(clients: &[Client]) -> String {
    let tags = clients
        .iter()
        .map(|c| match c {
            Client::Codex => "C",
            Client::Gjc => "G",
            Client::OpenCode => "O",
            Client::Claude => "A",
        })
        .collect::<Vec<_>>()
        .join("/");
    format!("[{tags}]")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn list_hits_exclude_titles_headers_and_partial_items() {
        let area = Rect::new(2, 9, 37, 7);
        assert_eq!(row_at(area, 9), None);
        assert_eq!(row_at(area, 10), None);
        assert_eq!(row_at(area, 11), Some(0));
        assert_eq!(row_at(area, 14), Some(3));
        assert_eq!(row_at(area, 15), None);
        let tall = Rect::new(2, 9, 37, 10);
        assert_eq!(row_at(tall, 12), Some(0));
        assert_eq!(row_at(tall, 13), Some(1));
        assert_eq!(row_at(tall, 16), Some(2));
        assert_eq!(row_at(tall, 17), None);
        assert_eq!(row_at(tall, 18), None);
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
        assert_eq!(strip.spans[1], Span::styled("████", theme.series(1)));
        assert_eq!(
            share_strip(&app.model_rows[..1], u64::MAX, 10, &theme).to_string(),
            "███░░░░░░░"
        );
        assert_eq!(
            share_strip(&app.model_rows, 0, 4, &theme).to_string(),
            "░░░░"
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

            for expected in [
                "MODEL SHARE",
                "Daily Trend",
                "Tokens Share",
                "Top Sessions",
                "▶ day-unknown",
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
            .skip(7)
            .flat_map(|row| row[..37].iter().map(|cell| cell.symbol()))
            .collect();
        assert!(
            table.contains("Model ") && table.contains("▶ day-"),
            "{table}"
        );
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
