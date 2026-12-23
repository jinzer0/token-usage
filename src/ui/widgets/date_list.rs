use crate::ui::{
    app::{App, PaneFocus},
    format,
    theme::Theme,
};
use ratatui::{
    Frame,
    layout::{Position, Rect},
    style::Style,
    text::{Line, Span},
    widgets::{Block, Borders, List, ListItem},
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
    let title = scope_title(app);
    let border_style = if focused {
        theme.border_focused()
    } else {
        theme.border()
    };
    let highlight_style = if focused {
        theme.selected_row_focused()
    } else {
        Style::default()
    };

    let list = List::new(items)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(border_style)
                .title(title)
                .title_bottom(Line::from(" Δ prev usage day ").style(theme.muted_text())),
        )
        .highlight_style(highlight_style);
    frame.render_stateful_widget(list, area, &mut app.date_list_state);
}

fn scope_title(app: &App) -> &'static str {
    if app.pinned_session.is_some() {
        "Dates · Pinned"
    } else {
        "Dates · All sessions"
    }
}

fn delta(app: &App, position: usize, total: u64, theme: &Theme) -> Option<(String, Style)> {
    let index = app.visible_dates[position];
    app.snapshot.dates[index].day?;
    let previous = *app.visible_dates.get(position + 1)?;
    app.snapshot.dates[previous].day?;
    let previous = app.date_tokens(previous)?;
    let delta = i128::from(total) - i128::from(previous.total_tokens);
    let magnitude = delta.unsigned_abs() as u64;
    let (text, style) = if delta > 0 {
        (
            format!("+{}", format::token_count(magnitude)),
            theme.delta_positive(),
        )
    } else if delta < 0 {
        (
            format!("-{}", format::token_count(magnitude)),
            theme.delta_negative(),
        )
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
    let focused_row_style = theme.selected_row_focused();
    let index = app.visible_dates[position];
    let date = app.snapshot.dates.get(index)?;
    let tokens = app.date_tokens(index)?;
    let label = date
        .day
        .map(|day| day.to_string())
        .unwrap_or_else(|| "Unknown date".into());

    let row_style = if selected && focused {
        focused_row_style
    } else if selected {
        theme.selected_row_unfocused()
    } else {
        theme.primary_text()
    };
    let mut lines = vec![Line::styled(
        format!("{} {}", if selected { "›" } else { " " }, label),
        row_style,
    )];

    let total_str = format::token_count(tokens.total_tokens);
    let delta_info = delta(app, position, tokens.total_tokens, theme);
    if let Some((delta_str, delta_style)) = delta_info {
        let two_space_len =
            2 + format::display_width(&total_str) + 2 + format::display_width(&delta_str);
        let one_space_len =
            2 + format::display_width(&total_str) + 1 + format::display_width(&delta_str);
        let effective_delta_style = if selected && focused {
            focused_row_style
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
                focused_row_style
            } else {
                theme.muted_text()
            },
        ));
    }
    Some(ListItem::new(lines))
}

// The data is newest first. Keep the selection near the middle until an end is reached.
fn columns(app: &App, area: Rect) -> impl Iterator<Item = (usize, Rect)> {
    let count = app.visible_dates.len().min(7);
    let start = app
        .selected_date_position()
        .unwrap_or_default()
        .saturating_sub(count / 2)
        .min(app.visible_dates.len() - count);
    (0..count).map(move |i| {
        let x = |j| area.x + (usize::from(area.width) * j / count) as u16;
        (
            start + count - 1 - i,
            Rect::new(
                x(i),
                area.y.saturating_add(1),
                x(i + 1) - x(i),
                area.height.saturating_sub(2),
            ),
        )
    })
}

pub(crate) fn date_at(app: &App, area: Rect, col: u16, row: u16) -> Option<usize> {
    let point = Position::new(col, row);
    if area.width >= 80 {
        if area.height < 5 {
            return None;
        }
        return columns(app, area)
            .find(|(_, rect)| rect.contains(point))
            .map(|(pos, _)| pos);
    }
    let inner = Block::bordered().inner(area);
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
    let days: Vec<_> = columns(app, area)
        .filter_map(|(pos, rect)| {
            let index = app.visible_dates[pos];
            Some((pos, rect, app.date_tokens(index)?.total_tokens))
        })
        .collect();
    let peak = days.iter().map(|&(_, _, n)| n).max().unwrap_or(0);
    let total = days
        .iter()
        .fold(0u64, |sum, &(_, _, n)| sum.saturating_add(n));
    let top = Rect::new(area.x, area.y, area.width, 1);
    let heading = if focused {
        theme.selected_row_focused()
    } else {
        theme.selected_row()
    };
    frame.render_widget(
        Line::from(vec![
            Span::styled(format!(" {} ", scope_title(app)), heading),
            Span::styled("  Daily tokens", theme.muted_text()),
        ]),
        top,
    );
    frame.render_widget(
        Line::styled(
            format!(
                "{} of {} shown  ·  {} tokens ",
                days.len(),
                app.visible_dates.len(),
                format::token_count(total)
            ),
            theme.header(),
        )
        .right_aligned(),
        top,
    );

    for (pos, rect, value) in days {
        let index = app.visible_dates[pos];
        let date = app.snapshot.dates[index].day;
        let active = selected == Some(pos);
        if active {
            frame.render_widget(Block::default().style(theme.band()), rect);
        }
        let text = if active {
            theme.selected_row()
        } else {
            theme.header()
        };
        let label = if active && focused {
            theme.selected_row_focused()
        } else {
            text
        };
        let row = |y| Rect::new(rect.x, y, rect.width, 1);
        let amount = format::token_count(value);
        let amount = if amount.len() > usize::from(rect.width) {
            format!("{value:.2e}")
        } else {
            amount
        };
        frame.render_widget(Line::styled(amount, text).centered(), row(rect.y));
        let has_weekday = area.height >= 7;
        let height = rect.height - 2 - u16::from(has_weekday);
        let eighths =
            (u128::from(value) * u128::from(height) * 8).div_ceil(u128::from(peak.max(1))) as u16;
        let bar_width = (usize::from(rect.width) * 7 / 10).min(24);
        for h in 0..height {
            let units = eighths.saturating_sub(h * 8).min(8);
            let block = ["░", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"][usize::from(units)];
            let style = if units == 0 {
                theme.border()
            } else if active {
                theme.chart_bar()
            } else {
                theme.header()
            };
            frame.render_widget(
                Line::styled(block.repeat(bar_width), style).centered(),
                row(rect.y + height - h),
            );
        }
        if has_weekday && let Some(day) = date {
            frame.render_widget(
                Line::styled(day.format("%a").to_string(), text).centered(),
                row(rect.bottom() - 2),
            );
        }
        let short = date
            .map(|d| d.format("%m/%d").to_string())
            .unwrap_or_else(|| "Unknown".into());
        let marker = if active { "▸ " } else { "  " };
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
        Span::styled(format!(" {day}  "), theme.selected_row()),
        Span::styled(&amount, theme.number()),
    ];
    let change = delta(app, pos, value, theme);
    let used = 3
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
    frame.render_widget(Block::default().style(theme.band()), bottom);
    let count = app.filtered_sessions.len();
    let sessions = format!("{count} session{} ", if count == 1 { "" } else { "s" });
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
    use ratatui::{Terminal, backend::TestBackend, style::Color};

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
            "▸ 03/11",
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
    fn rolling_columns_are_chronological_and_clicks_use_absolute_positions() {
        let mut snapshot = crate::ui::app::daily_test_snapshot([false, true, false]);
        let base = snapshot.dates[0].clone();
        for n in 1..11 {
            let mut day = base.clone();
            day.day = day.day.map(|d| d - chrono::Duration::days(2 * n));
            snapshot.dates.push(day);
        }
        let mut app = App::new(snapshot);
        app.switch_tab(ViewTab::Dates);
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
            assert_eq!(date_at(&app, area, 4, 4), Some(left));
            assert_eq!(date_at(&app, area, 83, 6), Some(right));
            assert_eq!(date_at(&app, area, 44, 5), Some(left - 3));
            assert_eq!(date_at(&app, area, 44, 3), None);
            assert_eq!(date_at(&app, area, 44, 7), None);
        }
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

        // Focused selected row uses Black on Cyan background
        let selected_cell = &buf[(1, 1)];
        assert_eq!(selected_cell.fg, Color::Black);
        assert_eq!(selected_cell.bg, Color::Cyan);

        // Positive delta on unfocused row uses Yellow
        app.focus = PaneFocus::Sessions;
        terminal
            .draw(|frame| render(frame, frame.area(), &mut app, &Theme::default()))
            .unwrap();
        let row2: String = (0..24)
            .map(|x| terminal.backend().buffer()[(x, 2)].symbol())
            .collect();
        let plus_x = row2.find("+200").expect("delta on same line");
        assert_eq!(
            terminal.backend().buffer()[(plus_x as u16, 2)].fg,
            Color::Yellow
        );
    }
}
