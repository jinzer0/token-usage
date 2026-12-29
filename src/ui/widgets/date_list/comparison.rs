use super::{
    App, Frame, Line, Margin, PaneFocus, Rect, Theme, TokenStats, breakdown, compact_count,
    date_window, delta,
};
use ratatui::{
    layout::Constraint,
    style::Modifier,
    widgets::{Cell, Row, Table},
};

fn rows(area: Rect, app: &App) -> std::ops::Range<usize> {
    if area.width < 60 || area.height < 6 {
        return 0..0;
    }
    date_window(app, usize::from(area.height - 2))
}

pub fn comparison_at(app: &App, area: Rect, row: u16) -> Option<usize> {
    let offset = row.checked_sub(area.y + 2)?;
    rows(area, app).nth(usize::from(offset))
}

pub fn render_comparison(frame: &mut Frame<'_>, area: Rect, app: &App, theme: &Theme) {
    let dates = rows(area, app);
    if dates.is_empty() {
        return;
    }
    let area = area.inner(Margin::new(2, 0));
    let title = Rect::new(area.x, area.y, area.width, 1);
    let focused = app.focus == PaneFocus::Dates;
    frame.render_widget(
        Line::styled(
            "Compare days",
            if focused {
                theme.focused_title()
            } else {
                theme.title()
            },
        ),
        title,
    );
    let hint = if dates.len() == app.visible_dates.len() {
        "Newest first  ·  [ ] select day".into()
    } else {
        format!(
            "{}–{} of {}  ·  [ ] select day",
            dates.start + 1,
            dates.end,
            app.visible_dates.len()
        )
    };
    frame.render_widget(
        Line::styled(hint, theme.muted_text()).right_aligned(),
        title,
    );

    let wide = area.width >= 66;
    let (widths, headers) = if wide {
        (
            [12, 7, 16, 10, 9, 7],
            [
                "  Date",
                "Tokens",
                "Δ vs last active",
                "Cache read",
                "New input",
                "Output",
            ],
        )
    } else {
        (
            [12, 7, 9, 8, 8, 7],
            ["  Date", "Tokens", "Δ prev", "Read", "New in", "Output"],
        )
    };
    let gap = (area.width - widths.iter().sum::<u16>()) / 5;
    let header = Row::new(headers.into_iter().enumerate().map(|(i, name)| {
        if i == 0 {
            Cell::from(name)
        } else {
            Cell::from(Line::from(name).right_aligned())
        }
    }))
    .style(theme.column_header());
    let selected = app.selected_date_position();
    let mut totals = Some(TokenStats::default());
    let mut items = Vec::new();
    let numeric = |text: String| Cell::from(Line::from(text).right_aligned());
    let usage = |label: String, tokens: &TokenStats, change: Cell<'static>| {
        let parts = breakdown(tokens);
        let part = |i: usize| {
            numeric(parts.map_or_else(|| "—".into(), |p| compact_count(p[i])))
                .style(theme.series(i))
        };
        Row::new([
            Cell::from(label),
            numeric(compact_count(tokens.total_tokens))
                .style(theme.number().add_modifier(Modifier::BOLD)),
            change,
            part(0),
            part(1),
            part(2),
        ])
    };
    for pos in dates.clone() {
        let index = app.visible_dates[pos];
        let Some(tokens) = app.date_tokens(index) else {
            return;
        };
        if let Some(total) = &mut totals
            && total.checked_add_assign(&tokens).is_err()
        {
            totals = None;
        }
        let active = selected == Some(pos);
        let marker = if active { "›" } else { " " };
        let day = app.snapshot.dates[index]
            .day
            .map_or_else(|| "Unknown".into(), |d| d.format("%m/%d  %a").to_string());
        let (change, color) = delta(app, pos, tokens.total_tokens, theme, compact_count)
            .unwrap_or_else(|| ("—".into(), theme.muted_text()));
        let style = if active {
            theme.selection(focused)
        } else {
            theme.primary_text()
        };
        items.push(
            usage(
                format!("{marker} {day}"),
                &tokens,
                numeric(change).style(color),
            )
            .style(style),
        );
    }

    // Never label a partial, scrolling window as the sum of all dates.
    let spare = area.height - 2 - dates.len() as u16;
    if spare >= 2
        && let Some(total) = totals
    {
        items.push(
            usage("  All days".into(), &total, Cell::default())
                .top_margin(1)
                .style(theme.title()),
        );
    }
    let table = Table::new(items, widths.map(Constraint::Length))
        .column_spacing(gap)
        .header(header);
    frame.render_widget(
        table,
        Rect::new(area.x, area.y + 1, area.width, area.height - 1),
    );
}
