//! Shared geometry for the session and model tables, including mouse hit testing.
use crate::ui::{format, theme::Theme};
use chrono::NaiveDate;
use ratatui::{
    Frame,
    layout::{Margin, Rect},
    text::{Line, Span},
    widgets::ListState,
};

const HEADER_ROWS: u16 = 2;

pub(super) fn body(area: Rect) -> Rect {
    let gutter = if area.width >= 44 { 2 } else { 1 };
    let inner = area.inner(Margin::new(gutter, 0));
    Rect::new(
        inner.x,
        inner.y.saturating_add(HEADER_ROWS).min(inner.bottom()),
        inner.width,
        inner.height.saturating_sub(HEADER_ROWS),
    )
}

/// Keep the selected row in view before formatting single-line rows. Store the
/// absolute offset so mouse hits and keyboard navigation agree after a resize.
pub(super) fn visible_rows(
    state: &mut ListState,
    count: usize,
    height: u16,
) -> std::ops::Range<usize> {
    let height = usize::from(height);
    let mut start = state.offset().min(count.saturating_sub(height));
    if let Some(selected) = state.selected().filter(|&index| index < count) {
        start = start
            .min(selected)
            .max((selected + 1).saturating_sub(height));
    }
    *state.offset_mut() = start;
    start..(start + height).min(count)
}

pub(in crate::ui) fn row_at(area: Rect, row: u16) -> Option<usize> {
    let rows = body(area);
    (rows.top()..rows.bottom())
        .contains(&row)
        .then(|| usize::from(row - rows.top()))
}

pub(super) fn render_header(
    frame: &mut Frame<'_>,
    area: Rect,
    title: Line<'static>,
    labels: Line<'static>,
    theme: &Theme,
) {
    let rows = body(area);
    if area.height < HEADER_ROWS || rows.width == 0 {
        return;
    }
    let line = |y| Rect::new(rows.x, y, rows.width, 1);
    frame.render_widget(title, line(area.y));
    let header = line(area.y + 1);
    frame.buffer_mut().set_style(header, theme.column_header());
    frame.render_widget(labels, header);
}

/// Keep the sort visible even when a long search query consumes the heading.
pub(super) fn heading(
    title: &str,
    sort: &str,
    days: &[NaiveDate],
    width: usize,
    focused: bool,
    theme: &Theme,
) -> Line<'static> {
    let available = width.saturating_sub(format::display_width(sort) + 2);
    let mut heading = Line::from(Span::styled(
        format::truncate_ellipsis(title, available),
        if focused {
            theme.focused_title()
        } else {
            theme.title()
        },
    ));
    if let (Some(start), Some(end)) = (days.first(), days.last()) {
        let range = if start == end {
            start.format("%m/%d").to_string()
        } else {
            format!("{}–{}", start.format("%m/%d"), end.format("%m/%d"))
        };
        if available >= heading.width() + format::display_width(&range) + 2 {
            heading.push_span(Span::styled(format!("  {range}"), theme.muted_text()));
        }
    }
    heading.push_span(Span::styled(
        format::pad_left(sort, width.saturating_sub(heading.width())),
        theme.muted_text(),
    ));
    heading
}

fn calendar_line(cells: impl Iterator<Item = Span<'static>>) -> Line<'static> {
    let mut line = Line::default();
    for cell in cells {
        if !line.spans.is_empty() {
            line.push_span(" ");
        }
        line.push_span(cell);
    }
    line
}

pub(super) fn heat_labels(days: &[NaiveDate], width: usize) -> Line<'static> {
    if width == 0 {
        return Line::default();
    }
    calendar_line(days.iter().map(|day| {
        let label = if width == 1 {
            day.format("%a").to_string()[..1].to_owned()
        } else {
            day.format("%d").to_string()
        };
        Span::raw(format!("{label:^width$}"))
    }))
}

/// Each day gets an independent background, even under a selected row.
pub(super) fn heat_row(theme: &Theme, values: &[u64], peak: u64, width: usize) -> Line<'static> {
    if width == 0 {
        return Line::default();
    }
    calendar_line(values.iter().map(|&value| {
        let mark = theme.heat_marker(value, peak);
        Span::styled(format!("{mark:^width$}"), theme.heat(value, peak))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrolling_and_resize_update_the_click_offset() {
        let mut state = ListState::default();
        state.select(Some(99));
        assert_eq!(visible_rows(&mut state, 100, 10), 90..100);
        assert_eq!(state.offset(), 90);
        assert_eq!(visible_rows(&mut state, 100, 25), 75..100);
        state.select(Some(2));
        assert_eq!(visible_rows(&mut state, 100, 25), 2..27);
        assert_eq!(visible_rows(&mut state, 4, 25), 0..4);
        assert_eq!(visible_rows(&mut state, 0, 25), 0..0);
    }

    #[test]
    fn day_labels_match_cell_widths_and_long_queries_keep_sort_visible() {
        let theme = Theme::default();
        let days = [NaiveDate::from_ymd_opt(2026, 12, 28).unwrap(); 7];
        for width in 0..=5 {
            let labels = heat_labels(&days, width);
            let values = heat_row(&theme, &[0, 1, 2, 3, 4, 5, 6], 6, width);
            assert_eq!(values.width(), labels.width());
            assert_eq!(labels.width(), if width == 0 { 0 } else { 7 * width + 6 });
        }
        let line = heading(
            "Sessions /긴검색어테스트",
            "Tokens ↓",
            &days,
            24,
            true,
            &theme,
        );
        assert_eq!(line.width(), 24);
        assert!(line.to_string().ends_with("  Tokens ↓"));
    }

    #[test]
    fn hits_follow_visible_rows_across_breakpoints() {
        for width in [30, 40, 43, 44, 67, 92] {
            let area = Rect::new(3, 4, width, 9);
            let rows = body(area);
            assert_eq!(rows.x, area.x + if width < 44 { 1 } else { 2 });
            assert_eq!(row_at(area, 5), None);
            assert_eq!(row_at(area, rows.y), Some(0));
            assert_eq!(row_at(area, area.bottom() - 1), Some(6));
            assert_eq!(row_at(area, area.bottom()), None);
        }
    }
}
