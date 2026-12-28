use super::table;
use crate::{
    aggregate::SessionStats,
    domain::Client,
    ui::{
        app::{App, PaneFocus, ViewTab},
        format,
        theme::Theme,
    },
};
use chrono::NaiveDate;
use ratatui::{
    Frame,
    layout::{Constraint, Rect},
    style::{Modifier, Style},
    widgets::{LineGauge, Sparkline},
};
use ratatui_widgettable::{Cell, Row, Table};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Column {
    Index,
    Name,
    Project,
    Client,
    Activity,
    Gauge,
    Cache,
    Last,
    Tokens,
    Share,
}

const GAP: usize = 2;

fn columns(
    width: usize,
    tokens: usize,
    count: usize,
    sessions: bool,
    days: usize,
    has_projects: bool,
) -> Vec<(Column, usize)> {
    use Column::*;
    let index = count.to_string().len().max(2);
    let index = if width >= tokens + index + 16 {
        index
    } else {
        1
    };
    let mut name = width.saturating_sub(index + 2 * GAP + tokens);
    // Spend the name column's spare space in priority order. Dates keeps its
    // single-day roster compact, with no period-wide activity or cache chart.
    let mut reserve = |enabled: bool, size: usize, min_name: usize| {
        if enabled && name >= min_name + size + GAP {
            name -= size + GAP;
            size
        } else {
            0
        }
    };
    let mut activity = reserve(days > 0, 7, 10);
    let client = reserve(true, 8, 12);
    let cache = reserve(sessions, 5, 12);
    let mut gauge = reserve(cache > 0, 10, 11);
    // Leave room for e.g. "api-gateway · 12/24 14:32" before expanding
    // sparklines or adding secondary metrics to a project roster.
    let project = reserve(has_projects, 12, 25);
    let last = reserve(
        true,
        7,
        if has_projects {
            25
        } else if sessions {
            16
        } else {
            9
        },
    );
    let share = reserve(sessions, 6, if has_projects { 25 } else { 15 });
    let name_floor = if has_projects { 25 } else { 17 };
    if activity > 0 && days > 1 && name >= name_floor + 6 {
        activity += 6;
        name -= 6;
    }
    if gauge > 0 {
        let extra = name.saturating_sub(name_floor.max(21)).min(6);
        gauge += extra;
        name -= extra;
    }
    [
        (Index, index),
        (Name, name),
        (Project, project),
        (Client, client),
        (Activity, activity),
        (Gauge, gauge),
        (Cache, cache),
        (Last, last),
        (Tokens, tokens),
        (Share, share),
    ]
    .into_iter()
    .filter(|&(_, size)| size > 0)
    .collect()
}

fn activity(session: &SessionStats, days: &[NaiveDate]) -> [u64; 7] {
    let mut values = [0; 7];
    if !days.is_empty() {
        for bucket in &session.daily {
            if let Some(day) = bucket.day
                && let Ok(i) = days.binary_search(&day)
            {
                values[i] = bucket.tokens.total_tokens;
            }
        }
    }
    values
}

pub fn render(frame: &mut Frame<'_>, area: Rect, app: &mut App, theme: &Theme) {
    let rows = table::body(area);
    let width = usize::from(rows.width);
    let count = app.filtered_sessions.len();
    let visible = table::visible_rows(&mut app.session_list_state, count, rows.height);
    if area.height < 2 || width == 0 {
        return;
    }
    let focused = app.focus == PaneFocus::Sessions;
    let selected = app.selected_filtered_position();
    let sessions = app.tab == ViewTab::Sessions;
    let mut days = if sessions { app.recent_days() } else { vec![] };

    // One scale and denominator for the entire filtered roster, even after
    // scrolling. Only retain and format the visible sessions.
    let mut has_projects = false;
    let mut peak = 0;
    let mut largest = 0;
    let mut total = 0u128;
    let mut data = Vec::with_capacity(visible.len());
    for (pos, &idx) in app.filtered_sessions.iter().enumerate() {
        let tokens = app.display_session_tokens(idx);
        if let Some(t) = &tokens {
            largest = largest.max(t.total_tokens);
            total += u128::from(t.total_tokens);
        }
        let session = &app.snapshot.sessions[idx];
        has_projects |= session.workspace.is_some();
        let values = activity(session, &days);
        peak = peak.max(values.into_iter().max().unwrap_or(0));
        if visible.contains(&pos) {
            data.push((pos, session, tokens, values));
        }
    }
    // Rounding may produce "1000.0M", which is wider than "1.00B".
    let token_width = format::token_count(largest)
        .len()
        .max(if largest >= 999_950_000 { 7 } else { 6 });
    let cols = columns(
        width,
        token_width,
        count,
        sessions,
        days.len(),
        has_projects,
    );
    if !cols.iter().any(|&(col, _)| col == Column::Activity) {
        days.clear();
    }
    let mut title = format!("Sessions ({count})");
    if app.tab == ViewTab::Dates && app.pinned_session.is_some() {
        title.push_str(" · pinned");
    }
    if !app.search.query.is_empty() {
        title.push_str(&format!(" /{}", app.search.query));
    }
    let heading = table::heading(
        &title,
        &format!("{} ↓", app.sort.label()),
        &days,
        width,
        focused,
        theme,
    );
    frame.render_widget(heading, Rect::new(rows.x, area.y, rows.width, 1));

    let header = Row::new(cols.iter().map(|&(col, w)| match col {
        Column::Index => format::pad_left("#", w),
        Column::Name => "Session".into(),
        Column::Project => "Project".into(),
        Column::Client => "Client".into(),
        Column::Activity if w >= 11 => format!("{}d activity", days.len()),
        Column::Activity => format!("{}d use", days.len()),
        Column::Gauge => "Cache read".into(),
        Column::Cache if cols.iter().any(|&(c, _)| c == Column::Gauge) => String::new(),
        Column::Cache => "Cache".into(),
        Column::Last => format::pad_left("Last", w),
        Column::Tokens => format::pad_left("Tokens", w),
        Column::Share => format::pad_left("Share", w),
    }))
    .style(theme.column_header());

    let items = data.into_iter().map(|(pos, session, tokens, values)| {
        let (client, series) = match session.key.client {
            Client::Codex => ("Codex", 0),
            Client::Gjc => ("GJC", 1),
            Client::OpenCode => ("OpenCode", 2),
            Client::Claude => ("Claude", 3),
        };
        let is_selected = selected == Some(pos);
        let (style, emphasis, accent) = if is_selected {
            (theme.selection(focused), Style::default(), Style::default())
        } else {
            (
                theme.muted_text(),
                theme.primary_text(),
                theme.series(series),
            )
        };
        let cache = tokens
            .as_ref()
            .filter(|t| t.input_total > 0 && t.cache_read <= t.input_total);
        let amount = tokens.as_ref().map(|t| t.total_tokens);
        Row::new(cols.iter().map(|&(col, w)| {
            match col {
                Column::Index => Cell::from(if is_selected {
                    format::pad_left("›", w)
                } else if w == 1 {
                    String::new()
                } else {
                    format!("{:0w$}", pos + 1)
                }),
                Column::Name => {
                    Cell::from(format::session_label_at_width(session, w)).style(emphasis)
                }
                Column::Project => Cell::from(format::truncate_ellipsis(
                    format::project_name(session).as_deref().unwrap_or("—"),
                    w,
                )),
                Column::Client => Cell::from(client).style(accent),
                Column::Activity => {
                    // Keep small nonzero days visible. On wider panels insert a
                    // blank between bars, preserving the same calendar positions.
                    let step = if w >= 13 { 2 } else { 1 };
                    let bars = (0..w).map(|x| {
                        if x % step != 0 {
                            return 0;
                        }
                        match values[x / step] {
                            0 => 0,
                            value => value.max(peak.div_ceil(8)),
                        }
                    });
                    Cell::new(Sparkline::default().data(bars).max(peak).style(accent))
                }
                Column::Gauge => match cache {
                    Some(t) => Cell::new(
                        LineGauge::default()
                            .label("")
                            .ratio(t.cache_read as f64 / t.input_total as f64)
                            .filled_style(accent)
                            .unfilled_style(theme.border())
                            .filled_symbol("━")
                            .unfilled_symbol("─"),
                    ),
                    None => Cell::from(""),
                },
                Column::Cache => {
                    let pct = cache.map(|t| format::percentage(t.cache_read, t.input_total));
                    Cell::from(format::pad_left(pct.as_deref().unwrap_or("—"), w))
                }
                Column::Last => {
                    let age = session
                        .last_used_at
                        .map(|at| format::relative_time(at, app.snapshot.generated_at));
                    Cell::from(format::pad_left(age.as_deref().unwrap_or("—"), w))
                }
                Column::Tokens => {
                    let value = amount.map(format::token_count);
                    Cell::from(format::pad_left(value.as_deref().unwrap_or("—"), w))
                        .style(emphasis.add_modifier(Modifier::BOLD))
                }
                Column::Share => {
                    let share = amount
                        .filter(|_| total > 0)
                        .map(|v| format!("{:.1}%", v as f64 * 100. / total as f64));
                    Cell::from(format::pad_left(share.as_deref().unwrap_or("—"), w)).style(accent)
                }
            }
        }))
        .style(style)
    });
    let widths = cols
        .iter()
        .map(|&(_, size)| Constraint::Length(size as u16));
    let roster = Table::new(items, widths)
        .column_spacing(GAP as u16)
        .header(header);
    frame.render_widget(
        roster,
        Rect::new(rows.x, rows.y - 1, rows.width, rows.height + 1),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn roster_keeps_index_and_totals_aligned_as_widgets_expand() {
        for width in 26..140 {
            let cols = columns(width, 6, 21, true, 7, true);
            assert_eq!(
                cols.iter().map(|&(_, size)| size).sum::<usize>() + (cols.len() - 1) * GAP,
                width
            );
            assert!(cols.contains(&(Column::Tokens, 6)));
        }
    }

    #[test]
    fn project_roster_prioritizes_timestamp_over_extra_chart_width() {
        let cols = columns(106, 6, 10, true, 7, true);
        assert!(cols.contains(&(Column::Project, 12)));
        assert!(
            cols.iter()
                .any(|&(col, width)| col == Column::Name && width >= 25)
        );
    }

    #[test]
    fn selected_row_shows_scoped_activity_and_cache_but_dates_stays_compact() {
        let mut app = App::new(crate::ui::app::daily_test_snapshot([true; 3]));
        app.switch_tab(ViewTab::Sessions);
        let days = app.recent_days();
        let session = &app.snapshot.sessions[0];
        assert_eq!(activity(session, &days), [0, 0, 0, 0, 0, 100, 300]);
        assert_eq!(activity(session, &days[6..]), [300, 0, 0, 0, 0, 0, 0]);
        for theme in [Theme::default(), Theme::detect()] {
            app.switch_tab(ViewTab::Sessions);
            app.focus = PaneFocus::Sessions;
            let mut terminal = Terminal::new(TestBackend::new(65, 15)).unwrap();
            terminal
                .draw(|frame| render(frame, frame.area(), &mut app, &theme))
                .unwrap();
            let buf = terminal.backend().buffer();
            let header: String = buf.content()[65..130]
                .iter()
                .map(|cell| cell.symbol())
                .collect();
            let first = header.find("7d use").unwrap() as u16;
            assert!(header.contains("Cache read"));
            assert_eq!(buf[(3, 2)].symbol(), "›");
            assert_eq!(buf[(first + 5, 2)].symbol(), "▂");
            assert_eq!(buf[(first + 6, 2)].symbol(), "█");
            assert_eq!(buf[(62, 2)].symbol(), "K");
            let row: String = buf.content()[130..195]
                .iter()
                .map(|cell| cell.symbol())
                .collect();
            assert!(row.contains("4.5%"), "{row}");
            let selected = theme.selected_row_focused();
            for x in [3, 6, header.find("Client").unwrap() as u16, first + 6, 62] {
                assert_eq!(buf[(x, 2)].fg, selected.fg.unwrap(), "column {x}");
                assert_eq!(buf[(x, 2)].bg, selected.bg.unwrap(), "column {x}");
            }
            app.switch_tab(ViewTab::Dates);
            terminal
                .draw(|frame| render(frame, frame.area(), &mut app, &theme))
                .unwrap();
            let buf = terminal.backend().buffer();
            let header: String = buf.content()[65..130]
                .iter()
                .map(|cell| cell.symbol())
                .collect();
            assert!(!header.contains("7d") && !header.contains("Cache"));
        }
    }

    #[test]
    fn wide_roster_includes_projects_and_never_expands_unnamed_session_ids() {
        let mut snapshot = crate::ui::app::daily_test_snapshot([true; 3]);
        let row = &mut snapshot.sessions[0];
        let uuid = "01234567-abcd-4987-ba98-0123456789ab";
        row.key.id.0 = uuid.into();
        row.workspace = Some("/work/api".into());
        row.started_at = None;
        let mut app = App::new(snapshot);
        let mut terminal = Terminal::new(TestBackend::new(160, 4)).unwrap();
        terminal
            .draw(|frame| render(frame, frame.area(), &mut app, &Theme::default()))
            .unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert!(text.contains("Project") && text.contains("api"));
        assert!(text.contains("01234567…") && !text.contains(uuid));
        assert!(text.contains("Cache read") && text.contains("Tokens") && text.contains("Share"));
    }

    #[test]
    fn scrolled_rows_keep_share_of_roster_and_report_unavailable_cache() {
        let mut snapshot = crate::ui::app::daily_test_snapshot([true; 3]);
        let mut second = snapshot.sessions[0].clone();
        second.key.id.0 = "second".into();
        second.name = Some("한글 이름".repeat(12));
        second.tokens.total_tokens = 900;
        second.tokens.cache_read = second.tokens.input_total + 1;
        snapshot.sessions.push(second);
        let mut app = App::new(snapshot);
        app.filtered_sessions = vec![0, 1];
        app.select_session_at(1);
        let mut terminal = Terminal::new(TestBackend::new(100, 3)).unwrap();
        terminal
            .draw(|frame| render(frame, frame.area(), &mut app, &Theme::default()))
            .unwrap();
        let buf = terminal.backend().buffer();
        let row: String = buf.content()[200..]
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert_eq!(app.session_list_state.offset(), 1);
        assert_eq!(buf[(3, 2)].symbol(), "›");
        assert_eq!(buf[(6, 2)].symbol(), "한");
        assert!(row.contains('…') && row.contains('—'), "{row}");
        assert!(!row.contains(['─', '━']), "{row}");
        assert!(row.ends_with("900   45.0%  "), "{row}");
    }

    #[test]
    fn extreme_totals_keep_token_column_on_smallest_pane() {
        let mut snapshot = crate::ui::app::daily_test_snapshot([true; 3]);
        snapshot.sessions[0].tokens.total_tokens = u64::MAX;
        let mut app = App::new(snapshot);
        let mut terminal = Terminal::new(TestBackend::new(30, 8)).unwrap();
        terminal
            .draw(|frame| render(frame, frame.area(), &mut app, &Theme::default()))
            .unwrap();
        let row: String = terminal.backend().buffer().content()[60..90]
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert!(row.contains(&format::token_count(u64::MAX)), "{row}");
    }

    #[test]
    fn session_list_shows_age_only_when_wide_enough() {
        let mut app = App::new(crate::ui::app::daily_test_snapshot([true; 3]));
        let mut wide = Terminal::new(TestBackend::new(84, 8)).unwrap();
        wide.draw(|frame| render(frame, frame.area(), &mut app, &Theme::default()))
            .unwrap();
        let wide_text: String = wide
            .backend()
            .buffer()
            .content()
            .iter()
            .skip(84)
            .map(|c| c.symbol())
            .collect();
        assert!(wide_text.contains("Last"));
        assert!(wide_text.contains("GJC"));

        let mut narrow = Terminal::new(TestBackend::new(30, 8)).unwrap();
        narrow
            .draw(|frame| render(frame, frame.area(), &mut app, &Theme::default()))
            .unwrap();
        let narrow_text: String = narrow
            .backend()
            .buffer()
            .content()
            .iter()
            .skip(30)
            .map(|c| c.symbol())
            .collect();
        assert!(!narrow_text.contains("Last"));
    }
}
