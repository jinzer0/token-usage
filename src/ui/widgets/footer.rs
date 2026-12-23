use crate::ui::{
    app::{App, SearchMode, ViewTab},
    format,
    layout::LayoutMode,
    theme::Theme,
};
use ratatui::{
    Frame,
    layout::Rect,
    text::{Line, Span},
    widgets::Paragraph,
};

const GLOBAL: [(&str, &str); 2] = [("?", "help"), ("q", "quit")];
const SEPARATOR: &str = "   ";

pub fn render(frame: &mut Frame<'_>, area: Rect, app: &App, theme: &Theme, _mode: LayoutMode) {
    frame.buffer_mut().set_style(area, theme.band());
    let width = usize::from(area.width);
    let (prefix, text, suffix, keys) = if app.period_input.editing {
        (
            Span::styled(" Days (N): ", theme.hint_key()),
            Span::styled(app.period_input.query.as_str(), theme.primary_text()),
            "",
            [("Enter", "apply"), ("Esc", "cancel")].as_slice(),
        )
    } else if app.search.mode == SearchMode::Editing {
        (
            Span::styled(" Search: ", theme.hint_key()),
            Span::styled(app.search.query.as_str(), theme.primary_text()),
            "",
            [("Enter", "accept"), ("Esc", "cancel")].as_slice(),
        )
    } else if let Some(error) = &app.footer_error {
        (
            Span::styled(" ERROR ", theme.error()),
            Span::styled(error.as_str(), theme.error()),
            "",
            [("r", "retry"), GLOBAL[0], GLOBAL[1]].as_slice(),
        )
    } else if let Some(notice) = &app.footer_notice {
        (
            Span::raw(" "),
            Span::styled(notice.as_str(), theme.muted_text()),
            "",
            [("r", "reload"), GLOBAL[0], GLOBAL[1]].as_slice(),
        )
    } else if app.search.mode == SearchMode::Confirmed && !app.search.query.is_empty() {
        (
            Span::styled(
                if width < 44 { " /" } else { " Filter: /" },
                theme.hint_key(),
            ),
            Span::styled(app.search.query.as_str(), theme.hint_key()),
            " (Esc clear)",
            GLOBAL.as_slice(),
        )
    } else {
        let contextual: &[(&str, &str)] = if app.is_claude_workspace() {
            &[
                ("4", "view"),
                ("jk", "move"),
                ("1-3", "main"),
                ("Tab", "pane"),
                ("/", "search"),
                ("f/n", "period"),
                ("s", "sort"),
                ("v", "detail"),
                ("r", "reload"),
            ]
        } else {
            match app.tab {
                ViewTab::Sessions => &[
                    ("jk", "move"),
                    ("/", "search"),
                    ("Tab", "pane"),
                    ("s", "sort"),
                    ("c", "client"),
                    ("f/n", "period"),
                    ("d", "dates"),
                    ("v", "breakdown"),
                    ("r", "reload"),
                ],
                ViewTab::Dates => &[
                    ("[/]", "dates"),
                    ("jk", "move"),
                    ("Tab", "pane"),
                    ("/", "search"),
                    ("s", "sort"),
                    ("c", "client"),
                    ("f/n", "period"),
                    ("p", "pin"),
                    ("v", "breakdown"),
                    ("r", "reload"),
                ],
                ViewTab::Models => &[
                    ("jk", "move"),
                    ("Tab", "pane"),
                    ("s", "sort"),
                    ("c", "client"),
                    ("f/n", "period"),
                    ("/", "search"),
                    ("v", "breakdown"),
                    ("r", "reload"),
                ],
            }
        };
        let mut hints = vec![Span::raw(" ")];
        let global = fit_hints(GLOBAL.iter(), width, theme);
        let global_width: usize = global.iter().map(Span::width).sum();
        let available = width.saturating_sub(global_width + 2);
        hints.extend(fit_hints(contextual, available.saturating_sub(1), theme));
        let used: usize = hints.iter().map(Span::width).sum();
        hints.push(Span::raw(
            " ".repeat(width.saturating_sub(used + global_width + 1)),
        ));
        hints.extend(global);
        frame.render_widget(Line::from(hints), area);
        return;
    };

    let fixed_width = format::display_width(&prefix.content) + format::display_width(suffix);
    let gap = if app.period_input.editing || app.search.mode == SearchMode::Editing {
        " "
    } else {
        SEPARATOR
    };
    let available = width.saturating_sub(fixed_width + format::display_width(gap));
    let hints = fit_hints(keys.iter(), available, theme);
    let hint_width: usize = hints
        .iter()
        .map(|span| format::display_width(&span.content))
        .sum();
    let preview = format::truncate_ellipsis(&text.content, available.saturating_sub(hint_width));
    let mut spans = vec![
        prefix,
        Span::styled(preview, text.style),
        Span::styled(suffix, text.style),
    ];
    if !hints.is_empty() {
        spans.push(Span::styled(gap, theme.muted_text()));
        spans.extend(hints);
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn fit_hints<'a>(
    pairs: impl IntoIterator<Item = &'a (&'static str, &'static str)>,
    mut width: usize,
    theme: &Theme,
) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    for &(key, label) in pairs {
        let separator_width = if spans.is_empty() {
            0
        } else {
            format::display_width(SEPARATOR)
        };
        let group_width =
            separator_width + format::display_width(key) + 1 + format::display_width(label);
        if group_width > width {
            break;
        }
        width -= group_width;
        if separator_width > 0 {
            spans.push(Span::styled(SEPARATOR, theme.muted_text()));
        }
        spans.push(Span::styled(key, theme.hint_key()));
        spans.push(Span::styled(format!(" {label}"), theme.hint_desc()));
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend, style::Color};

    fn draw(terminal: &mut Terminal<TestBackend>, app: &App, mode: LayoutMode) -> String {
        terminal
            .draw(|frame| render(frame, frame.area(), app, &Theme::default(), mode))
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
    fn minimum_width_footer_keeps_controls_when_status_text_runs_long() {
        let mut app = App::new(crate::ui::app::daily_test_snapshot([true; 3]));
        let mut terminal = Terminal::new(TestBackend::new(40, 1)).unwrap();
        let mut check = |app: &App, expected: &[&str]| {
            let row = draw(&mut terminal, app, LayoutMode::Narrow);
            for hint in expected {
                assert!(row.contains(hint), "missing {hint}: {row}");
            }
            if app.footer_error.is_some() {
                assert_eq!(terminal.backend().buffer()[(1, 0)].fg, Color::Red);
            }
            row
        };

        check(&app, &["? help", "q quit", "jk move", "/ search"]);
        app.start_search();
        for ch in "界".repeat(40).chars() {
            app.push_search_char(ch);
        }
        let editing = check(&app, &["Search:", "…", "Enter accept", "Esc cancel"]);
        assert!(!editing.contains("? help") && !editing.contains("q quit"));
        app.confirm_search();
        check(&app, &["… (Esc clear)", "? help", "q quit"]);

        app.footer_notice = Some("Reloaded a very large snapshot".repeat(4));
        check(&app, &["…", "r reload", "? help", "q quit"]);
        app.footer_error = Some("Reload failed while reading the snapshot".repeat(4));
        check(&app, &["ERROR", "…", "r retry", "? help", "q quit"]);

        app.footer_error = None;
        app.start_period_input();
        for digit in "1234".chars() {
            app.push_period_digit(digit);
        }
        check(&app, &["Days (N): 1234", "Enter apply", "Esc cancel"]);
    }

    #[test]
    fn confirmed_search_shows_filter_badge_and_split_hint_styles() {
        let mut app = App::new(crate::ui::app::daily_test_snapshot([true; 3]));
        app.start_search();
        app.push_search_char('g');
        app.push_search_char('j');
        app.confirm_search();
        let mut terminal = Terminal::new(TestBackend::new(110, 1)).unwrap();
        let row = draw(&mut terminal, &app, LayoutMode::Wide);
        let buf = terminal.backend().buffer();
        assert!(row.contains("Filter: /gj (Esc clear)"));
        let byte_pos = row.find("q quit").unwrap();
        let q_col = row[..byte_pos].chars().count() as u16;
        assert_eq!(buf[(q_col, 0)].fg, Color::Cyan);
        assert_eq!(buf[(q_col + 2, 0)].fg, Color::Gray);
    }

    #[test]
    fn period_input_editing_renders_days_prompt_and_hints() {
        let mut app = App::new(crate::ui::app::daily_test_snapshot([true; 3]));
        app.start_period_input();
        app.push_period_digit('1');
        app.push_period_digit('4');
        let mut terminal = Terminal::new(TestBackend::new(80, 1)).unwrap();
        let row = draw(&mut terminal, &app, LayoutMode::Wide);
        assert!(row.contains("Days (N): 14"), "row: {row}");
        assert!(row.contains("Enter apply"), "row: {row}");
        assert!(row.contains("Esc cancel"), "row: {row}");
    }
}
