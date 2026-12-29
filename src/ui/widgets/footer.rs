use crate::ui::{
    app::{App, PaneFocus, SearchMode, ViewTab},
    format,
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

pub fn render(frame: &mut Frame<'_>, area: Rect, app: &App, theme: &Theme) {
    frame.buffer_mut().set_style(area, theme.band());
    let width = usize::from(area.width);
    if app.period_input.editing || app.search.mode == SearchMode::Editing {
        render_input(frame, area, app, theme);
        return;
    }
    let (prefix, text, suffix, keys) = if let Some(error) = &app.footer_error {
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
            if width < 55 {
                &GLOBAL[1..]
            } else {
                &[("r", "reload"), GLOBAL[0], GLOBAL[1]]
            },
        )
    } else if app.show_claude_guide() {
        frame.render_widget(
            Line::styled("  4 next view   r reload   q quit", theme.muted_text()),
            area,
        );
        return;
    } else if !app.tab.is_dashboard()
        && app.search.mode == SearchMode::Confirmed
        && !app.search.query.is_empty()
    {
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
        render_status(frame, area, app, theme);
        return;
    };

    let fixed_width = format::display_width(&prefix.content) + format::display_width(suffix);
    let available = width.saturating_sub(fixed_width + SEPARATOR.len());
    let hints = fit_hints(keys.iter(), available, theme);
    let hint_width: usize = hints
        .iter()
        .map(|span| format::display_width(&span.content))
        .sum();
    let room = available.saturating_sub(hint_width);
    let preview = format::truncate_ellipsis(&text.content, room);
    let mut spans = vec![
        prefix,
        Span::styled(preview, text.style),
        Span::styled(suffix, text.style),
    ];
    if !hints.is_empty() {
        spans.push(Span::raw(SEPARATOR));
        spans.extend(hints);
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

/// The app owns editing and the native cursor. Both prompts share the same
/// single-row field and keep the active end of long queries in view.
fn render_input(frame: &mut Frame<'_>, area: Rect, app: &App, theme: &Theme) {
    use ratcn::{InputState, InputWidget};
    use unicode_segmentation::UnicodeSegmentation;

    let (label, query, confirm) = if app.period_input.editing {
        ("Days (N):", app.period_input.query.as_str(), "apply")
    } else {
        ("Search:", app.search.query.as_str(), "accept")
    };
    // At 40 columns all four period digits and both actions need the full row.
    let inset = match area.width {
        0..=41 => 0,
        42..=79 => 1,
        _ => 3,
    };
    let input = area.inner(ratatui::layout::Margin::new(inset, 0));
    let prefix = Line::styled(label, theme.key_hint());
    let keys = [("Enter", confirm), ("Esc", "cancel")];
    let available = usize::from(input.width).saturating_sub(prefix.width() + 3);
    let suffix = Line::from(fit_hints(keys.iter(), available, theme));
    let room = available.saturating_sub(suffix.width());
    let preview = if format::display_width(query) > room {
        let mut remaining = room.saturating_sub(1);
        let mut start = query.len();
        for (idx, grapheme) in query.grapheme_indices(true).rev() {
            let w = format::display_width(grapheme);
            if w > remaining {
                break;
            }
            remaining -= w;
            start = idx;
        }
        format!("…{}", &query[start..])
    } else {
        query.to_owned()
    };
    let cursor = prefix.width() + 1 + format::display_width(&preview);
    let state = InputState::new(preview);
    frame.render_widget(
        InputWidget::new(&state)
            .style(theme.input_style())
            .prefix(prefix)
            .suffix(suffix),
        input,
    );
    frame.set_cursor_position((input.x + cursor as u16, input.y));
}

fn render_status(frame: &mut Frame<'_>, area: Rect, app: &App, theme: &Theme) {
    let width = usize::from(area.width);
    let inset = if width >= 80 { 3 } else { 1 };
    let toggle = ("v", if app.breakdown { "summary" } else { "detail" });
    let map = ("t", if app.treemap { "table" } else { "treemap" });
    let flow_filter = if app.is_claude_workspace() {
        ("f", "period")
    } else {
        ("c", "client")
    };
    let actions: &[(&str, &str)] = match app.focus {
        _ if app.tab == ViewTab::Flow && app.flow_focus.is_some() => &[
            ("j/k", "model"),
            ("Esc", "clear"),
            flow_filter,
            ("n", "days"),
            ("r", "reload"),
        ],
        _ if app.tab == ViewTab::Flow => &[
            ("j/k", "focus model"),
            flow_filter,
            ("n", "days"),
            ("r", "reload"),
        ],
        _ if app.tab.is_dashboard() && app.is_claude_workspace() => {
            &[("f", "period"), ("n", "days"), ("r", "reload")]
        }
        _ if app.tab.is_dashboard() => &[("c", "client"), ("n", "days"), ("r", "reload")],
        PaneFocus::Details => &[("j/k", "scroll"), toggle, ("Tab", "pane"), ("/", "search")],
        PaneFocus::Dates => &[
            ("[ ]", "day"),
            ("p", "pin"),
            ("Tab", "pane"),
            ("/", "search"),
        ],
        PaneFocus::Models | PaneFocus::Sessions
            if app.tab != crate::ui::app::ViewTab::Dates && width >= 80 =>
        {
            &[
                ("j/k", "move"),
                map,
                ("/", "search"),
                ("s", "sort"),
                toggle,
                ("Tab", "pane"),
            ]
        }
        PaneFocus::Models | PaneFocus::Sessions => &[
            ("j/k", "move"),
            ("/", "search"),
            ("s", "sort"),
            toggle,
            ("Tab", "pane"),
        ],
    };
    let (position, len) = match app.focus {
        _ if app.tab.is_dashboard() => (None, 0),
        PaneFocus::Dates => (app.selected_date_position(), app.visible_dates.len()),
        PaneFocus::Models => (app.selected_model_position(), app.model_rows.len()),
        PaneFocus::Details => (None, 0),
        PaneFocus::Sessions => (
            app.selected_filtered_position(),
            app.filtered_sessions.len(),
        ),
    };
    let mut right = Vec::new();
    if width >= 80
        && let Some(pos) = position
    {
        right.push(Span::styled(
            format!("{:02} / {len:02}     ", pos + 1),
            theme.muted_text(),
        ));
    }
    if width >= 116 {
        right.push(Span::styled(
            format!("{} · local    ", app.period_filter.label()),
            theme.muted_text(),
        ));
    }
    right.extend(fit_hints(GLOBAL.iter(), width, theme));
    let available =
        width.saturating_sub(2 * inset + right.iter().map(Span::width).sum::<usize>() + 2);
    let extra = if app.is_claude_workspace() {
        ("4", "view")
    } else {
        ("f", "period")
    };
    let left = fit_hints(
        actions.iter().chain(std::iter::once(&extra)),
        available,
        theme,
    );
    let status = area.inner(ratatui::layout::Margin::new(inset as u16, 0));
    frame.render_widget(Line::from(left), status);
    frame.render_widget(Line::from(right).right_aligned(), status);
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

    fn draw(terminal: &mut Terminal<TestBackend>, app: &App) -> String {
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
    fn minimum_width_footer_keeps_controls_when_status_text_runs_long() {
        let mut app = App::new(crate::ui::app::daily_test_snapshot([true; 3]));
        let mut terminal = Terminal::new(TestBackend::new(40, 1)).unwrap();
        let mut check = |app: &App, expected: &[&str]| {
            let row = draw(&mut terminal, app);
            for hint in expected {
                assert!(row.contains(hint), "missing {hint}: {row}");
            }
            if app.footer_error.is_some() {
                assert_eq!(terminal.backend().buffer()[(1, 0)].fg, Color::Red);
            }
            row
        };

        check(&app, &["? help", "q quit", "j/k move", "/ search"]);
        app.start_search();
        for ch in "界".repeat(40).chars() {
            app.push_search_char(ch);
        }
        app.push_search_char('Z');
        let editing = check(&app, &["Search:", "…", "Z", "Enter accept", "Esc cancel"]);
        assert!(!editing.contains("? help") && !editing.contains("q quit"));
        app.confirm_search();
        check(&app, &["… (Esc clear)", "? help", "q quit"]);

        app.footer_notice = Some("Reloaded a very large snapshot".repeat(4));
        check(&app, &["…", "q quit"]);
        app.footer_notice = Some("Period filter: last 9999d".into());
        check(&app, &["Period filter: last 9999d", "q quit"]);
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
        let row = draw(&mut terminal, &app);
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
        let row = draw(&mut terminal, &app);
        assert!(row.contains("Days (N): 14"), "row: {row}");
        assert!(row.contains("Enter apply"), "row: {row}");
        assert!(row.contains("Esc cancel"), "row: {row}");
    }
}
