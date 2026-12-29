use crate::ui::{app::App, format, theme::Theme};
use chrono::NaiveDate;
use ratatui::{
    Frame,
    layout::Rect,
    text::{Line, Span},
};
use tui_chart::{Canvas, Marker};

pub(super) fn precise_percentage(part: u64, total: u64) -> String {
    if total == 0 || part == 0 {
        return "0.00%".into();
    }
    let pct = part as f64 * 100.0 / total as f64;
    if pct < 0.01 {
        "<0.01%".into()
    } else if part < total && pct >= 99.995 {
        ">99.99%".into()
    } else {
        format!("{pct:.2}%")
    }
}

pub(super) fn share_bar(
    line: &mut Line<'static>,
    value: u64,
    total: u64,
    width: usize,
    index: usize,
    theme: &Theme,
) {
    let filled = if total == 0 {
        0
    } else {
        ((u128::from(value.min(total)) * width as u128 + u128::from(total / 2)) / u128::from(total))
            as usize
    };
    let mark = if value > 0 && total > 0 && filled == 0 && width > 0 {
        "▏".into()
    } else {
        theme.series_mark(index).repeat(filled)
    };
    let rest = width - format::display_width(&mark);
    line.push_span(Span::styled(mark, theme.series(index)));
    line.push_span(Span::styled("─".repeat(rest), theme.border()));
}

/// Each part must be disjoint and belong to this total. Reasoning is
/// included in output and is reported separately by both inspectors.
pub(super) fn token_mix(
    lines: &mut Vec<Line<'static>>,
    parts: &[(&str, u64)],
    total: u64,
    width: usize,
    theme: &Theme,
) {
    let tokens = format::with_commas(total).len().max(9);
    let bar = width.saturating_sub(12 + tokens + 9).min(24);
    let gap = width.saturating_sub(12 + bar + tokens + 8).max(1);
    lines.push(Line::from(vec![
        Span::styled("Token mix", theme.selected_row()),
        Span::styled(
            format!("{:>pad$}   Share", "Tokens", pad = width.saturating_sub(17)),
            theme.muted_text(),
        ),
    ]));
    for (i, &(label, value)) in parts.iter().enumerate() {
        let mut line = Line::styled(format!("{label:<12}"), theme.primary_text());
        share_bar(&mut line, value, total, bar, i, theme);
        line.push_span(Span::styled(
            format!("{:>pad$}", format::with_commas(value), pad = tokens + gap),
            theme.title(),
        ));
        line.push_span(Span::styled(
            format!(" {:>7}", precise_percentage(value, total)),
            theme.series(i),
        ));
        lines.push(line);
    }
}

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
                let mark = theme.series_mark(index);
                line.push_span(Span::styled(mark.repeat(end - used), theme.series(index)));
                used = end;
            }
        }
    }
    if used < width {
        line.push_span(Span::styled("─".repeat(width - used), theme.border()));
    }
    line
}

pub(super) fn trend(frame: &mut Frame<'_>, area: Rect, values: &[u64], theme: &Theme) {
    if values.len() < 2 || area.is_empty() {
        return;
    }
    let mut canvas = Canvas::new(area.width, area.height, Marker::Braille);
    let peak = values.iter().copied().max().unwrap_or_default().max(1) as f64;
    let floor = values.iter().copied().min().unwrap_or_default() as f64 * 0.86;
    let right = canvas.px_w() - 1;
    let bottom = canvas.px_h() - 1;
    let trace = theme.bar_full().fg.unwrap_or_default();
    let shade = theme.border().fg.unwrap_or_default();
    let point = |i: usize| {
        let x = i as f64 * right as f64 / (values.len() - 1) as f64;
        let y = (peak - values[i] as f64) * bottom as f64 / (peak - floor);
        (x.round() as i32, y.round() as i32)
    };
    for i in 1..values.len() {
        let (x0, y0) = point(i - 1);
        let (x1, y1) = point(i);
        // Stipple only complete cells below the trace. A braille cell has
        // one foreground color, so sharing it would obscure the contour.
        for x in x0..x1 {
            let y = y0 + (y1 - y0) * (x - x0) / (x1 - x0);
            for row in (y / 4 + 1)..i32::from(area.height) {
                canvas.set(x, row * 4 + (x % 2) * 2, shade);
            }
        }
        canvas.line(x0, y0, x1, y1, trace);
    }
    canvas.render(frame.buffer_mut(), area);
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
    let days = app.recent_days();
    let start = days.first()?;
    let end = days.last()?;
    let values: Vec<_> = days.iter().copied().map(tokens).collect();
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

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn trend_spans_the_plot_with_separate_contour_and_fill() {
        let theme = Theme::default();
        let mut terminal = Terminal::new(TestBackend::new(31, 3)).unwrap();
        terminal
            .draw(|frame| trend(frame, frame.area(), &[0, 100, 0], &theme))
            .unwrap();
        let buf = terminal.backend().buffer();
        assert_eq!(Some(buf[(0, 2)].fg), theme.bar_full().fg);
        assert_eq!(Some(buf[(15, 0)].fg), theme.bar_full().fg);
        assert_eq!(Some(buf[(15, 2)].fg), theme.border().fg);
        assert_ne!(buf[(15, 2)].symbol(), " ");
        assert_eq!(Some(buf[(30, 2)].fg), theme.bar_full().fg);
        assert_eq!(buf[(0, 0)].symbol(), " ");
    }
}
