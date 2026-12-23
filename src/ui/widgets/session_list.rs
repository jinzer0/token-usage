use crate::{
    domain::Client,
    ui::{
        app::{App, PaneFocus, ViewTab},
        format,
        theme::Theme,
    },
};
use ratatui::{
    Frame,
    layout::Rect,
    style::Style,
    text::{Line, Span},
    widgets::{Block, List, ListItem},
};

fn rows_area(area: Rect) -> Rect {
    let inner = Block::bordered().inner(area);
    Rect::new(
        inner.x,
        inner.y.saturating_add(1),
        inner.width,
        inner.height.saturating_sub(1),
    )
}

pub(crate) fn row_at(area: Rect, row: u16) -> Option<usize> {
    let rows = rows_area(area);
    (rows.top()..rows.bottom())
        .contains(&row)
        .then(|| usize::from(row - rows.top()))
}

struct Columns {
    name: usize,
    client: usize,
    last: usize,
    tokens: usize,
}

impl Columns {
    fn row(
        &self,
        marker: &'static str,
        name: &str,
        client: (&'static str, Style),
        last: &str,
        total: &str,
        theme: &Theme,
    ) -> Line<'static> {
        let (client, client_style) = client;
        let client = if self.client == 1 {
            match client {
                "GJC" => "G",
                "OpenCode" => "O",
                "Claude" => "A",
                _ => "C",
            }
        } else {
            client
        };
        let name = format::truncate_ellipsis(name, self.name);
        let padding = self.name.saturating_sub(format::display_width(&name));
        Line::from(vec![
            Span::raw(marker),
            Span::styled(name, theme.primary_text()),
            Span::raw(" ".repeat(padding + 1)),
            Span::styled(
                format!("{client:<width$}", width = self.client),
                client_style,
            ),
            Span::styled(format::pad_left(last, self.last), theme.muted_text()),
            Span::styled(
                format!(" {} ", format::pad_left(total, self.tokens)),
                theme.number(),
            ),
        ])
    }
}

pub fn render(frame: &mut Frame<'_>, area: Rect, app: &mut App, theme: &Theme) {
    let focused = app.focus == PaneFocus::Sessions;
    let title = if app.search.query.is_empty() {
        format!("Sessions · {}", app.sort.label())
    } else {
        format!("Sessions /{} · {}", app.search.query, app.sort.label())
    };
    let title = if app.tab == ViewTab::Dates && app.pinned_session.is_some() {
        format!("{title} · pinned")
    } else {
        title
    };
    let block = Block::bordered()
        .style(theme.surface())
        .border_style(if focused {
            theme.border_focused()
        } else {
            theme.border()
        })
        .title(Line::styled(
            format!(" {title} "),
            if focused {
                theme.selected_row()
            } else {
                theme.title()
            },
        ));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let rows = rows_area(area);
    let width = usize::from(inner.width);
    let totals: Vec<_> = app
        .filtered_sessions
        .iter()
        .map(|&idx| {
            app.display_session_tokens(idx)
                .map(|t| format::token_count(t.total_tokens))
                .unwrap_or_else(|| "—".into())
        })
        .collect();
    let tokens = totals
        .iter()
        .map(|s| format::display_width(s))
        .max()
        .unwrap_or(0)
        .max(6);
    // Two marker cells, a gap, the client column, another gap and a right inset.
    let client = if width >= 5 + 8 + tokens + 7 { 8 } else { 1 };
    let available = width.saturating_sub(5 + client + tokens);
    let last = if available >= 22 { 8 } else { 0 };
    let columns = Columns {
        name: available - last,
        client,
        last,
        tokens,
    };
    let mut header = columns.row(
        "  ",
        "Session",
        ("Client", theme.muted_text()),
        if last > 0 { "Last" } else { "" },
        "Tokens",
        theme,
    );
    for span in &mut header.spans {
        span.style = theme.muted_text();
    }
    frame.render_widget(
        header,
        Rect {
            height: inner.height.min(1),
            ..inner
        },
    );

    let selected = app.selected_filtered_position();
    let items = app
        .filtered_sessions
        .iter()
        .zip(totals)
        .enumerate()
        .map(|(pos, (&idx, total))| {
            let session = &app.snapshot.sessions[idx];
            let (client, style) = match session.key.client {
                Client::Codex => ("Codex", theme.client_codex()),
                Client::Gjc => ("GJC", theme.client_gjc()),
                Client::OpenCode => ("OpenCode", theme.client_opencode()),
                Client::Claude => ("Claude", theme.client_claude()),
            };
            let age = if last > 0 {
                session
                    .last_used_at
                    .map(|at| format::relative_time(at, app.snapshot.generated_at))
                    .unwrap_or_else(|| "—".into())
            } else {
                String::new()
            };
            ListItem::new(columns.row(
                if selected == Some(pos) { "› " } else { "  " },
                session.name.as_deref().unwrap_or(&session.key.id.0),
                (client, style),
                &age,
                &total,
                theme,
            ))
        });
    let list = List::new(items).highlight_style(if focused {
        theme.selected_row_focused()
    } else {
        theme.selected_row_unfocused()
    });
    frame.render_stateful_widget(list, rows, &mut app.session_list_state);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn hit_testing_excludes_title_headers_and_bottom_border() {
        let area = Rect::new(10, 5, 36, 5);
        assert_eq!(row_at(area, 5), None);
        assert_eq!(row_at(area, 6), None);
        assert_eq!(row_at(area, 7), Some(0));
        assert_eq!(row_at(area, 8), Some(1));
        assert_eq!(row_at(area, 9), None);
        assert_eq!(row_at(Rect::default(), 0), None);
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
        let mut wide = Terminal::new(TestBackend::new(50, 8)).unwrap();
        wide.draw(|frame| render(frame, frame.area(), &mut app, &Theme::default()))
            .unwrap();
        let wide_text: String = wide
            .backend()
            .buffer()
            .content()
            .iter()
            .skip(50)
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
