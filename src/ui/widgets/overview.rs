use super::{
    charts,
    projects::{Project, Projects},
};
use crate::{
    domain::Client,
    ui::{
        app::{App, ViewTab},
        format::{percentage, single_line, token_count, truncate_ellipsis},
        theme::Theme,
    },
};
use chrono::{Datelike, Days, NaiveDate};
use ratatui::{
    Frame,
    layout::{Margin, Position, Rect},
    style::Color,
    text::{Line, Span},
    widgets::Block,
};
use std::collections::BTreeMap;
use tui_chart::{AreaLayer, CalendarHeatmap, Marker, StackedAreaChart};

#[derive(Default)]
struct Usage {
    sessions: usize,
    total: u64,
    input: u64,
    cache: u64,
    invalid_cache: bool,
    uncached: u64,
    writes: u64,
    output: u64,
    daily: Vec<u64>,
}

fn identity(client: Client) -> (&'static str, usize) {
    match client {
        Client::Codex => ("Codex", 0),
        Client::Gjc => ("GJC", 1),
        Client::OpenCode => ("OpenCode", 2),
        Client::Claude => ("Claude", 3),
    }
}

pub(super) fn recent_window(app: &App, end: NaiveDate) -> Vec<NaiveDate> {
    (0..28)
        .rev()
        .filter_map(|i| end.checked_sub_days(Days::new(i)))
        .filter(|&day| app.period_filter.matches_day(Some(day), app.trend_today))
        .collect()
}

fn summarize(app: &App, days: &[NaiveDate]) -> (BTreeMap<Client, Usage>, Vec<Project>) {
    let mut projects = Projects::default();
    let mut clients = BTreeMap::new();
    for (i, session) in app.snapshot.sessions.iter().enumerate() {
        if !app.client_filter.matches(session.key.client) {
            continue;
        }
        let Some(tokens) = app.filtered_session_tokens(i) else {
            continue;
        };
        projects.add(session.workspace.as_deref(), &tokens);
        let usage = clients.entry(session.key.client).or_insert_with(|| Usage {
            daily: vec![0; days.len()],
            ..Usage::default()
        });
        usage.sessions += 1;
        usage.invalid_cache |= !super::projects::valid_cache(&tokens);
        usage.total = usage.total.saturating_add(tokens.total_tokens);
        usage.input = usage.input.saturating_add(tokens.input_total);
        usage.cache = usage.cache.saturating_add(tokens.cache_read);
        usage.uncached = usage.uncached.saturating_add(tokens.input_uncached);
        usage.writes = usage.writes.saturating_add(tokens.cache_write);
        usage.output = usage.output.saturating_add(tokens.output_total);
        for bucket in &session.daily {
            if let Some(day) = bucket.day
                && let Ok(index) = days.binary_search(&day)
            {
                usage.daily[index] = usage.daily[index].saturating_add(bucket.tokens.total_tokens);
            }
        }
    }
    (clients, projects.ranked())
}

fn row(area: Rect, offset: u16) -> Rect {
    Rect::new(area.x, area.y + offset, area.width, 1)
}

fn heading(
    frame: &mut Frame<'_>,
    area: Rect,
    number: &str,
    name: &str,
    range: String,
    theme: &Theme,
) {
    let mut title = Line::default();
    if !number.is_empty() && area.width as usize >= name.len() + range.len() + 8 {
        title.push_span(Span::styled(format!(" {number} "), theme.tab_active()));
        title.push_span("  ");
    }
    title.push_span(Span::styled(name.to_owned(), theme.title()));
    frame.render_widget(title, row(area, 0));
    frame.render_widget(
        Line::from(Span::styled(range, theme.muted_text())).right_aligned(),
        row(area, 0),
    );
}

pub fn render(frame: &mut Frame<'_>, area: Rect, app: &App, theme: &Theme) {
    if area.width < 80 || area.height < 13 {
        return;
    }
    let area = area.inner(Margin::new(2, 0));
    let end = app.recent_days().last().copied().unwrap_or(app.trend_today);
    let days = recent_window(app, end);
    let (clients, projects) = summarize(app, &days);
    if clients.is_empty() {
        frame.render_widget(
            Line::styled("No usage for this client and period", theme.muted_text()).centered(),
            row(area, area.height / 2),
        );
        return;
    }
    let total = clients
        .values()
        .map(|c| c.total)
        .fold(0, u64::saturating_add);
    let sessions = clients.values().map(|c| c.sessions).sum::<usize>();
    let dated = app
        .trend_points
        .iter()
        .map(|p| p.tokens)
        .fold(0, u64::saturating_add);
    let peak = app.trend_points.iter().max_by_key(|p| (p.tokens, p.day));
    let active = app.trend_points.len();
    let metrics = [
        ("Total tokens", token_count(total)),
        ("Sessions", sessions.to_string()),
        ("Active days", active.to_string()),
        (
            "Peak day",
            peak.map_or_else(
                || "—".into(),
                |p| format!("{}  {}", p.day.format("%m/%d"), token_count(p.tokens)),
            ),
        ),
        ("Undated", token_count(total.saturating_sub(dated))),
    ];
    frame.render_widget(
        Block::default().style(theme.band()),
        Rect { height: 2, ..area },
    );
    let col = area.width / 5;
    for (i, (label, value)) in metrics.into_iter().enumerate() {
        let cell = Rect::new(area.x + 1 + i as u16 * col, area.y, col - 1, 2);
        frame.render_widget(Line::styled(label, theme.muted_text()), row(cell, 0));
        frame.render_widget(
            Line::styled(
                value,
                if i == 0 {
                    theme.selected_row()
                } else {
                    theme.title()
                },
            ),
            row(cell, 1),
        );
    }
    let wide = area.width >= 97;
    let activity_width = if area.width >= 121 {
        52
    } else if wide {
        40
    } else {
        28
    };
    let top = if area.height >= 14 { 3 } else { 2 };
    let show_table = area.height >= 16 + clients.len() as u16;
    let padding = if area.height >= 21 {
        2
    } else if area.height >= 15 {
        1
    } else {
        0
    };
    // Reserve a heading and three rows for the input breakdown. On compact
    // screens spend the available height on the chart and client table first.
    let extra = area.height.saturating_sub(23 + clients.len() as u16);
    let show_summary = area.height >= 23 + clients.len() as u16;
    let chart_height = 11
        + if show_summary {
            let entries = app.model_rows.len().max(projects.len()).clamp(3, 10) as u16;
            let reserve = (2 * entries + 2).max(9);
            extra
                .saturating_sub(1)
                .min(2)
                .max((extra + 4).saturating_sub(reserve))
        } else {
            padding
        };
    let left = Rect::new(
        area.x,
        area.y + top,
        area.width - activity_width - 4,
        chart_height,
    );
    let right = Rect::new(
        area.right() - activity_width,
        left.y,
        activity_width,
        chart_height,
    );
    render_daily(frame, left, &days, &clients, theme);
    calendar(frame, right, app, end, theme);
    if show_table {
        let y = left.bottom() + u16::from(area.height >= 18 + clients.len() as u16);
        let table = Rect::new(area.x, y, area.width, area.bottom() - y);
        render_clients(frame, table, &clients, total, theme);
        if show_summary {
            let start = table.y + 4 + clients.len() as u16;
            let area = Rect::new(area.x, start, area.width, area.bottom() - start);
            render_summary(frame, area, app, &clients, &projects, total, theme);
        }
    }
}

fn render_summary(
    frame: &mut Frame<'_>,
    area: Rect,
    app: &App,
    clients: &BTreeMap<Client, Usage>,
    projects: &[Project],
    total: u64,
    theme: &Theme,
) {
    let mut models: Vec<_> = app.model_rows.iter().collect();
    models.sort_by_key(|m| (std::cmp::Reverse(m.tokens.total_tokens), &m.model));
    let models: Vec<_> = models
        .iter()
        .map(|m| (m.model.as_str(), m.tokens.total_tokens))
        .collect();
    let projects: Vec<_> = projects
        .iter()
        .map(|p| (p.name.as_str(), p.tokens))
        .collect();

    // Weight cache efficiency by input tokens, never by number of clients.
    let sum = |field: fn(&Usage) -> u64| clients.values().map(field).fold(0, u64::saturating_add);
    let input = sum(|c| c.input);
    let mix = [
        ("Cache read", sum(|c| c.cache)),
        ("Uncached", sum(|c| c.uncached)),
        ("Cache write", sum(|c| c.writes)),
    ];
    // Codex and GJC already include writes in uncached input. Only stack
    // writes if the source reported three disjoint categories.
    let separate_writes = mix.iter().map(|r| u128::from(r.1)).sum::<u128>() == u128::from(input);
    let column_width = (area.width - 6) / 3;
    let stride = if area.height >= 9
        && models.len().max(projects.len()) <= usize::from((area.height - 2) / 2)
    {
        2
    } else {
        1
    };
    let first = 1 + u16::from(area.height >= 5) + u16::from(area.height >= 6);
    for (index, (number, title, entries, denominator)) in [
        ("04", "Model share", models.as_slice(), total),
        ("05", "Top projects", projects.as_slice(), total),
        (
            "06",
            "Cache efficiency",
            &mix[..],
            if mix[0].1 <= input && clients.values().all(|usage| !usage.invalid_cache) {
                input
            } else {
                0
            },
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let x = area.x + (column_width + 3) * index as u16;
        let width = if index == 2 {
            area.right() - x
        } else {
            column_width
        };
        let pane = Rect::new(x, area.y, width, area.height);
        let limit = usize::from((area.height - first).div_ceil(stride));
        let shown = entries.len().min(limit);
        let caption = if index == 2 {
            format!("{} input", token_count(input))
        } else if entries.len() > shown {
            format!("{shown}/{}", entries.len())
        } else {
            entries.len().to_string()
        };
        let caption = if title.len() + caption.len() + 2 <= usize::from(width) {
            caption
        } else {
            String::new()
        };
        heading(frame, pane, number, title, caption, theme);
        let parts = if index == 2 && !separate_writes {
            2
        } else {
            shown
        };
        if area.height >= 5 && denominator > 0 {
            frame.render_widget(
                charts::share_strip(
                    entries.iter().take(parts).map(|r| r.1),
                    denominator,
                    width.into(),
                    theme,
                ),
                row(pane, 1),
            );
        }
        for (i, &(name, tokens)) in entries.iter().take(shown).enumerate() {
            let line = row(pane, first + i as u16 * stride);
            let share = if i >= parts || denominator == 0 {
                "—".into()
            } else if width >= 32 {
                charts::precise_percentage(tokens, denominator)
            } else {
                percentage(tokens, denominator)
            };
            let share_width = if width >= 32 { 9 } else { 6 };
            let value = Line::from(vec![
                Span::styled(token_count(tokens), theme.title()),
                Span::styled(format!("{share:>share_width$}"), theme.series(i)),
            ]);
            let label = truncate_ellipsis(
                &single_line(name),
                usize::from(width).saturating_sub(value.width() + 1),
            );
            frame.render_widget(Line::styled(label, theme.series(i)), line);
            frame.render_widget(value.right_aligned(), line);
        }
    }
}

fn render_daily(
    frame: &mut Frame<'_>,
    area: Rect,
    days: &[NaiveDate],
    clients: &BTreeMap<Client, Usage>,
    theme: &Theme,
) {
    let max = (0..days.len())
        .map(|i| {
            clients
                .values()
                .map(|c| c.daily[i])
                .fold(0, u64::saturating_add)
        })
        .max()
        .unwrap_or(0);
    let (scale, unit) = match max {
        1_000_000_000..=u64::MAX => (1e9, "B"),
        1_000_000..=999_999_999 => (1e6, "M"),
        1_000..=999_999 => (1e3, "K"),
        _ => (1., ""),
    };
    let unit = if unit.is_empty() {
        "tokens".into()
    } else {
        format!("{unit} tokens")
    };
    let range = format!(
        "{}–{}  /  {unit}",
        days[0].format("%m/%d"),
        days[days.len() - 1].format("%m/%d")
    );
    heading(frame, area, "01", "Daily usage", range, theme);
    let mut legend = Line::default();
    let mut layers = Vec::new();
    let mut fills = Vec::new();
    for (&client, usage) in clients {
        if !usage.daily.iter().any(|&n| n > 0) {
            continue;
        }
        let (name, index) = identity(client);
        let style = theme.series(index);
        let color = match style.fg.unwrap_or_default() {
            // tui-chart converts every indexed color to the same gray.
            Color::Indexed(_) => [Color::Cyan, Color::Blue, Color::Magenta, Color::Yellow][index],
            color => color,
        };
        fills.push((color, tui_chart::util::darken(color, 0.5), index));
        layers
            .push(AreaLayer::new(name, usage.daily.iter().map(|&n| n as f64 / scale)).color(color));
        legend.push_span(Span::styled(
            format!("{} {name}   ", theme.series_mark(index).repeat(2)),
            style,
        ));
    }
    if max == 0 {
        frame.render_widget(
            Line::styled("No dated tokens in this window", theme.muted_text()).centered(),
            row(area, area.height / 2),
        );
        return;
    }
    if days.len() == 1 {
        for (i, (&client, usage)) in clients.iter().enumerate() {
            let (name, index) = identity(client);
            let width = area.width as usize - 24;
            let bars = (usage.daily[0] as f64 / max as f64 * width as f64).round() as usize;
            frame.render_widget(
                Line::styled(
                    format!(
                        "{name:<10} {:<width$} {:>9}",
                        "━".repeat(bars),
                        token_count(usage.daily[0])
                    ),
                    theme.series(index),
                ),
                row(area, 3 + i as u16 * 2),
            );
        }
        return;
    }
    let gap = u16::from(area.height > 11);
    let plot = Rect::new(area.x, area.y + 1 + gap, area.width, area.height - 2 - gap);
    frame.render_widget(
        StackedAreaChart::new(layers)
            .legend(false)
            .marker(Marker::Braille),
        plot,
    );
    // The chart emits RGB fills even for indexed terminals. Map those back to
    // our series styles and distinguish layer interiors without color.
    for pos in plot.positions() {
        let cell = &mut frame.buffer_mut()[pos];
        if cell.fg == Color::DarkGray {
            cell.set_style(theme.muted_text());
        } else if theme.monochrome || !matches!(theme.series(0).fg, Some(Color::Rgb(..))) {
            for &(color, fill, index) in &fills {
                if cell.fg == fill || cell.fg == color {
                    cell.set_style(theme.series(index));
                    if theme.monochrome && cell.symbol() == "⣿" {
                        cell.set_symbol(["⣿", "⡪", "⢕", "⠶"][index]);
                    }
                    break;
                }
            }
        }
    }
    frame.render_widget(legend.centered(), row(area, area.height - 1));
}

// CalendarHeatmap uses four label columns, Monday first and one space
// between weeks. Use the same geometry for styling, selection and clicks.
pub(super) fn calendar_day(area: Rect, end: NaiveDate, point: Position) -> Option<NaiveDate> {
    let grid = Rect::new(
        area.x + 4,
        area.y + 2 + u16::from(area.height >= 12),
        area.width - 4,
        7,
    );
    if !grid.contains(point) {
        return None;
    }
    let cell_width = grid.width / 12;
    let x = point.x - grid.x;
    if x % cell_width == cell_width - 1 {
        return None;
    }
    let offset = 7 * u64::from(x / cell_width) + u64::from(point.y - grid.y);
    let start = calendar_start(end)?;
    start
        .checked_add_days(Days::new(offset))
        .filter(|&day| day <= end)
}

fn calendar_start(end: NaiveDate) -> Option<NaiveDate> {
    end.checked_sub_days(Days::new(
        11 * 7 + u64::from(end.weekday().num_days_from_monday()),
    ))
}

pub(super) fn calendar(
    frame: &mut Frame<'_>,
    area: Rect,
    app: &App,
    end: NaiveDate,
    theme: &Theme,
) {
    let Some(start) = calendar_start(end) else {
        return;
    };
    let range = format!("{}–{}", start.format("%m/%d"), end.format("%m/%d"));
    let dates = app.tab == ViewTab::Dates;
    let selected = if dates {
        app.selected_date_stats().and_then(|date| date.day)
    } else {
        None
    };
    let pin = if dates {
        app.pinned_session.as_ref().and_then(|key| {
            app.snapshot
                .sessions
                .iter()
                .find(|session| &session.key == key)
        })
    } else {
        None
    };
    heading(
        frame,
        area,
        if dates { "" } else { "02" },
        "Activity",
        range,
        theme,
    );
    let offset = (end - start).num_days() as u64;
    let values: Vec<_> = (0..=offset)
        .map(|i| {
            let day = start + Days::new(i);
            if !app.period_filter.matches_day(Some(day), app.trend_today) {
                return None;
            }
            let value = if let Some(session) = pin {
                session
                    .daily
                    .iter()
                    .find(|b| b.day == Some(day))
                    .map(|b| b.tokens.total_tokens)
            } else {
                app.trend_points
                    .binary_search_by_key(&day, |p| p.day)
                    .ok()
                    .map(|i| app.trend_points[i].tokens)
            };
            Some(value.unwrap_or(0))
        })
        .collect();
    let peak = values.iter().flatten().copied().max().unwrap_or(0).max(1);
    let grid = Rect::new(
        area.x,
        area.y + 1 + u16::from(area.height >= 12),
        area.width,
        8,
    );
    let data = values.iter().map(|v| v.map_or(f64::NAN, |n| n as f64));
    frame.render_widget(
        CalendarHeatmap::new(i64::from(start.to_epoch_days()), data)
            .legend(false)
            .cell('█'),
        grid,
    );
    for pos in grid.positions() {
        let cell = &mut frame.buffer_mut()[pos];
        // Missing (outside the period) is blank. A dot specifically means a
        // day inside the filter with zero recorded tokens.
        if cell.symbol() == "·" {
            cell.set_symbol(" ");
        } else if cell.symbol() == "█"
            && let Some(day) = calendar_day(area, end, pos)
            && let Some(value) = values[(day - start).num_days() as usize]
        {
            let marker = if Some(day) == selected
                && (pos.x - grid.x - 4).is_multiple_of((grid.width - 4) / 12)
            {
                "◆"
            } else {
                theme.heat_marker(value, peak)
            };
            cell.set_symbol(marker).set_style(theme.heat(value, peak));
        } else {
            cell.set_style(theme.muted_text());
        }
    }
    let mut legend = Line::from(Span::styled("Less ", theme.muted_text()));
    for i in 0..=5 {
        legend.push_span(Span::styled(
            theme.heat_marker(i * i, 25),
            theme.heat(i * i, 25),
        ));
        legend.push_span(" ");
    }
    legend.push_span(Span::styled("More", theme.muted_text()));
    frame.render_widget(legend.right_aligned(), row(area, area.height - 1));
    if !dates && area.height >= 17 {
        // Compare consecutive seven-day windows ending on the calendar's last day.
        let weeks = values
            .rchunks(7)
            .take(usize::from(area.height - 14))
            .enumerate()
            .filter(|(_, week)| week.iter().any(Option::is_some))
            .map(|(i, week)| {
                (
                    end - Days::new(i as u64 * 7),
                    week.iter()
                        .flatten()
                        .copied()
                        .fold(0u64, u64::saturating_add),
                )
            })
            .collect::<Vec<_>>();
        let peak = weeks.iter().map(|(_, value)| *value).max().unwrap_or(0);
        if weeks.len() < 2 || peak == 0 {
            return;
        }
        frame.render_widget(
            Line::styled("7 days ending", theme.column_header()),
            row(area, 11),
        );
        for (i, (day, value)) in weeks.into_iter().enumerate() {
            let count = token_count(value);
            let mut line = Line::styled(format!("{}  ", day.format("%m/%d")), theme.muted_text());
            let bar_width = usize::from(area.width).saturating_sub(8 + count.len().max(8));
            charts::share_bar(&mut line, value, peak, bar_width, 0, theme);
            line.push_span(Span::styled(format!("{count:>9}"), theme.number()));
            frame.render_widget(line, row(area, 12 + i as u16));
        }
    }
}

fn render_clients(
    frame: &mut Frame<'_>,
    area: Rect,
    clients: &BTreeMap<Client, Usage>,
    total: u64,
    theme: &Theme,
) {
    let gap = u16::from(area.height >= clients.len() as u16 + 3);
    // Keep a separator even when an explicit total or component is near u64::MAX.
    let col_width = |value: fn(&Usage) -> u64, min| {
        clients
            .values()
            .map(|c| token_count(value(c)).len() + 1)
            .max()
            .unwrap_or(0)
            .max(min)
    };
    let tokens_w = col_width(|c| c.total, 10);
    let input_w = col_width(|c| c.input, 11);
    let output_w = col_width(|c| c.output, 11);
    let detail = area.width as usize >= 96 + (input_w - 11) + (output_w - 11) + (tokens_w - 10);
    let start = if gap > 0 { 2 } else { 0 };
    if gap > 0 {
        heading(
            frame,
            area,
            "03",
            "Clients",
            format!("{} tokens", token_count(total)),
            theme,
        );
    }
    let width = area.width as usize - 47 - tokens_w - if detail { input_w + output_w } else { 0 };
    let length = clients.values().next().unwrap().daily.len().min(width - 1);
    let columns = if detail {
        format!("{:>input_w$}{:>output_w$}", "Input", "Output")
    } else {
        String::new()
    };
    frame.render_widget(
        Line::styled(
            format!(
                " Client      Sessions   {:<width$}{columns}    Cache read{:>tokens_w$}    Share",
                format!("{length}d activity"),
                "Tokens"
            ),
            theme.column_header(),
        ),
        row(area, start),
    );
    for (i, (&client, usage)) in clients.iter().enumerate() {
        let (name, index) = identity(client);
        let columns = if detail {
            format!(
                "{:>input_w$}{:>output_w$}",
                token_count(usage.input),
                token_count(usage.output)
            )
        } else {
            String::new()
        };
        let cache = if usage.input > 0 && !usage.invalid_cache && usage.cache <= usage.input {
            percentage(usage.cache, usage.input)
        } else {
            "—".into()
        };
        let line = Line::from(vec![
            Span::styled(format!(" {name:<10}"), theme.series(index)),
            Span::styled(format!("{:>10}   ", usage.sessions), theme.number()),
            Span::styled(
                format!(
                    "{:<width$}",
                    charts::spark(&usage.daily[usage.daily.len() - length..])
                ),
                theme.series(index),
            ),
            Span::styled(format!("{columns}{cache:>14}"), theme.header()),
            Span::styled(
                format!("{:>tokens_w$}", token_count(usage.total)),
                theme.title(),
            ),
            Span::styled(
                format!("{:>9}", percentage(usage.total, total)),
                theme.series(index),
            ),
        ]);
        frame.render_widget(line, row(area, start + 1 + i as u16));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::app::{ClientScope, daily_test_snapshot};
    use ratatui::{Terminal, backend::TestBackend};

    fn screen(app: &App, width: u16, height: u16, mono: bool) -> String {
        let mut theme = Theme::default();
        theme.monochrome = mono;
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|f| render(f, f.area(), app, &theme)).unwrap();
        terminal
            .backend()
            .buffer()
            .content()
            .chunks(width as usize)
            .map(|r| r.iter().map(|cell| cell.symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn summary_is_independent_of_session_search_and_adapts_to_height() {
        let mut snapshot = daily_test_snapshot([true; 3]);
        snapshot.sessions[0].workspace = Some("/path/demo".into());
        let mut app = App::new(snapshot);
        app.switch_tab(ViewTab::Overview);
        app.search.query = "absent".into();
        app.rebuild_filter();
        assert!(app.filtered_sessions.is_empty());
        for (width, height) in [(80, 24), (100, 25), (160, 31), (200, 45)] {
            let output = screen(&app, width, height, true);
            for label in [
                "Model share",
                "Top projects",
                "Cache efficiency",
                "demo",
                "day-new",
                "Uncached",
            ] {
                assert!(output.contains(label), "missing {label} in {output}");
            }
            if width >= 160 {
                assert!(
                    output.contains("4.55%") && output.contains("63.64%"),
                    "{output}"
                );
            }
        }
        assert!(!screen(&app, 80, 23, false).contains("Model share"));
    }

    #[test]
    fn overview_keeps_undated_usage_out_of_the_calendar() {
        let app = App::new(daily_test_snapshot([true; 3]));
        let days = recent_window(&app, app.recent_days()[6]);
        let (clients, _) = summarize(&app, &days);
        let gjc = &clients[&Client::Gjc];
        assert_eq!(gjc.total, 1100);
        assert_eq!(gjc.daily[25..], [0, 100, 300]);
        for (width, height) in [(80, 13), (112, 20), (120, 24)] {
            let output = screen(&app, width, height, true);

            for label in [
                "Daily usage",
                "Activity",
                "1.1K",
                "03/11  300",
                "Undated",
                "700",
                "GJC",
                "Mon",
                "Wed",
                "Fri",
                "█",
            ] {
                assert!(output.contains(label), "missing {label} in {output}");
            }
            if height >= 20 {
                assert!(output.contains("Share") && output.contains("100%"));
            }
        }
    }

    #[test]
    fn overview_handles_empty_filters_and_unknown_only_usage() {
        let mut app = App::new(daily_test_snapshot([false, false, true]));
        let output = screen(&app, 80, 13, false);
        assert!(output.contains("No dated tokens") && output.contains("700"));
        app.cycle_client_filter();
        assert_eq!(app.client_filter, ClientScope::Codex);
        assert!(screen(&app, 80, 13, false).contains("No usage"));
    }

    #[test]
    fn client_table_fits_above_footer_at_common_heights() {
        let mut snapshot = daily_test_snapshot([true, true, false]);
        for client in [Client::Gjc, Client::Codex, Client::OpenCode] {
            if client != Client::Gjc {
                let mut session = snapshot.sessions[0].clone();
                session.key.client = client;
                snapshot.sessions.push(session);
            }
            let app = App::new(snapshot.clone());
            for height in 19..=23 {
                let text = screen(&app, 112, height, false);
                let last = text.lines().rfind(|l| !l.trim().is_empty()).unwrap();
                let expected = match client {
                    Client::OpenCode => "OpenCode",
                    _ => "GJC",
                };
                assert!(last.contains(expected) && last.contains('%'), "{text}");
            }
        }
    }

    #[test]
    fn large_client_totals_and_invalid_cache_do_not_displace_share() {
        let mut fixture = daily_test_snapshot([true; 3]);
        let usage = &mut fixture.sessions[0].tokens;
        usage.total_tokens = u64::MAX;
        usage.input_total = u64::MAX - 1;
        usage.output_total = 1;
        usage.cache_read = u64::MAX;
        let app = App::new(fixture);
        for width in [80, 112, 124] {
            let text = screen(&app, width, 21, false);
            let last = text.lines().rfind(|l| !l.trim().is_empty()).unwrap();
            assert!(
                last.contains('—')
                    && last.contains("18446744073.71B")
                    && last.trim_end().ends_with("100%"),
                "{last}"
            );
        }
    }

    #[test]
    fn date_range_preserves_number_badge_contrast() {
        let mut terminal = Terminal::new(TestBackend::new(112, 20)).unwrap();
        let app = App::new(daily_test_snapshot([true; 3]));
        let mut theme = Theme::detect();
        theme.monochrome = false;
        terminal
            .draw(|f| render(f, f.area(), &app, &theme))
            .unwrap();
        let cell = &terminal.backend().buffer()[(3, 3)];
        assert_eq!(cell.symbol(), "0");
        assert_eq!(Some(cell.fg), theme.tab_active().fg);
        assert_eq!(Some(cell.bg), theme.tab_active().bg);
    }

    #[test]
    fn today_in_claude_excludes_undated_and_main_workspace_tokens() {
        let mut claude = daily_test_snapshot([false, true, true]);
        let today = chrono::Local::now().date_naive();
        claude.sessions[0].key.client = Client::Claude;
        for bucket in &mut claude.sessions[0].daily {
            if bucket.day.is_some() {
                bucket.day = Some(today);
            }
        }
        claude.dates[0].day = Some(today);
        let mut app = App::with_snapshots(daily_test_snapshot([true; 3]), claude, None, true);
        app.switch_claude_subview(ViewTab::Overview);
        app.cycle_period_filter();
        let text = screen(&app, 112, 19, false);
        assert!(text.contains("Claude") && text.contains("300"), "{text}");
        assert!(!text.contains("GJC") && !text.contains("700"));
        assert!(text.contains("1d activity"));
    }

    #[test]
    fn monochrome_calendar_distinguishes_missing_zero_and_selected_days() {
        let mut app = App::new(daily_test_snapshot([true, true, false]));
        app.switch_tab(ViewTab::Dates);
        let end = app.selected_date_stats().unwrap().day.unwrap();
        app.trend_today = end;
        app.period_filter = crate::ui::app::PeriodFilter::SevenDays;
        let mut theme = Theme::default();
        theme.monochrome = true;
        let mut terminal = Terminal::new(TestBackend::new(40, 10)).unwrap();
        terminal
            .draw(|f| calendar(f, f.area(), &app, end, &theme))
            .unwrap();
        let buf = terminal.backend().buffer();
        let marker = |days: u64| {
            let day = end - Days::new(days);
            let pos = buf
                .area
                .positions()
                .find(|&p| calendar_day(buf.area, end, p) == Some(day))
                .unwrap();
            buf[pos].symbol()
        };
        assert_eq!(marker(0), "◆");
        assert_eq!(marker(1), "▄");
        assert_eq!(marker(6), "·");
        assert_eq!(marker(7), " ");
    }
}
