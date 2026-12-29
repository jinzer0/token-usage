use crate::ui::{app::App, format, theme::Theme};
use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    text::{Line, Span},
    widgets::{Block, Clear, Padding, Paragraph},
};

pub fn render(frame: &mut Frame<'_>, area: Rect, app: &App, theme: &Theme) {
    let width = usize::from(area.width.min(72).saturating_sub(2));
    let height = usize::from(area.height.saturating_sub(2));
    let roomy = width >= 62;
    let search = if app.tab == crate::ui::app::ViewTab::Models {
        "search models"
    } else if roomy {
        "search sessions or workspace paths"
    } else {
        "search sessions"
    };
    let mut lines = if roomy && height >= 20 {
        vec![
            group_header(theme, "Navigation"),
            hint(theme, "1 / 2 / 3", "Sessions / Dates / Models"),
            hint(theme, "4", "Claude isolated tab (press again for subviews)"),
            hint(
                theme,
                "5 / 6",
                "Overview / Flow · j/k or click model, Esc clear",
            ),
            hint(theme, "Tab / ←→", "focus pane · j/k or ↑↓ move"),
            hint(theme, "g / G", "first / last item · PgUp/PgDn page"),
            hint(theme, "[ / ]", "select date · Δ versus previous usage day"),
            hint(
                theme,
                "J/K / Pg",
                "scroll detail · exact totals in breakdown",
            ),
            Line::raw(""),
            group_header(theme, "Actions & Filters"),
            hint(theme, "c / f", "cycle client / period filter"),
            hint(theme, "F / n", "custom N days filter"),
            hint(theme, "d / p", "open pinned dates / toggle session pin"),
            hint(theme, "s", "sort · selected day in Dates, rank in Models"),
            hint(theme, "/", search),
            hint(
                theme,
                "v / t",
                "token breakdown / treemap in Sessions and Models",
            ),
            group_header(theme, "General"),
            hint(theme, "r", "reload (mouse click/wheel supported)"),
            hint(theme, "q / Ctrl+C", "quit (Esc clears active search first)"),
        ]
    } else {
        let compact = |key, short, full| hint(theme, key, if roomy { full } else { short });
        vec![
            group_header(theme, "Navigation"),
            compact(
                if roomy { "1–4 / 5 / 6" } else { "1/2/3/4" },
                "Sess/Date/Model/Claude",
                "Sessions / Dates / Models / Claude / Overview / Flow",
            ),
            compact(
                "Tab / j/k",
                "focus pane / move",
                "focus pane / move (also ↑↓)",
            ),
            compact(
                "[ / ]",
                "previous / next date",
                "date · Δ versus previous usage day",
            ),
            group_header(theme, "Actions & Filters"),
            compact(
                "c / f / s",
                "client / period / sort",
                "client / period / sort (selected day in Dates)",
            ),
            hint(theme, "/", search),
            hint(theme, "F / n", "custom N days filter"),
            compact(
                "d / p",
                "pinned dates / pin",
                "open pinned dates / toggle session pin",
            ),
            compact(
                "J/K / v / t",
                "scroll / breakdown",
                "scroll detail / breakdown / treemap",
            ),
            hint(theme, "r / Ctrl+C", "reload / quit"),
        ]
    };

    if roomy && height >= 22 {
        let mut counts = std::collections::BTreeMap::new();
        for session in &app.snapshot.sessions {
            *counts.entry(session.key.client).or_insert(0usize) += 1;
        }
        let sources = counts
            .iter()
            .map(|(client, count)| format!("{client} {count}"))
            .collect::<Vec<_>>()
            .join(" · ");
        let updated = app.snapshot.generated_at.with_timezone(&chrono::Local);
        lines.push(Line::default());
        lines.push(Line::styled(
            format!("  {sources}    {} local", updated.format("%H:%M:%S")),
            theme.muted_text(),
        ));
    }
    lines.retain(|line| {
        line.spans
            .iter()
            .map(|span| format::display_width(&span.content))
            .sum::<usize>()
            <= width
    });
    lines.truncate(height.saturating_sub(1));
    if height > 0 {
        lines.push(hint(theme, "? / Esc / q", "close help"));
    }

    let popup = centered(area, 72, lines.len().saturating_add(2) as u16);
    frame.render_widget(Clear, popup);
    frame.render_widget(
        Paragraph::new(lines).block(
            Block::default()
                .style(theme.band())
                .padding(Padding::uniform(1)),
        ),
        popup,
    );
}

fn group_header(theme: &Theme, title: &'static str) -> Line<'static> {
    Line::styled(format!(" {title}"), theme.border_focused())
}

fn hint(theme: &Theme, key: &'static str, label: &'static str) -> Line<'static> {
    Line::from(vec![
        Span::raw("  "),
        Span::styled(format!("{key:<12} "), theme.key_hint()),
        Span::styled(label, theme.primary_text()),
    ])
}

fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(area.width);
    let height = height.min(area.height);
    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length((area.height.saturating_sub(height)) / 2),
            Constraint::Length(height),
            Constraint::Min(0),
        ])
        .split(area);
    let horizontal = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Length((area.width.saturating_sub(width)) / 2),
            Constraint::Length(width),
            Constraint::Min(0),
        ])
        .split(vertical[1]);
    horizontal[1]
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn minimum_size_help_shows_complete_groups_and_close_hint() {
        let mut terminal = Terminal::new(TestBackend::new(40, 10)).unwrap();
        terminal
            .draw(|frame| {
                render(
                    frame,
                    frame.area(),
                    &App::new(crate::ui::app::daily_test_snapshot([true; 3])),
                    &Theme::default(),
                )
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        for (row, expected) in [
            (1, "Navigation"),
            (3, "focus pane / move"),
            (5, "Actions & Filters"),
            (7, "search sessions"),
            (8, "close help"),
        ] {
            let line: String = (0..40).map(|x| buffer[(x, row)].symbol()).collect();
            assert!(line.contains(expected), "missing {expected}: {line}");
        }
    }

    #[test]
    fn help_shows_grouped_headers_when_tall_and_fits_minimum_height() {
        let mut tall = Terminal::new(TestBackend::new(80, 24)).unwrap();
        tall.draw(|frame| {
            render(
                frame,
                frame.area(),
                &App::new(crate::ui::app::daily_test_snapshot([true; 3])),
                &Theme::default(),
            )
        })
        .unwrap();
        let tall_text: String = tall
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(tall_text.contains("Navigation"));
        assert!(tall_text.contains("Actions & Filters"));
        assert!(tall_text.contains("close help"));

        let mut short = Terminal::new(TestBackend::new(110, 12)).unwrap();
        short
            .draw(|frame| {
                render(
                    frame,
                    frame.area(),
                    &App::new(crate::ui::app::daily_test_snapshot([true; 3])),
                    &Theme::default(),
                )
            })
            .unwrap();
        let short_text: String = short
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(short_text.contains("close help"));
    }
}
