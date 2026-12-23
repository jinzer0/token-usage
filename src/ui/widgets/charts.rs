use crate::ui::{
    app::{App, PeriodFilter},
    theme::Theme,
};
use chrono::{Days, NaiveDate};
use ratatui::text::{Line, Span};

// Round cumulative boundaries so the segments fill exactly the represented share.
pub(super) fn share_strip(
    parts: impl Iterator<Item = u64>,
    total: u64,
    width: usize,
    theme: &Theme,
) -> Line<'static> {
    let mut line = Line::default();
    let mut used = 0;
    let mut cumulative = 0u64;
    if total > 0 {
        for (index, part) in parts.enumerate() {
            cumulative = cumulative.saturating_add(part).min(total);
            let end = ((u128::from(cumulative) * width as u128 + u128::from(total / 2))
                / u128::from(total)) as usize;
            if end > used {
                line.push_span(Span::styled("█".repeat(end - used), theme.series(index)));
                used = end;
            }
        }
    }
    if used < width {
        line.push_span(Span::styled("░".repeat(width - used), theme.border()));
    }
    line
}

pub(super) fn spark(values: &[u64]) -> String {
    let peak = values.iter().copied().max().unwrap_or_default().max(1);
    let levels = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    values
        .iter()
        .map(|&v| {
            if v == 0 {
                '·'
            } else {
                levels[(u128::from(v) * 7 / u128::from(peak)) as usize]
            }
        })
        .collect()
}

// All selections use the same calendar window, so days line up while browsing.
pub(super) fn daily_title(
    app: &App,
    theme: &Theme,
    tokens: impl Fn(NaiveDate) -> u64,
) -> Option<Line<'static>> {
    let end = match app.period_filter {
        PeriodFilter::All => app.trend_points.last()?.day,
        _ => app.trend_today,
    };
    let days = match app.period_filter {
        PeriodFilter::Today => 1,
        PeriodFilter::CustomDays(n) => n.min(7),
        _ => 7,
    };
    let start = end.checked_sub_days(Days::new(u64::from(days.saturating_sub(1))))?;
    let values: Vec<_> = start.iter_days().take(days as usize).map(tokens).collect();
    Some(
        Line::from(vec![
            Span::styled(
                format!(" {}–{} ", start.format("%m/%d"), end.format("%m/%d")),
                theme.muted_text(),
            ),
            Span::styled(format!("{} ", spark(&values)), theme.bar_full()),
        ])
        .right_aligned(),
    )
}
