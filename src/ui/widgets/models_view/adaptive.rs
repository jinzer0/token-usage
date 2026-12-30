use super::{
    App, Frame, Line, Margin, PeriodFilter, Rect, Span, Theme, chart_values, charts, format, table,
};
use chrono::Days;
use ratatui::style::Modifier;

// The trend follows search, but the ranking's denominator remains the full scope.
// For historical logs end on the last observed day, like the inspector calendar.
pub(super) fn trend(frame: &mut Frame<'_>, area: Rect, app: &App, theme: &Theme) {
    let area = area.inner(Margin::new(2, 0));
    let width = usize::from(area.width);
    let row = |y| Rect::new(area.x, y, area.width, 1);
    let roomy = area.height >= 14;
    let heading = area.y + 1 + u16::from(roomy);
    frame.render_widget(Line::styled("─".repeat(width), theme.border()), row(area.y));
    let Some(last) = app.trend_points.last() else {
        frame.render_widget(
            Line::styled(
                "Daily Trend  /  No dated usage in current filter.",
                theme.muted_text(),
            ),
            row(heading),
        );
        return;
    };
    let end = if app.period_filter == PeriodFilter::All {
        last.day
    } else {
        app.trend_today
    };
    let window = if matches!(
        app.period_filter,
        PeriodFilter::ThirtyDays | PeriodFilter::CustomDays(29..=30)
    ) {
        30
    } else {
        28
    };
    let (mut values, avg) = chart_values(&app.trend_points, app.period_filter, end, window);
    // All-time history can be shorter than the four-week axis. Add leading
    // empty days without changing the average for the actual filter.
    if app.period_filter == PeriodFilter::All && values.len() < 28 {
        let padding = 28 - values.len();
        values.resize(28, 0);
        values.rotate_right(padding);
    }
    let days = values.len();
    let Some((peak_ix, &peak)) = values.iter().enumerate().max_by_key(|(_, v)| *v) else {
        return;
    };
    let date = |i: usize| {
        end.checked_sub_days(Days::new((days - 1 - i) as u64))
            .unwrap_or(chrono::NaiveDate::MIN)
    };
    let scope = if app.search.query.is_empty() {
        "All models"
    } else {
        "Matching models"
    };
    let range = format!(
        "{} – {}  ·  {days}d",
        date(0).format("%m/%d"),
        end.format("%m/%d")
    );
    frame.render_widget(
        table::heading(
            &format!("Daily Trend  /  {scope}"),
            &range,
            &[],
            width,
            false,
            theme,
        ),
        row(heading),
    );

    let top = heading + 1 + u16::from(roomy);
    let axis = area.bottom() - 2 - 2 * u16::from(roomy);
    let height = usize::from(axis - top);
    // Use integral ticks for small counts, with rounded steps for large ones.
    let ticks = height.min(peak.clamp(1, 10) as usize);
    let step = peak.max(1).div_ceil(ticks as u64);
    let unit = 10u64.pow(step.ilog10());
    let step = step
        .div_ceil(unit)
        .saturating_mul(unit)
        .min(u64::MAX / ticks as u64);
    let ceiling = (step * ticks as u64).max(peak);
    let gutter = format::token_count(ceiling).len().max(5) + 1;
    let plot = width - gutter;
    for tick in 1..=ticks {
        let y = axis - (height * tick / ticks) as u16;
        let label = format::token_count(step.saturating_mul(tick as u64));
        frame.render_widget(
            Line::from(vec![
                Span::styled(format!("{label:<gutter$}"), theme.muted_text()),
                Span::styled("┄".repeat(plot), theme.border()),
            ]),
            row(y),
        );
    }
    let bar_width = (plot / days).saturating_sub(1).clamp(1, 6);
    let mut label_end = 0;
    for (i, &value) in values.iter().enumerate() {
        let center = gutter + (2 * i + 1) * plot / (2 * days);
        let latest = i + 1 == days;
        let style = if latest {
            theme.bar_full()
        } else if i == peak_ix {
            theme.series(1)
        } else {
            theme.muted_text()
        };
        let units = ((u128::from(value) * (8 * height) as u128) / u128::from(ceiling)) as usize;
        for j in 0..units.max(usize::from(value > 0)).div_ceil(8) {
            let block = ["▁", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"][(units - j * 8).min(8)];
            let rect = Rect::new(
                area.x + (center - bar_width / 2) as u16,
                axis - 1 - j as u16,
                bar_width as u16,
                1,
            );
            frame.render_widget(Line::styled(block.repeat(bar_width), style), rect);
        }
        let x = center.saturating_sub(2).min(width - 5);
        if latest
            || (i % (if days > 7 { 7 } else { 1 }) == 0 && x >= label_end && x + 6 <= width - 5)
        {
            let label = date(i).format("%m/%d").to_string();
            frame.render_widget(
                Line::styled(
                    label,
                    if latest {
                        theme.bar_full()
                    } else {
                        theme.muted_text()
                    },
                ),
                Rect::new(area.x + x as u16, axis, 5, 1),
            );
            label_end = x + 6;
        }
    }
    let active = app
        .trend_points
        .iter()
        .rev()
        .take_while(|p| p.day >= date(0))
        .filter(|p| p.day <= end)
        .count();
    let period_peak = app
        .trend_points
        .iter()
        .max_by_key(|point| point.tokens)
        .unwrap_or(last);
    let mut metrics = Line::from(vec![
        Span::styled(
            format!(
                "peak {} {}",
                period_peak.day,
                format::token_count(period_peak.tokens)
            ),
            theme.series(1).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!(
                "   Latest {} {}",
                end.format("%m/%d"),
                format::token_count(values[days - 1])
            ),
            theme.selected_row(),
        ),
    ]);
    for metric in [
        format!("period avg {}/d", format::token_count(avg)),
        format!("{active} active days"),
    ] {
        if metrics.width() + metric.len() + 3 <= width {
            metrics.push_span(Span::styled(format!("   {metric}"), theme.muted_text()));
        }
    }
    frame.render_widget(metrics, row(area.bottom() - 1 - u16::from(roomy)));
}

pub(super) fn mix(
    lines: &mut Vec<Line<'static>>,
    row: &super::ModelAggregateRow,
    theme: &Theme,
    width: usize,
) {
    let t = &row.tokens;
    let total = t.total_tokens;
    if total == 0
        || !t.valid_cache_input()
        || t.input_total.checked_add(t.output_total) != Some(total)
        || t.input_uncached
            .checked_add(t.cache_read)
            .and_then(|n| n.checked_add(t.cache_write))
            != Some(t.input_total)
    {
        lines.push(Line::default());
        super::push_components(lines, row, theme, width);
        return;
    }
    let parts = [
        ("Cache read", t.cache_read),
        ("Uncached", t.input_uncached),
        ("Output", t.output_total),
        ("Cache write", t.cache_write),
    ];
    lines.push(Line::default());
    let parts = &parts[..if t.cache_write == 0 { 3 } else { 4 }];
    charts::token_mix(lines, parts, total, width, theme);
    let input = format::with_commas(t.input_total);
    let reason = format!(
        "{}{}",
        format::with_commas(t.reasoning_known),
        if t.reasoning_has_unknown {
            "+ (some unknown)"
        } else {
            ""
        }
    );
    for (label, amount) in [("Input", input), ("Reasoning within output", reason)] {
        lines.push(Line::from(vec![
            Span::styled(label, theme.muted_text()),
            Span::styled(
                format::pad_left(
                    &amount,
                    width.saturating_sub(label.len()).max(amount.len() + 1),
                ),
                theme.number(),
            ),
        ]));
    }
}
