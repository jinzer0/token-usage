mod comparison;
pub use comparison::{comparison_at, render_comparison};

use crate::domain::TokenStats;
use crate::ui::{
    app::{App, PaneFocus},
    format,
    theme::Theme,
};
use chrono::NaiveDate;
use ratatui::{
    Frame,
    layout::{Margin, Position, Rect},
    style::Style,
    text::{Line, Span},
    widgets::{Block, List, ListItem},
};

pub fn render(frame: &mut Frame<'_>, area: Rect, app: &mut App, theme: &Theme) {
    if area.width >= 80 {
        render_timeline(frame, area, app, theme);
        return;
    }
    let selected = app.selected_date_position();
    let focused = app.focus == PaneFocus::Dates;
    let items = (0..app.visible_dates.len())
        .filter_map(|position| {
            compact_item(
                app,
                position,
                selected == Some(position),
                area.width.saturating_sub(2) as usize,
                theme,
            )
        })
        .collect::<Vec<_>>();
    let inner = area.inner(Margin::new(1, 1));
    if inner.is_empty() {
        return;
    }
    frame.render_widget(
        Line::styled(
            scope_title(app),
            if focused {
                theme.focused_title()
            } else {
                theme.title()
            },
        ),
        Rect::new(inner.x, area.y, inner.width, 1),
    );
    frame.render_widget(
        Line::styled("Δ prev usage day", theme.muted_text()),
        Rect::new(inner.x, inner.bottom(), inner.width, 1),
    );
    let mut list = List::new(items);
    if focused {
        list = list.highlight_style(theme.selection(true));
    }
    frame.render_stateful_widget(list, inner, &mut app.date_list_state);
}

fn scope_title(app: &App) -> &'static str {
    if app.pinned_session.is_some() {
        "Dates · Pinned"
    } else {
        "Dates · All sessions"
    }
}

fn compact_count(value: u64) -> String {
    let amount = format::token_count(value);
    if amount.len() > 7 {
        format!("{value:.2e}")
    } else {
        amount
    }
}

fn delta(
    app: &App,
    position: usize,
    total: u64,
    theme: &Theme,
    count: fn(u64) -> String,
) -> Option<(String, Style)> {
    let index = app.visible_dates[position];
    app.snapshot.dates[index].day?;
    let previous = *app.visible_dates.get(position + 1)?;
    app.snapshot.dates[previous].day?;
    let previous = app.date_tokens(previous)?;
    let delta = i128::from(total) - i128::from(previous.total_tokens);
    let magnitude = delta.unsigned_abs() as u64;
    let (text, style) = if delta > 0 {
        (format!("+{}", count(magnitude)), theme.delta_positive())
    } else if delta < 0 {
        (format!("-{}", count(magnitude)), theme.delta_negative())
    } else {
        ("+0".into(), theme.muted_text())
    };
    Some((text, style))
}

fn compact_item(
    app: &App,
    position: usize,
    selected: bool,
    inner_width: usize,
    theme: &Theme,
) -> Option<ListItem<'static>> {
    let pinned = app.pinned_session.is_some();
    let focused = app.focus == PaneFocus::Dates;
    let index = app.visible_dates[position];
    let date = app.snapshot.dates.get(index)?;
    let tokens = app.date_tokens(index)?;
    let label = date
        .day
        .map(|day| day.to_string())
        .unwrap_or_else(|| "Unknown date".into());

    let row_style = if selected {
        theme.selection(focused)
    } else {
        theme.primary_text()
    };
    let mut lines = vec![Line::styled(
        format!("{} {}", if selected { "›" } else { " " }, label),
        row_style,
    )];

    let total_str = format::token_count(tokens.total_tokens);
    let delta_info = delta(
        app,
        position,
        tokens.total_tokens,
        theme,
        format::token_count,
    );
    if let Some((delta_str, delta_style)) = delta_info {
        let two_space_len =
            2 + format::display_width(&total_str) + 2 + format::display_width(&delta_str);
        let one_space_len =
            2 + format::display_width(&total_str) + 1 + format::display_width(&delta_str);
        let effective_delta_style = if selected && focused {
            row_style
        } else {
            delta_style
        };
        if two_space_len <= inner_width {
            lines.push(Line::from(vec![
                Span::styled(format!("  {total_str}  "), row_style),
                Span::styled(delta_str, effective_delta_style),
            ]));
        } else if one_space_len <= inner_width {
            lines.push(Line::from(vec![
                Span::styled(format!("  {total_str} "), row_style),
                Span::styled(delta_str, effective_delta_style),
            ]));
        } else {
            lines.push(Line::styled(format!("  {total_str}"), row_style));
            lines.push(Line::styled(
                format!("  {delta_str}"),
                effective_delta_style,
            ));
        }
    } else {
        lines.push(Line::styled(format!("  {total_str}"), row_style));
    }

    if pinned {
        let all_total = app
            .client_date_tokens(index)
            .map(|t| t.total_tokens)
            .unwrap_or(date.tokens.total_tokens);
        lines.push(Line::styled(
            format!("  all {}", format::token_count(all_total)),
            if selected && focused {
                row_style
            } else {
                theme.muted_text()
            },
        ));
    }
    Some(ListItem::new(lines))
}

fn timeline_areas(area: Rect) -> (Rect, Option<Rect>) {
    if area.width < 110 || area.height < 10 {
        return (area, None);
    }
    let width = if area.width >= 124 { 40 } else { 28 };
    (
        Rect {
            width: area.width - width - 2,
            ..area
        },
        Some(Rect::new(
            area.right() - width - 2,
            area.y,
            width,
            area.height,
        )),
    )
}

fn calendar_end(app: &App) -> Option<NaiveDate> {
    let newest = app
        .visible_dates
        .first()
        .and_then(|&i| app.snapshot.dates[i].day)?;
    Some(if app.period_filter == crate::ui::app::PeriodFilter::All {
        newest
    } else {
        app.trend_today
    })
}

fn calendar_date_at(app: &App, calendar: Rect, point: Position) -> Option<usize> {
    let end = calendar_end(app)?;
    let day = super::overview::calendar_day(calendar, end, point)?;
    app.visible_dates
        .binary_search_by(|&i| Some(day).cmp(&app.snapshot.dates[i].day))
        .ok()
}

// Cache writes are included in new input. Reasoning is already part of output.
fn breakdown(tokens: &TokenStats) -> Option<[u64; 3]> {
    if !tokens.valid_cache_input()
        || tokens.input_total.checked_add(tokens.output_total)? != tokens.total_tokens
    {
        return None;
    }
    Some([
        tokens.cache_read,
        tokens.input_total.checked_sub(tokens.cache_read)?,
        tokens.output_total,
    ])
}

// The data is newest first. Keep the selection near the middle until an end is reached.
fn date_window(app: &App, capacity: usize) -> std::ops::Range<usize> {
    let count = app.visible_dates.len().min(capacity);
    let start = app
        .selected_date_position()
        .unwrap_or_default()
        .saturating_sub(count / 2)
        .min(app.visible_dates.len() - count);
    start..start + count
}

fn columns(app: &App, area: Rect) -> impl Iterator<Item = (usize, Rect)> {
    let area = area.inner(Margin::new(2, 0));
    // Leave room for a selection marker, MM/DD and space between columns.
    let dates = date_window(app, usize::from(area.width / 10));
    let count = dates.len();
    dates.rev().enumerate().map(move |(i, pos)| {
        let x = |j| area.x + (usize::from(area.width) * j / count) as u16;
        (
            pos,
            Rect::new(
                x(i),
                area.y.saturating_add(1),
                x(i + 1) - x(i),
                area.height.saturating_sub(2),
            ),
        )
    })
}

fn stacked_bars(area: Rect, tokens: impl Iterator<Item = TokenStats>) -> bool {
    if area.height < 8 {
        return false;
    }
    let mut positive = false;
    for value in tokens {
        if breakdown(&value).is_none() {
            return false;
        }
        positive |= value.total_tokens > 0;
    }
    positive
}

pub(crate) fn date_at(app: &App, area: Rect, col: u16, row: u16) -> Option<usize> {
    let point = Position::new(col, row);
    if area.width >= 80 {
        if area.height < 5 {
            return None;
        }
        let (area, calendar) = timeline_areas(area);
        if let Some(calendar) = calendar
            && calendar.contains(point)
        {
            return calendar_date_at(app, calendar, point);
        }
        if row == area.y + 1
            && stacked_bars(
                area,
                columns(app, area).filter_map(|(pos, _)| app.date_tokens(app.visible_dates[pos])),
            )
        {
            return None;
        }
        return columns(app, area)
            .find(|(_, rect)| rect.contains(point))
            .map(|(pos, _)| pos);
    }
    let inner = area.inner(Margin::new(1, 1));
    if !inner.contains(point) {
        return None;
    }
    let mut end = usize::from(inner.y);
    for pos in app.date_list_state.offset()..app.visible_dates.len() {
        let item = compact_item(app, pos, false, inner.width as usize, &Theme::default())?;
        end += item.height();
        if end > usize::from(inner.bottom()) {
            break; // List hides items that cannot fit in full.
        }
        if usize::from(row) < end {
            return Some(pos);
        }
    }
    None
}

fn render_timeline(frame: &mut Frame<'_>, area: Rect, app: &App, theme: &Theme) {
    if area.height < 5 {
        return;
    }
    let selected = app.selected_date_position();
    let focused = app.focus == PaneFocus::Dates;
    let (area, calendar) = timeline_areas(area);
    if let Some(calendar) = calendar
        && let Some(end) = calendar_end(app)
    {
        super::overview::calendar(frame, calendar, app, end, theme);
    }
    let days: Vec<_> = columns(app, area)
        .filter_map(|(pos, rect)| {
            let index = app.visible_dates[pos];
            Some((pos, rect, app.date_tokens(index)?))
        })
        .collect();
    let peak = days
        .iter()
        .map(|(_, _, n)| n.total_tokens)
        .max()
        .unwrap_or(0);
    let total = days
        .iter()
        .fold(0u64, |sum, (_, _, n)| sum.saturating_add(n.total_tokens));
    let area = area.inner(Margin::new(2, 0));
    let top = Rect::new(area.x, area.y, area.width, 1);
    let mut heading = Line::from(Span::styled(
        scope_title(app),
        if focused {
            theme.focused_title()
        } else {
            theme.title()
        },
    ));
    let totals = Line::from(vec![
        Span::styled(
            format!("{} of {} shown  ·  ", days.len(), app.visible_dates.len()),
            theme.muted_text(),
        ),
        Span::styled(
            format!("{} tokens", format::token_count(total)),
            theme.number(),
        ),
    ]);
    let period = app.period_filter.label();
    let period = if period == "All" { "All time" } else { &period };
    let subtitle = format!("  Daily tokens · {period}");
    if heading.width() + format::display_width(&subtitle) + 2 + totals.width()
        <= usize::from(area.width)
    {
        heading.push_span(Span::styled(subtitle, theme.muted_text()));
    }
    frame.render_widget(heading, top);
    frame.render_widget(totals.right_aligned(), top);

    // Use a common baseline even when the remainder gives some dates an extra cell.
    let column_width = usize::from(area.width) / days.len().max(1);
    let bar_width = (column_width / 4).clamp(2, 3);
    let inline_weekday = column_width >= 13;
    let stacked_weekday = !inline_weekday && area.height >= 7;
    let stacked = stacked_bars(area, days.iter().map(|(_, _, tokens)| tokens.clone()));
    if stacked {
        let mut legend = Line::default();
        for (i, title) in ["Cache read", "New input", "Output"]
            .into_iter()
            .enumerate()
        {
            legend.push_span(Span::styled(
                format!(
                    "  {} {title}  ",
                    if theme.monochrome {
                        ["█", "▓", "▒"][i]
                    } else {
                        "━"
                    }
                    .repeat(2)
                ),
                theme.series(i),
            ));
        }
        frame.render_widget(
            legend.centered(),
            Rect::new(area.x, area.y + 1, area.width, 1),
        );
    }
    for (pos, mut rect, tokens) in days {
        let value = tokens.total_tokens;
        if stacked {
            rect.y += 1;
            rect.height -= 1;
        }
        let index = app.visible_dates[pos];
        let date = app.snapshot.dates[index].day;
        let active = selected == Some(pos);
        if active {
            frame.render_widget(
                Block::default().style(theme.band()),
                rect.inner(Margin::new(1, 0)),
            );
        }
        let text = if active {
            theme.selected_row()
        } else {
            theme.header()
        };
        let label = if active {
            theme.selection(focused)
        } else {
            theme.muted_text()
        };
        let row = |y| Rect::new(rect.x, y, rect.width, 1);
        let amount = format::token_count(value);
        let amount = if amount.len() > usize::from(rect.width) {
            format!("{value:.2e}")
        } else {
            amount
        };
        frame.render_widget(Line::styled(amount, text).centered(), row(rect.y));
        let height = rect.height - 2 - u16::from(stacked_weekday);
        let scale = |n: u64| {
            (u128::from(n) * u128::from(height) * 8).div_ceil(u128::from(peak.max(1))) as u16
        };
        let eighths = scale(value);
        let boundaries = [scale(tokens.cache_read), scale(tokens.input_total)];
        let bar_style = if active {
            theme.chart_bar()
        } else {
            theme.series(1)
        };
        for h in 0..height {
            let units = eighths.saturating_sub(h * 8).min(8);
            if units == 0 {
                break;
            }
            let block = [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"][usize::from(units)];
            let (block, style) = if stacked {
                let bottom = h * 8;
                let index = boundaries.partition_point(|&end| end <= bottom);
                let upper = boundaries.partition_point(|&end| end < bottom + units);
                if theme.monochrome {
                    (
                        if units == 8 {
                            ["█", "▓", "▒"][index]
                        } else {
                            block
                        },
                        theme.series(index),
                    )
                } else if upper != index && units == 8 {
                    let lower = boundaries[index] - bottom;
                    (
                        [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇"][lower as usize],
                        theme
                            .series(index)
                            .bg(theme.series(upper).fg.unwrap_or_default()),
                    )
                } else {
                    (
                        block,
                        theme.series(boundaries.partition_point(|&end| end <= bottom + units / 2)),
                    )
                }
            } else {
                (block, bar_style)
            };
            frame.render_widget(
                Line::from(Span::styled(block.repeat(bar_width), style)).centered(),
                row(rect.y + height - h),
            );
        }
        if stacked_weekday && let Some(day) = date {
            frame.render_widget(
                Line::styled(day.format("%a").to_string(), text).centered(),
                row(rect.bottom() - 2),
            );
        }
        let short = date
            .map(|d| {
                d.format(if inline_weekday { "%m/%d %a" } else { "%m/%d" })
                    .to_string()
            })
            .unwrap_or_else(|| "Unknown".into());
        let marker = if active { "› " } else { "  " };
        frame.render_widget(
            Line::styled(format!("{marker}{short}  "), label).centered(),
            row(rect.bottom() - 1),
        );

        if active {
            let bottom = Rect::new(area.x, area.bottom() - 1, area.width, 1);
            render_summary(frame, bottom, app, theme, pos, value);
        }
    }
}

fn render_summary(
    frame: &mut Frame<'_>,
    bottom: Rect,
    app: &App,
    theme: &Theme,
    pos: usize,
    value: u64,
) {
    let index = app.visible_dates[pos];
    let date = app.snapshot.dates[index].day;
    let day = date
        .map(|d| d.to_string())
        .unwrap_or_else(|| "Unknown date".into());
    let all = app
        .pinned_session
        .as_ref()
        .and_then(|_| app.client_date_tokens(index))
        .map(|all| format!("  all {}", format::token_count(all.total_tokens)))
        .unwrap_or_default();
    let amount = format::token_count(value);
    let mut summary = vec![
        Span::styled(format!("{day}  "), theme.selected_row()),
        Span::styled(&amount, theme.number()),
    ];
    let change = delta(app, pos, value, theme, compact_count);
    let used = 2
        + day.len()
        + amount.len()
        + all.len()
        + change.as_ref().map_or(0, |(change, _)| 1 + change.len());
    let free = usize::from(bottom.width).saturating_sub(used);
    let comparison = " vs prev usage day";
    if free >= comparison.len() + " tokens".len() || change.is_none() {
        summary.push(Span::styled(" tokens", theme.number()));
    }
    if let Some((change, style)) = change {
        summary.push(Span::styled(format!(" {change}"), style));
        summary.push(Span::styled(
            if free >= comparison.len() {
                comparison
            } else {
                " vs prev"
            },
            theme.header(),
        ));
    }
    summary.push(Span::styled(all, theme.header()));
    let summary = Line::from(summary);
    let count = app.filtered_sessions.len();
    let sessions = format!("{count} session{}", if count == 1 { "" } else { "s" });
    if summary.width() + 2 + sessions.len() <= usize::from(bottom.width) {
        frame.render_widget(
            Line::styled(sessions, theme.header()).right_aligned(),
            bottom,
        );
    }
    frame.render_widget(summary, bottom);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::app::ViewTab;
    use ratatui::{Terminal, backend::TestBackend};

    fn screen(app: &mut App, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| render(frame, frame.area(), app, &Theme::default()))
            .unwrap();
        terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect()
    }

    #[test]
    fn timeline_selects_usage_days_and_skips_unknown_deltas() {
        let mut app = App::new(crate::ui::app::daily_test_snapshot([true; 3]));
        app.open_session_dates();
        let text = screen(&mut app, 80, 5);
        for part in [
            "Dates · Pinned",
            "› 03/11",
            "+200 vs prev usage day",
            "all 300",
            "1 session",
            "█",
        ] {
            assert!(text.contains(part), "{part} absent from {text}");
        }
        app.select_date_at(1);
        assert!(!screen(&mut app, 80, 9).contains("vs prev"));
        app.select_date_at(2);
        let text = screen(&mut app, 80, 9);
        assert!(text.contains("Unknown date"));
        assert!(!text.contains("vs prev"));
    }

    #[test]
    fn wide_dates_pair_weekdays_with_labels_and_keep_the_selection_in_scope() {
        let mut app = App::new(crate::ui::app::daily_test_snapshot([true, true, false]));
        app.switch_tab(ViewTab::Dates);
        let text = screen(&mut app, 112, 7);
        assert!(text.contains("Daily tokens · All time"));
        assert!(text.contains("2 of 2 shown  ·  400 tokens"));
        assert!(text.contains("03/10 Tue") && text.contains("› 03/11 Wed"));
        assert!(text.contains("300 tokens +200 vs prev usage day"));
    }

    fn many_dates() -> App {
        let mut snapshot = crate::ui::app::daily_test_snapshot([false, true, false]);
        let base = snapshot.dates[0].clone();
        for n in 1..11 {
            let mut day = base.clone();
            day.day = day.day.map(|d| d - chrono::Duration::days(2 * n));
            snapshot.dates.push(day);
        }
        let mut app = App::new(snapshot);
        app.switch_tab(ViewTab::Dates);
        app
    }

    #[test]
    fn rolling_columns_are_chronological_and_clicks_use_absolute_positions() {
        let mut app = many_dates();
        let area = Rect::new(4, 3, 80, 5);
        for (pos, left, right) in [(0, 6, 0), (5, 8, 2), (10, 10, 4)] {
            app.select_date_at(pos);
            let text = screen(&mut app, 80, 5);
            let first = app.snapshot.dates[app.visible_dates[left]]
                .day
                .unwrap()
                .format("%m/%d")
                .to_string();
            let last = app.snapshot.dates[app.visible_dates[right]]
                .day
                .unwrap()
                .format("%m/%d")
                .to_string();
            assert!(text.find(&first).unwrap() < text.find(&last).unwrap());
            assert_eq!(date_at(&app, area, 6, 4), Some(left));
            assert_eq!(date_at(&app, area, 81, 6), Some(right));
            assert_eq!(date_at(&app, area, 4, 4), None);
            assert_eq!(date_at(&app, area, 83, 6), None);
            assert_eq!(date_at(&app, area, 44, 5), Some(left - 3));
            assert_eq!(date_at(&app, area, 44, 3), None);
            assert_eq!(date_at(&app, area, 44, 7), None);
        }
    }

    #[test]
    fn timeline_uses_remaining_width_after_calendar() {
        let mut app = many_dates();
        for (width, count) in [(80, 7), (100, 9), (140, 9), (160, 11)] {
            let area = Rect::new(0, 0, width, 10);
            let (bars, _) = timeline_areas(area);
            let text = screen(&mut app, width, 10);
            assert!(text.contains(&format!("{count} of 11 shown")));
            assert_eq!(date_at(&app, area, 2, 5), Some(count - 1));
            assert_eq!(date_at(&app, area, bars.right() - 3, 5), Some(0));
        }
    }

    fn comparison_screen(app: &App, area: Rect) -> Vec<String> {
        let mut terminal = Terminal::new(TestBackend::new(area.right(), area.bottom())).unwrap();
        terminal
            .draw(|frame| render_comparison(frame, area, app, &Theme::default()))
            .unwrap();
        let buffer = terminal.backend().buffer();
        (area.y..area.bottom())
            .map(|y| {
                (area.x..area.right())
                    .map(|x| buffer[(x, y)].symbol())
                    .collect()
            })
            .collect()
    }

    #[test]
    fn comparison_follows_selection_and_skips_headings_and_footer() {
        let mut app = many_dates();
        let area = Rect::new(3, 4, 60, 6);
        app.move_date(6);
        let lines = comparison_screen(&app, area);
        assert!(lines[0].contains("5–8 of 11"));
        assert!(lines[4].contains("› 02/27"));
        assert_eq!(comparison_at(&app, area, 5), None);
        assert_eq!(comparison_at(&app, area, 6), Some(4));
        assert_eq!(comparison_at(&app, area, 8), Some(6));
        assert_eq!(comparison_at(&app, area, 10), None);
        app.move_date(4);
        assert_eq!(comparison_at(&app, area, 9), Some(10));
        assert!(comparison_screen(&app, area)[5].contains("› 02/19"));
    }

    #[test]
    fn comparison_sums_pinned_days_and_excludes_unknown_deltas() {
        let mut app = App::new(crate::ui::app::daily_test_snapshot([true; 3]));
        app.open_session_dates();
        let area = Rect::new(0, 0, 96, 9);
        let lines = comparison_screen(&app, area);
        let fields = |i: usize| lines[i].split_whitespace().collect::<Vec<_>>();
        assert!(lines[1].contains("Δ vs last active"));
        assert_eq!(
            fields(2),
            ["›", "03/11", "Wed", "300", "+200", "10", "190", "100"]
        );
        assert_eq!(fields(3), ["03/10", "Tue", "100", "—", "10", "50", "40"]);
        assert_eq!(fields(4), ["Unknown", "700", "—", "10", "390", "300"]);
        assert_eq!(fields(6), ["All", "days", "1.1K", "30", "630", "440"]);
        assert_eq!(comparison_at(&app, area, 6), None);
    }

    #[test]
    fn timeline_scales_zero_and_extreme_totals() {
        for total in [0, u64::MAX] {
            let mut snapshot = crate::ui::app::daily_test_snapshot([true, true, false]);
            for date in &mut snapshot.dates {
                date.tokens.total_tokens = 0;
            }
            snapshot.dates[0].tokens.total_tokens = total;
            let mut app = App::new(snapshot);
            app.switch_tab(ViewTab::Dates);
            let text = screen(&mut app, 80, 9);
            assert_eq!(text.contains('█'), total > 0);
            assert!(!text.contains("████") && !text.contains('░'));
            assert!(text.contains(&format::token_count(total)));
        }
    }

    #[test]
    fn compact_clicks_follow_pinned_lines_and_list_offset() {
        let mut app = App::new(crate::ui::app::daily_test_snapshot([true; 3]));
        app.open_session_dates();
        let area = Rect::new(1, 2, 24, 8);
        screen(&mut app, 24, 8);
        assert_eq!(date_at(&app, area, 2, 5), Some(0));
        assert_eq!(date_at(&app, area, 2, 6), Some(1));
        assert_eq!(date_at(&app, Rect::new(1, 2, 24, 9), 2, 9), None);
        app.select_date_at(2);
        screen(&mut app, 24, 8);
        assert_eq!(date_at(&app, area, 2, 3), Some(1));
        assert_eq!(date_at(&app, area, 2, 8), Some(2));
        assert_eq!(date_at(&app, area, 1, 8), None);
    }

    #[test]
    fn renders_compact_colored_deltas_and_focus_highlight() {
        let mut app = App::new(crate::ui::app::daily_test_snapshot([true; 3]));
        app.switch_tab(ViewTab::Dates);
        app.focus = PaneFocus::Dates;
        let mut terminal = Terminal::new(TestBackend::new(24, 12)).unwrap();
        terminal
            .draw(|frame| render(frame, frame.area(), &mut app, &Theme::default()))
            .unwrap();
        let buf = terminal.backend().buffer();
        let text: String = buf.content().iter().map(|c| c.symbol()).collect();
        assert!(text.contains("2026-03-11"));
        assert!(text.contains("300"));
        assert!(text.contains("+200"));
        assert!(text.contains("Δ prev usage day"));

        let theme = Theme::default();
        let selected_cell = &buf[(1, 1)];
        assert_eq!(Some(selected_cell.fg), theme.selected_row_focused().fg);
        assert_eq!(Some(selected_cell.bg), theme.selected_row_focused().bg);

        app.focus = PaneFocus::Sessions;
        terminal
            .draw(|frame| render(frame, frame.area(), &mut app, &Theme::default()))
            .unwrap();
        let row2: String = (0..24)
            .map(|x| terminal.backend().buffer()[(x, 2)].symbol())
            .collect();
        let plus_x = row2.find("+200").expect("delta on same line");
        assert_eq!(
            Some(terminal.backend().buffer()[(plus_x as u16, 2)].fg),
            theme.delta_positive().fg
        );
    }

    #[test]
    fn roomy_dates_keep_calendar_clicks_distinct_from_bars() {
        let mut app = App::new(crate::ui::app::daily_test_snapshot([true; 3]));
        app.switch_tab(ViewTab::Dates);
        for width in [110, 124] {
            let area = Rect::new(3, 2, width, 10);
            let text = screen(&mut app, width, 10);
            for label in ["Cache read", "New input", "Output", "Activity", "› 03/11"] {
                assert!(text.contains(label), "missing {label} in {text}");
            }
            let (bars, calendar) = timeline_areas(area);
            let calendar = calendar.unwrap();
            let x = calendar.right() - (calendar.width - 4) / 12;
            assert_eq!(date_at(&app, area, x, calendar.y + 4), Some(0));
            assert_eq!(date_at(&app, area, x, calendar.y + 3), Some(1));
            assert_eq!(date_at(&app, area, x, calendar.y + 2), None);
            assert_eq!(date_at(&app, area, bars.x + 3, bars.y + 1), None);
            assert_eq!(date_at(&app, area, bars.x + 3, bars.y + 4), Some(2));
            assert_eq!(date_at(&app, area, bars.right() - 3, bars.y + 4), Some(0));
        }
    }

    #[test]
    fn breakdown_includes_writes_once_and_rejects_inconsistent_totals() {
        let mut tokens = TokenStats {
            cache_read: 60,
            cache_write: 10,
            input_uncached: 20,
            input_total: 90,
            output_total: 10,
            total_tokens: 100,
            ..Default::default()
        };
        assert_eq!(breakdown(&tokens), Some([60, 30, 10]));
        tokens.cache_read = 91;
        assert_eq!(breakdown(&tokens), None);
        tokens.input_total = u64::MAX;
        assert_eq!(breakdown(&tokens), None);
    }

    #[test]
    fn stacked_bars_color_only_the_bar_cells() {
        let mut terminal = Terminal::new(TestBackend::new(120, 11)).unwrap();
        let mut app = App::new(crate::ui::app::daily_test_snapshot([true, true, false]));
        app.switch_tab(ViewTab::Dates);
        let mut theme = Theme::detect();
        theme.monochrome = false;
        terminal
            .draw(|f| render(f, f.area(), &mut app, &theme))
            .unwrap();
        let buf = terminal.backend().buffer();
        let mut mixed = false;
        for y in 3..8 {
            for x in 2..88 {
                let cell = &buf[(x, y)];
                if Some(cell.bg) == theme.series(1).fg || Some(cell.bg) == theme.series(2).fg {
                    mixed = true;
                    assert_ne!(cell.symbol(), " ", "background spill at {x},{y}");
                }
            }
        }
        assert!(mixed);
    }
}
