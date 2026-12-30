mod charts;
pub(super) mod date_list;
mod flow;
mod footer;
pub(super) mod header;
mod help;
pub(super) mod models_view;
mod overview;
mod projects;
mod session_detail;
pub(super) mod session_list;
pub(super) mod table;
pub(super) mod treemap;

use crate::ui::{
    app::{App, ViewTab},
    layout,
    theme::Theme,
};
use ratatui::{
    Frame,
    layout::Rect,
    text::{Line, Span},
    widgets::{Paragraph, Wrap},
};

fn scrollable_detail<'a>(
    app: &mut App,
    lines: Vec<Line<'a>>,
    inner_width: u16,
    viewport_height: usize,
) -> Paragraph<'a> {
    let paragraph = Paragraph::new(lines).wrap(Wrap { trim: false });
    app.set_detail_metrics(paragraph.line_count(inner_width), viewport_height);
    paragraph.scroll((app.detail_scroll.min(u16::MAX as usize) as u16, 0))
}

fn render_scroll_indicator(frame: &mut Frame<'_>, area: Rect, app: &App, theme: &Theme) {
    if app.detail_max_scroll == 0 {
        return;
    }
    let total = app.detail_total_lines;
    let start = app.detail_scroll + 1;
    let end = app.detail_scroll + app.detail_viewport_height;
    let arrow = match (app.detail_scroll > 0, end < total) {
        (true, true) => "↕",
        (false, true) => "↓",
        _ => "↑",
    };
    let indicator = Span::styled(
        format!("L{start}-{end}/{total} {arrow}"),
        theme.muted_text(),
    );
    frame.render_widget(Line::from(indicator).right_aligned(), area);
}

pub fn render(frame: &mut Frame<'_>, app: &mut App) {
    render_with_theme(frame, app, &Theme::detect());
}

fn render_with_theme(frame: &mut Frame<'_>, app: &mut App, theme: &Theme) {
    paint(frame, app, theme);
    // Crossterm may emit an empty SGR reset for a color change under NO_COLOR.
    // Drop colors before diffing so underline, bold and reverse video survive.
    if theme.monochrome {
        for cell in &mut frame.buffer_mut().content {
            cell.fg = ratatui::style::Color::Reset;
            cell.bg = ratatui::style::Color::Reset;
            cell.underline_color = ratatui::style::Color::Reset;
        }
    }
}

fn paint(frame: &mut Frame<'_>, app: &mut App, theme: &Theme) {
    let area = frame.area();
    frame.buffer_mut().set_style(area, theme.surface());
    let layout = layout::for_app(area, app);
    if layout.mode == layout::LayoutMode::TooSmall {
        app.flow_nodes.clear();
        app.flow_comparison = None;
        let message = match app.tab {
            ViewTab::Dates => {
                "Enlarge terminal for Dates\nMinimum: 80x16 or 110x12\n1 Sessions · ? help · q quit"
            }
            ViewTab::Models => {
                "Enlarge terminal for Models\n3 Models needs 80x14\n1 Sessions · ? help · q quit"
            }
            ViewTab::Overview | ViewTab::Flow => {
                "Enlarge terminal for analytics\nMinimum: 80x16\n1 Sessions · ? help · q quit"
            }
            ViewTab::Sessions => "Enlarge terminal\nMinimum: 40x10\nq quit",
        };
        frame.render_widget(Paragraph::new(message), area);
        if app.help_visible
            && layout::mode_for(area.width, area.height) != layout::LayoutMode::TooSmall
        {
            help::render(frame, area, app, theme);
        }
        return;
    }
    header::render(frame, layout.header, app, theme);
    if app.show_claude_guide() {
        app.flow_nodes.clear();
        app.flow_comparison = None;
        app.set_detail_metrics(0, 0);
        let body = Rect::new(
            area.x,
            layout.header.bottom(),
            area.width,
            layout.footer.y - layout.header.bottom(),
        );
        claude_guide(frame, body, app, theme);
    } else {
        paint_panels(frame, layout, app, theme);
    }
    footer::render(frame, layout.footer, app, theme);
    if app.help_visible {
        help::render(frame, area, app, theme);
    }
}

fn paint_panels(frame: &mut Frame<'_>, layout: layout::AppLayout, app: &mut App, theme: &Theme) {
    match app.tab {
        ViewTab::Overview => overview::render(frame, layout.detail, app, theme),
        ViewTab::Flow => flow::render(frame, layout.detail, app, theme),
        ViewTab::Models => models_view::render(frame, layout, app, theme),
        ViewTab::Dates | ViewTab::Sessions => {
            if let Some(dates) = layout.dates {
                date_list::render(frame, dates, app, theme);
            }
            if let Some(sessions) = layout.sessions {
                if app.treemap {
                    treemap::render_expanded(frame, sessions, app, theme);
                } else {
                    session_list::render(frame, sessions, app, theme);
                }
            }
            if let Some(area) = layout.comparison {
                date_list::render_comparison(frame, area, app, theme);
            }
            if let Some(area) = layout.projects {
                projects::render(frame, area, app, theme);
            }
            session_detail::render(frame, layout.detail, app, theme, layout.mode);
        }
    }
}

fn claude_guide(frame: &mut Frame<'_>, area: Rect, app: &App, theme: &Theme) {
    use crate::ui::format::{single_line, truncate_ellipsis};
    let counts = &app.snapshot.source_counts;
    let width = area.width.saturating_sub(4).min(86);
    let roots = counts
        .roots_scanned
        .iter()
        .map(|path| ("Scanned", path))
        .chain(counts.missing_roots.iter().map(|path| ("Missing", path)));
    let mut lines = vec![
        Line::styled("Claude Code  ·  No usage sessions", theme.title()),
        Line::styled(
            format!(
                "{} files  ·  {} skipped  ·  {} errors",
                counts.files_scanned, counts.records_skipped, counts.errors
            ),
            theme.muted_text(),
        ),
    ];
    if area.height >= 12 {
        lines.push(Line::default());
        lines.push(Line::styled("Local sources", theme.column_header()));
    }
    for (status, path) in roots.take(usize::from(area.height.saturating_sub(9).clamp(1, 5))) {
        let path = single_line(&path.to_string_lossy());
        lines.push(Line::from(vec![
            Span::styled(format!("{status}  "), theme.header()),
            Span::styled(
                truncate_ellipsis(&path, usize::from(width.saturating_sub(9))),
                theme.primary_text(),
            ),
        ]));
    }
    let filtered = counts
        .records_time_filtered
        .saturating_add(counts.records_missing_timestamp_filtered);
    if area.height >= 12 {
        lines.push(Line::default());
    }
    if filtered > 0 {
        lines.push(Line::styled(
            format!("{filtered} excluded by date"),
            theme.primary_text(),
        ));
        lines.push(Line::styled(
            "Widen or remove the date filter",
            theme.muted_text(),
        ));
        lines.push(Line::styled("--since / --until / --today", theme.number()));
    } else {
        if area.height >= 12 {
            lines.push(Line::styled(
                "Check for Claude Code .jsonl logs.",
                theme.primary_text(),
            ));
        }
        lines.push(Line::styled(
            "Set CLAUDE_CONFIG_DIR or run",
            theme.muted_text(),
        ));
        lines.push(Line::styled(
            "token-usage --tui --claude-home DIR",
            theme.number(),
        ));
    }
    lines.push(Line::styled(
        "r  Rescan    1  Sessions    ?  Help",
        theme.key_hint(),
    ));
    let top = area.y + area.height.saturating_sub(lines.len() as u16) / 3;
    let panel = Rect::new(
        area.x + (area.width - width) / 2,
        top,
        width,
        area.bottom() - top,
    );
    frame.render_widget(Paragraph::new(lines), panel);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        aggregate::aggregate,
        domain::{Client, ReasoningEffort, SessionId, SessionKey, TokenStats, UsageRecord},
        scan::ParseResult,
    };
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn detail_scroll_counts_word_wrapping_and_reaches_last_line() {
        use ratatui::{buffer::Buffer, layout::Rect, widgets::Widget};

        let mut app = App::new(aggregate(vec![]).unwrap());
        app.detail_scroll = 100;
        let paragraph =
            scrollable_detail(&mut app, vec![Line::from("aaaaaa bbbbbb cccccc")], 10, 2);
        assert_eq!(app.detail_total_lines, 3);
        assert_eq!(app.detail_scroll, 1);
        let area = Rect::new(0, 0, 10, 2);
        let mut buffer = Buffer::empty(area);
        paragraph.render(area, &mut buffer);
        let last_row: String = buffer.content()[10..].iter().map(|c| c.symbol()).collect();
        assert!(last_row.contains("cccccc"));
    }

    fn screen(terminal: &Terminal<TestBackend>) -> String {
        terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect()
    }

    fn draw(app: &mut App, width: u16, height: u16) -> Terminal<TestBackend> {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| render(frame, app)).unwrap();
        terminal
    }

    fn source_snapshot() -> crate::aggregate::AggregateSnapshot {
        let mut result = ParseResult::empty(Client::Gjc, "render-fixture".into());
        for (client, name, model) in [
            (Client::OpenCode, "opencode-root", "claude-opencode"),
            (Client::Codex, "codex-root", "gpt-codex"),
            (Client::Gjc, "gjc-root", "gpt-gjc"),
        ] {
            result.records.push(UsageRecord {
                session_key: SessionKey {
                    client,
                    id: SessionId("same".into()),
                },
                parent_session_key: None,
                message_id: None,
                source_path: "render-fixture".into(),
                source_line: None,
                started_at: None,
                session_name: Some(name.into()),
                workspace: None,
                model: model.into(),
                reasoning_effort: Some(ReasoningEffort::Custom("xhigh".into())),
                tokens: TokenStats {
                    total_tokens: 1000,
                    input_total: 700,
                    output_total: 300,
                    reasoning_known: 120,
                    reasoning_has_unknown: true,
                    ..Default::default()
                },
            });
        }
        aggregate(vec![result]).unwrap()
    }

    #[test]
    fn sessions_keep_client_model_effort_reasoning_and_all_totals() {
        let mut app = App::new(source_snapshot());
        app.selected_session = Some(SessionKey {
            client: Client::OpenCode,
            id: SessionId("same".into()),
        });
        app.rebuild_filter();
        let text = screen(&draw(&mut app, 180, 40));
        for expected in [
            "1 Sessions",
            "2 Dates",
            "opencode-root",
            "Client",
            "Tokens",
            "Last",
            "codex-root",
            "gjc-root",
            "OPENCODE",
            "claude-opencode",
            "xhigh",
            "reasoning",
            "120+",
            "Total 1000",
            "3 sessions",
            "Last used",
        ] {
            assert!(text.contains(expected), "missing {expected}: {text}");
        }
        app.help_visible = true;
        let help = screen(&draw(&mut app, 180, 40));
        assert!(help.contains("codex 1 · gjc 1 · opencode 1"));
        app.help_visible = false;
        app.breakdown = true;
        let text = screen(&draw(&mut app, 180, 40));
        assert!(text.contains("INPUT") && text.contains("REASONING"));
        assert!(text.contains("Cache write 0") && text.contains("some unknown"));
    }

    #[test]
    fn dates_minimum_three_panes_and_scoped_detail_are_visible() {
        let mut app = App::new(crate::ui::app::daily_test_snapshot([true; 3]));
        app.switch_tab(ViewTab::Dates);
        let text = screen(&draw(&mut app, 110, 12));
        for expected in [
            "Dates · All sessions",
            "Sessions (1)",
            "Last used",
            "day-new",
            "Total 300",
            "Δ prev usage day",
        ] {
            assert!(text.contains(expected), "missing {expected}: {text}");
        }
        assert!(!text.contains("day-old") && !text.contains("day-unknown"));
        let scope = app.selected_date;
        let session = app.selected_session.clone();
        for (width, height) in [(109, 12), (110, 11), (40, 12)] {
            let text = screen(&draw(&mut app, width, height));
            assert!(text.contains("Enlarge terminal for Dates") && text.contains("110x12"));
            assert!(!text.contains("day-new"));
            assert_eq!(app.selected_date, scope);
            assert_eq!(app.selected_session, session);
        }
        let text = screen(&draw(&mut app, 140, 30));
        assert!(text.contains("day-new"));
        app.move_date(1);
        let text = screen(&draw(&mut app, 140, 30));
        assert!(text.contains("day-old") && text.contains("Total 100"));
        assert!(!text.contains("day-new"));
        app.move_date(1);
        let text = screen(&draw(&mut app, 140, 30));
        assert!(text.contains("Unknown date") && text.contains("day-unknown"));
    }

    #[test]
    fn pin_resize_search_and_help_keep_honest_scope_labels() {
        let mut app = App::new(crate::ui::app::daily_test_snapshot([true; 3]));
        app.open_session_dates();
        let key = app.pinned_session.clone();
        let text = screen(&draw(&mut app, 140, 30));
        assert!(text.contains("Dates · Pinned") && text.contains("all 300"));
        draw(&mut app, 20, 6);
        assert_eq!(app.pinned_session, key);
        app.start_search();
        app.push_search_char('#');
        let text = screen(&draw(&mut app, 140, 30));
        assert!(text.contains("No matching sessions") && text.contains("Search:"));
        assert!(text.contains("Dates · All sessions"));
        app.cancel_search();
        app.help_visible = true;
        let text = screen(&draw(&mut app, 110, 12));
        for expected in [
            "Sessions / Dates / Models",
            "previous usage day",
            "selected day in Dates",
            "close help",
        ] {
            assert!(text.contains(expected), "missing {expected}: {text}");
        }
    }

    #[test]
    fn exact_extreme_totals_and_unicode_names_survive_minimum_width() {
        let mut result = ParseResult::empty(Client::Gjc, "extreme".into());
        for (at, total) in [
            ("2026-03-11T12:00:00Z", u64::MAX - 9),
            ("2026-03-10T12:00:00Z", 9),
        ] {
            result.records.push(UsageRecord {
                session_key: SessionKey {
                    client: Client::Gjc,
                    id: SessionId("long-id".repeat(20)),
                },
                parent_session_key: None,
                message_id: None,
                source_path: "extreme".into(),
                source_line: None,
                started_at: Some(at.parse().unwrap()),
                session_name: Some("한국어 세션 이름이 매우 긴 테스트 세션".into()),
                workspace: None,
                model: "原래 모델명".repeat(12),
                reasoning_effort: None,
                tokens: TokenStats {
                    total_tokens: total,
                    ..Default::default()
                },
            });
        }
        let mut app = App::new(aggregate(vec![result]).unwrap());
        app.switch_tab(ViewTab::Dates);
        let terminal = draw(&mut app, 110, 12);
        let text = screen(&terminal);
        assert!(text.contains(&format!("Total {}", u64::MAX - 9)));
        let dates = terminal
            .backend()
            .buffer()
            .content()
            .chunks(110)
            .flat_map(|row| row[..24].iter().map(|cell| cell.symbol()))
            .collect::<String>();
        assert!(
            dates.contains(&crate::ui::format::token_count(u64::MAX - 9)),
            "clipped date total: {dates}"
        );
        assert!(
            dates.contains(&format!(
                "+{}",
                crate::ui::format::token_count(u64::MAX - 18)
            )),
            "clipped delta: {dates}"
        );
        assert!(text.contains("Δ prev usage day") && text.contains('…'));
    }

    #[test]
    fn raw_model_effort_and_cache_values_are_scrollable_at_three_pane_minimum() {
        let mut result = ParseResult::empty(Client::Gjc, "exact-fields".into());
        for (total, effort, unknown) in [
            (1001, ReasoningEffort::Low, false),
            (1002, ReasoningEffort::High, true),
        ] {
            result.records.push(UsageRecord {
                session_key: SessionKey {
                    client: Client::Gjc,
                    id: SessionId("raw-session".into()),
                },
                parent_session_key: None,
                message_id: None,
                source_path: "exact-fields".into(),
                source_line: None,
                started_at: Some("2026-03-11T12:00:00Z".parse().unwrap()),
                session_name: None,
                workspace: None,
                model: "same-model".into(),
                reasoning_effort: Some(effort),
                tokens: TokenStats {
                    cache_input_inconsistent: false,
                    total_tokens: total,
                    input_total: 9_000_000_030,
                    input_uncached: 29,
                    cache_read: 9_000_000_001,
                    cache_write: 7,
                    output_total: 17,
                    reasoning_known: 3,
                    reasoning_has_unknown: unknown,
                },
            });
        }
        let mut app = App::new(aggregate(vec![result]).unwrap());
        app.switch_tab(ViewTab::Dates);
        app.breakdown = true;
        let mut observed = String::new();
        for scroll in 0..80 {
            app.detail_scroll = scroll;
            observed.push_str(&screen(&draw(&mut app, 110, 12)));
        }
        for exact in [
            "Model exact total 2003",
            "Effort low exact total 1001",
            "Effort high exact total 1002",
            "INPUT 9000000030",
            "Uncached 29",
            "Cache read 9000000001",
            "Cache write 7",
            "OUTPUT 17",
            "REASONING 3+ (some unknown)",
        ] {
            assert!(observed.contains(exact), "missing exact field {exact}");
        }
    }

    #[test]
    fn empty_zero_size_errors_and_notice_do_not_mutate_selection() {
        let mut app = App::new(aggregate(vec![]).unwrap());
        for (width, height) in [(0, 0), (1, 1), (20, 6), (40, 10), (110, 12)] {
            draw(&mut app, width, height);
            assert!(app.selected_session.is_none());
        }
        app.switch_tab(ViewTab::Dates);
        let text = screen(&draw(&mut app, 110, 12));
        assert!(text.contains("No usage sessions"));
        app.footer_error = Some("token aggregate overflow in total_tokens".into());
        let text = screen(&draw(&mut app, 140, 30));
        assert!(
            text.contains("ERROR") && text.contains("r retry") && text.contains("total_tokens")
        );
        app.footer_error = None;
        app.footer_notice = Some("Date gone; selection recovered".into());
        let text = screen(&draw(&mut app, 110, 12));
        assert!(text.contains("Date gone") && text.contains("q quit"));
    }

    #[test]
    fn analytics_follow_available_space_and_include_the_entire_filter_peak() {
        use crate::ui::app::PeriodFilter;
        let mut app = App::new(crate::ui::app::daily_test_snapshot([true; 3]));
        assert!(screen(&draw(&mut app, 160, 45)).contains("Recent days"));
        assert!(!screen(&draw(&mut app, 100, 16)).contains("Recent days"));
        app.switch_main_tab(ViewTab::Overview);
        assert!(screen(&draw(&mut app, 160, 50)).contains("7 days ending"));
        app.switch_main_tab(ViewTab::Models);
        let mut point = app.trend_points.remove(0);
        point.tokens = 3000;
        let day = point.day;
        app.trend_points = vec![point];
        app.trend_today = day + chrono::Days::new(29);
        app.period_filter = PeriodFilter::ThirtyDays;
        let text = screen(&draw(&mut app, 160, 34));
        assert!(text.contains("30d") && text.contains(&format!("peak {day} 3.0")));
        assert!(text.contains("period avg 100/d"));
        app.period_filter = PeriodFilter::CustomDays(90);
        assert!(screen(&draw(&mut app, 160, 34)).contains(&format!("peak {day} 3.0")));
    }

    #[test]
    fn resize_preserves_selection_and_reflows_panels_in_place() {
        let snapshot = crate::ui::app::daily_test_snapshot([true; 3]);
        let mut app = App::with_snapshots(snapshot.clone(), snapshot, None, false);
        let mut terminal = Terminal::new(TestBackend::new(160, 34)).unwrap();
        for tab in [
            ViewTab::Sessions,
            ViewTab::Dates,
            ViewTab::Models,
            ViewTab::Overview,
            ViewTab::Flow,
        ] {
            app.switch_main_tab(tab);
            if tab == ViewTab::Models {
                app.select_model_at(2);
            }
            if tab == ViewTab::Dates {
                app.select_date_at(1);
            }
            let selected = (
                app.selected_index(),
                app.selected_date_position(),
                app.selected_model_position(),
            );
            for (w, h) in [
                (160, 34),
                (110, 22),
                (109, 21),
                (80, 16),
                (40, 10),
                (20, 5),
                (100, 24),
                (200, 50),
            ] {
                terminal.backend_mut().resize(w, h);
                let area = terminal.draw(|frame| render(frame, &mut app)).unwrap().area;
                assert_eq!((area.width, area.height), (w, h));
                let layout = layout::for_app(area, &app);
                assert_eq!(
                    (
                        app.selected_index(),
                        app.selected_date_position(),
                        app.selected_model_position()
                    ),
                    selected
                );
                if w >= 110 && h >= 22 {
                    match tab {
                        ViewTab::Sessions => assert_eq!(
                            layout.sessions.unwrap().bottom(),
                            layout.projects.unwrap().y
                        ),
                        ViewTab::Dates => assert_eq!(
                            layout.sessions.unwrap().bottom(),
                            layout.comparison.unwrap().y
                        ),
                        ViewTab::Models => {
                            assert!(layout.adaptive_models);
                            assert_eq!(layout.models.unwrap().bottom(), layout.chart.unwrap().y);
                            assert_eq!(layout.chart.unwrap().bottom(), layout.footer.y);
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    #[test]
    fn empty_claude_shows_actual_roots_across_subviews_and_recovers_on_reload() {
        let main = crate::ui::app::daily_test_snapshot([true; 3]);
        let mut empty = aggregate(vec![]).unwrap();
        empty
            .source_counts
            .missing_roots
            .push("/custom/claude/projects".into());
        let mut app = App::with_snapshots(main.clone(), empty, None, true);
        for tab in [
            ViewTab::Sessions,
            ViewTab::Dates,
            ViewTab::Models,
            ViewTab::Overview,
            ViewTab::Flow,
        ] {
            app.switch_claude_subview(tab);
            let text = screen(&draw(&mut app, 110, 24));
            for label in [
                "Missing  /custom/claude/projects",
                "--claude-home DIR",
                "r  Rescan",
            ] {
                assert!(text.contains(label), "{label} missing on {tab:?}");
            }
        }
        app.switch_claude_subview(ViewTab::Sessions);
        assert!(screen(&draw(&mut app, 40, 10)).contains("r  Rescan"));
        app.snapshot.source_counts.records_time_filtered = 20;
        let guide = screen(&draw(&mut app, 40, 10));
        assert!(guide.contains("20 excluded by date") && guide.contains("r  Rescan"));
        assert!(!guide.contains("CLAUDE_CONFIG_DIR"));
        app.replace_snapshots(crate::cli::TuiSnapshots {
            main: main.clone(),
            claude: main,
        });
        assert!(!screen(&draw(&mut app, 110, 24)).contains("r  Rescan"));
    }

    #[test]
    fn monochrome_preserves_active_tab_and_workspace_markers_without_color_commands() {
        use ratatui::style::{Color, Modifier};
        let mut theme = Theme::default();
        theme.monochrome = true;
        let mut app = App::new(crate::ui::app::daily_test_snapshot([true; 3]));
        let mut terminal = Terminal::new(TestBackend::new(120, 28)).unwrap();
        for claude in [false, true] {
            if claude {
                app.switch_claude_subview(ViewTab::Overview);
            } else {
                app.switch_main_tab(ViewTab::Flow);
            }
            terminal
                .draw(|frame| render_with_theme(frame, &mut app, &theme))
                .unwrap();
            let buf = terminal.backend().buffer();
            assert!(buf.content.iter().all(|cell| cell.bg == Color::Reset
                && cell.fg == Color::Reset
                && cell.underline_color == Color::Reset));
            let marked = |row, modifier| {
                (0..120)
                    .map(|x| &buf[(x, row)])
                    .filter(|cell| cell.modifier.contains(modifier))
                    .map(|cell| cell.symbol())
                    .collect::<String>()
            };
            assert_eq!(
                marked(0, Modifier::REVERSED).trim(),
                if claude { "4 Claude" } else { "6 Flow" }
            );
            if claude {
                assert_eq!(marked(1, Modifier::UNDERLINED), "Overview");
            }
        }
    }

    #[test]
    fn detail_trends_follow_selection_and_unicode_names_fit() {
        let mut snapshot = crate::ui::app::daily_test_snapshot([true; 3]);
        snapshot.sessions[0].name = Some("♥️ this is a long string for a session name".into());
        let mut app = App::new(snapshot);
        draw(&mut app, 80, 24);
        assert!(screen(&draw(&mut app, 120, 24)).contains("·····▃█"));
        app.start_search();
        for ch in "long string".chars() {
            app.push_search_char(ch);
        }
        app.confirm_search();
        assert!(screen(&draw(&mut app, 120, 24)).contains("·····▃█"));
        app.cancel_search();
        app.switch_tab(ViewTab::Models);
        // The model inspector highlights the active day on the same calendar axis.
        let peak_day = |app: &mut App, index| {
            app.select_model_at(index);
            let theme = Theme::default();
            let mut terminal = Terminal::new(TestBackend::new(120, 24)).unwrap();
            terminal
                .draw(|frame| render_with_theme(frame, app, &theme))
                .unwrap();
            let peak = theme.heat(1, 1).bg.unwrap();
            let detail = layout::for_app(Rect::new(0, 0, 120, 24), app).detail;
            let buffer = terminal.backend().buffer();
            detail
                .positions()
                .map(|pos| &buffer[pos])
                .filter(|cell| cell.bg == peak)
                .map(|cell| cell.symbol())
                .collect::<String>()
        };
        let week = app.recent_days();
        assert_eq!(peak_day(&mut app, 1), week[6].format("%d").to_string());
        assert_eq!(peak_day(&mut app, 2), week[5].format("%d").to_string());
    }

    #[test]
    fn breakdown_reveals_components_before_scrolling() {
        let mut app = App::new(crate::ui::app::daily_test_snapshot([false, true, false]));
        let compact = screen(&draw(&mut app, 80, 19));
        assert!(compact.contains("1 session ·") && compact.contains("1 model "));
        app.toggle_breakdown();
        assert!(screen(&draw(&mut app, 40, 10)).contains("INPUT 200"));
        app.switch_tab(ViewTab::Models);
        if !app.breakdown {
            app.toggle_breakdown();
        }
        assert!(screen(&draw(&mut app, 80, 14)).contains("Uncached"));
    }

    #[test]
    fn models_tab_renders_trend_chart_list_detail_and_clamps_scroll() {
        let mut app = App::new(crate::ui::app::daily_test_snapshot([true; 3]));
        app.switch_tab(ViewTab::Models);

        let too_small = screen(&draw(&mut app, 79, 14));
        assert!(too_small.contains("3 Models needs 80x14"));
        let too_small = screen(&draw(&mut app, 40, 12));
        assert!(too_small.contains("1 Sessions · ? help · q quit"));
        app.help_visible = true;
        let help = screen(&draw(&mut app, 40, 12));
        assert!(help.contains("close help") && help.contains("search models"));
        app.help_visible = false;

        let text = screen(&draw(&mut app, 120, 30));
        for expected in [
            "Daily Trend",
            "All clients",
            "peak 2026-03-11 300",
            "avg 200/d",
            "Models (3)",
            "Tokens ↓",
            "day-unknown",
            "day-new",
            "day-old",
            "Cache hit rate",
            "Effort Breakdown",
            "Top Sessions",
        ] {
            assert!(text.contains(expected), "missing {expected}: {text}");
        }

        // Scroll past max gets clamped by render metrics
        app.detail_scroll = 9999;
        draw(&mut app, 120, 16);
        assert_eq!(app.detail_scroll, app.detail_max_scroll);
        let overflow_text = screen(&draw(&mut app, 120, 14));
        assert!(overflow_text.contains("L"), "missing scroll indicator");

        // Select second model and verify detail updates
        app.select_model_at(1);
        let text = screen(&draw(&mut app, 120, 30));
        assert!(text.contains("300 tokens"));
    }

    #[test]
    fn period_filter_scopes_session_list_and_session_detail_in_sessions_tab() {
        let now = chrono::Utc::now();
        let old = now - chrono::Duration::days(45);
        let mut result = ParseResult::empty(Client::Gjc, "period-scope".into());
        for (at, model, total) in [(old, "ancient-model", 9000), (now, "today-model", 250)] {
            result.records.push(UsageRecord {
                session_key: SessionKey {
                    client: Client::Gjc,
                    id: SessionId("scoped-session".into()),
                },
                parent_session_key: None,
                message_id: None,
                source_path: "period-scope".into(),
                source_line: None,
                started_at: Some(at),
                session_name: Some("Scoped".into()),
                workspace: None,
                model: model.into(),
                reasoning_effort: None,
                tokens: TokenStats {
                    total_tokens: total,
                    ..Default::default()
                },
            });
        }
        let mut app = App::new(aggregate(vec![result]).unwrap());
        let all_text = screen(&draw(&mut app, 120, 24));
        assert!(all_text.contains("Total 9250"));
        assert!(all_text.contains("ancient-model") && all_text.contains("today-model"));

        app.cycle_period_filter(); // Today
        let today_term = draw(&mut app, 120, 24);
        let today_text = screen(&today_term);
        assert!(
            today_text.contains("Total 250"),
            "today detail: {today_text}"
        );
        assert!(today_text.contains("today-model"));
        assert!(!today_text.contains("ancient-model"));
        let pane = layout::calculate(ratatui::layout::Rect::new(0, 0, 120, 24), ViewTab::Sessions)
            .sessions
            .unwrap();
        let session_pane: String = today_term
            .backend()
            .buffer()
            .content()
            .chunks(120)
            .flat_map(|row| {
                row[..usize::from(pane.right())]
                    .iter()
                    .map(|cell| cell.symbol())
            })
            .collect();
        assert!(session_pane.contains("250"), "session pane: {session_pane}");
        assert!(
            !session_pane.contains("9.2K"),
            "session pane leaked lifetime total: {session_pane}"
        );
    }

    #[test]
    fn detail_displays_workspace_and_multi_period_summary_and_workspace_is_searchable() {
        let now = chrono::Utc::now();
        let d5 = now - chrono::Duration::days(5);
        let d20 = now - chrono::Duration::days(20);
        let d45 = now - chrono::Duration::days(45);
        let mut result = ParseResult::empty(Client::Codex, "ws-period".into());
        for (at, total) in [(now, 100), (d5, 200), (d20, 400), (d45, 800)] {
            result.records.push(UsageRecord {
                session_key: SessionKey {
                    client: Client::Codex,
                    id: SessionId("ws-sess".into()),
                },
                parent_session_key: None,
                message_id: None,
                source_path: "ws-period".into(),
                source_line: None,
                started_at: Some(at),
                session_name: Some("Workspace Session".into()),
                workspace: Some("/opt/projects/token-usage".into()),
                model: "gpt-5".into(),
                reasoning_effort: None,
                tokens: TokenStats {
                    total_tokens: total,
                    ..Default::default()
                },
            });
        }
        let mut app = App::new(aggregate(vec![result]).unwrap());
        let text = screen(&draw(&mut app, 140, 24));
        assert!(
            text.contains("Workspace /opt/projects/token-usage"),
            "{text}"
        );
        assert!(
            text.contains("Periods  today 100 · 7d 300 · 30d 700 · all 1.5K"),
            "{text}"
        );

        // Apply custom 14d filter via interactive period input
        app.start_period_input();
        app.push_period_digit('1');
        app.push_period_digit('4');
        app.confirm_period_input();
        let custom_text = screen(&draw(&mut app, 140, 24));
        assert!(custom_text.contains("14d 300"), "{custom_text}");
        assert!(custom_text.contains("Total 300"), "{custom_text}");

        // Search by workspace path matches session
        app.start_search();
        for ch in "projects/token-usage".chars() {
            app.push_search_char(ch);
        }
        app.confirm_search();
        assert_eq!(app.filtered_sessions.len(), 1);
    }

    #[test]
    fn claude_tab_is_isolated_with_independent_subviews_and_state() {
        let mut main_res = ParseResult::empty(Client::Gjc, "main-fixture".into());
        main_res.records.push(UsageRecord {
            session_key: SessionKey {
                client: Client::Gjc,
                id: SessionId("main-1".into()),
            },
            parent_session_key: None,
            message_id: None,
            source_path: "main-fixture".into(),
            source_line: None,
            started_at: Some("2026-03-11T10:00:00Z".parse().unwrap()),
            session_name: Some("Main GJC Session".into()),
            workspace: None,
            model: "gpt-main".into(),
            reasoning_effort: None,
            tokens: TokenStats {
                total_tokens: 500,
                input_total: 400,
                output_total: 100,
                ..Default::default()
            },
        });
        let mut claude_res = ParseResult::empty(Client::Claude, "claude-fixture".into());
        claude_res.records.push(UsageRecord {
            session_key: SessionKey {
                client: Client::Claude,
                id: SessionId("claude-1".into()),
            },
            parent_session_key: None,
            message_id: None,
            source_path: "claude-fixture".into(),
            source_line: None,
            started_at: Some("2026-03-11T12:00:00Z".parse().unwrap()),
            session_name: Some("Claude Isolated Session".into()),
            workspace: Some("/Users/dev/claude-repo".into()),
            model: "claude-opus-4-6".into(),
            reasoning_effort: None,
            tokens: TokenStats {
                cache_input_inconsistent: false,
                input_uncached: 100,
                cache_read: 500,
                cache_write: 200,
                input_total: 800,
                output_total: 200,
                total_tokens: 1000,
                reasoning_known: 0,
                reasoning_has_unknown: true,
            },
        });
        let main_snap = aggregate(vec![main_res]).unwrap();
        let claude_snap = aggregate(vec![claude_res]).unwrap();

        let mut app = App::with_snapshots(main_snap, claude_snap, None, false);

        // Main view shows Main session, does NOT leak Claude session/tokens, shows 4 Claude tab
        let main_text = screen(&draw(&mut app, 140, 24));
        assert!(main_text.contains("4 Claude"), "{main_text}");
        assert!(main_text.contains("Main GJC Session"), "{main_text}");
        assert!(main_text.contains("Total 500"), "{main_text}");
        assert!(
            !main_text.contains("Claude Isolated Session"),
            "{main_text}"
        );
        assert!(!main_text.contains("claude-opus-4-6"), "{main_text}");

        // Switch to 4 Claude tab
        app.open_claude_tab();
        assert!(app.is_claude_workspace());
        assert_eq!(app.tab, ViewTab::Sessions);
        let claude_text = screen(&draw(&mut app, 140, 24));
        assert!(claude_text.contains("CLAUDE"), "{claude_text}");
        assert!(
            claude_text.contains("Claude Isolated Session"),
            "{claude_text}"
        );
        assert!(claude_text.contains("claude-opus-4-6"), "{claude_text}");
        assert!(claude_text.contains("Total 1000"), "{claude_text}");
        assert!(!claude_text.contains("Main GJC Session"), "{claude_text}");

        // Pressing 4 again cycles Claude subviews: Sessions -> Dates -> Models -> Sessions
        app.open_claude_tab();
        assert!(app.is_claude_workspace());
        assert_eq!(app.tab, ViewTab::Dates);
        let claude_dates = screen(&draw(&mut app, 140, 24));
        assert!(
            claude_dates.contains("Claude Isolated Session"),
            "{claude_dates}"
        );

        app.open_claude_tab();
        assert!(app.is_claude_workspace());
        assert_eq!(app.tab, ViewTab::Models);
        let claude_models = screen(&draw(&mut app, 140, 24));
        assert!(claude_models.contains("claude-opus-4-6"), "{claude_models}");
        assert!(!claude_models.contains("gpt-main"), "{claude_models}");

        // Client filter cycle is a no-op inside Claude workspace
        app.cycle_client_filter();
        assert_eq!(app.client_filter, crate::ui::app::ClientScope::All);

        // Returning to Main tab 1 restores Main workspace cleanly
        app.switch_main_tab(ViewTab::Sessions);
        assert!(!app.is_claude_workspace());
        let back_main = screen(&draw(&mut app, 140, 24));
        assert!(back_main.contains("Main GJC Session"), "{back_main}");
        assert!(
            !back_main.contains("Claude Isolated Session"),
            "{back_main}"
        );
    }
}
