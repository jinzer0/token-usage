use super::{
    app::{App, PaneFocus, SearchMode, ViewTab},
    layout,
    widgets::{
        date_list,
        header::{self, TabTarget},
        models_view, table, treemap,
    },
};
use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Position, Rect};

#[cfg(test)]
pub fn handle_key<F>(app: &mut App, key: KeyEvent, reload: &mut F) -> Result<bool>
where
    F: FnMut() -> Result<crate::aggregate::AggregateSnapshot>,
{
    handle_key_inner(app, key, |app| match reload() {
        Ok(snapshot) => app.replace_snapshot(snapshot),
        Err(e) => app.footer_error = Some(format!("reload failed: {e:#}")),
    })
}

pub fn handle_key_snapshots<F>(app: &mut App, key: KeyEvent, reload: &mut F) -> Result<bool>
where
    F: FnMut() -> Result<crate::cli::TuiSnapshots>,
{
    handle_key_inner(app, key, |app| match reload() {
        Ok(snapshots) => app.replace_snapshots(snapshots),
        Err(e) => app.footer_error = Some(format!("reload failed: {e:#}")),
    })
}

fn handle_key_inner<R>(app: &mut App, key: KeyEvent, mut on_reload: R) -> Result<bool>
where
    R: FnMut(&mut App),
{
    // A completed action's notice lasts until the next command. A failed
    // reload is different: its error remains visible until a successful retry.
    app.footer_notice = None;
    if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
        return Ok(true);
    }
    if app.help_visible {
        match key.code {
            KeyCode::Char('?') | KeyCode::Esc | KeyCode::Char('q') => app.help_visible = false,
            _ => {}
        }
        return Ok(false);
    }
    if app.period_input.editing {
        match key.code {
            KeyCode::Esc => app.cancel_period_input(),
            KeyCode::Enter => app.confirm_period_input(),
            KeyCode::Backspace => app.pop_period_digit(),
            KeyCode::Char(ch)
                if ch.is_ascii_digit() && !key.modifiers.contains(KeyModifiers::CONTROL) =>
            {
                app.push_period_digit(ch)
            }
            _ => {}
        }
        return Ok(false);
    }
    if app.search.mode == SearchMode::Editing {
        match key.code {
            KeyCode::Esc => app.cancel_search(),
            KeyCode::Enter => app.confirm_search(),
            KeyCode::Backspace => app.pop_search_char(),
            KeyCode::Char(ch) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                app.push_search_char(ch)
            }
            _ => {}
        }
        return Ok(false);
    }
    match key.code {
        KeyCode::Char('q') => return Ok(true),
        KeyCode::Esc if app.tab == ViewTab::Flow && app.flow_focus.is_some() => {
            app.flow_focus = None;
        }
        KeyCode::Esc => {
            if app.search.mode == SearchMode::Confirmed || !app.search.query.is_empty() {
                app.cancel_search();
            } else {
                return Ok(true);
            }
        }
        KeyCode::Char('1') => app.switch_main_tab(ViewTab::Sessions),
        KeyCode::Char('2') => app.switch_main_tab(ViewTab::Dates),
        KeyCode::Char('3') => app.switch_main_tab(ViewTab::Models),
        KeyCode::Char('4') => app.open_claude_tab(),
        KeyCode::Char('5') => app.switch_main_tab(ViewTab::Overview),
        KeyCode::Char('6') => app.switch_main_tab(ViewTab::Flow),
        KeyCode::Char('t')
            if !app.show_claude_guide()
                && matches!(app.tab, ViewTab::Sessions | ViewTab::Models) =>
        {
            app.treemap = !app.treemap;
            app.focus = if app.tab == ViewTab::Models {
                PaneFocus::Models
            } else {
                PaneFocus::Sessions
            };
        }
        KeyCode::Char('m') if app.is_claude_workspace() => {
            app.switch_claude_subview(ViewTab::Models)
        }
        KeyCode::Char('c') => app.cycle_client_filter(),
        KeyCode::Char('f') => app.cycle_period_filter(),
        KeyCode::Char('F') | KeyCode::Char('n') => app.start_period_input(),
        KeyCode::Char('?') => app.help_visible = true,
        KeyCode::Char('r') => on_reload(app),
        _ if app.show_claude_guide() => {}
        _ if app.tab == ViewTab::Flow => match key.code {
            KeyCode::Down | KeyCode::Right | KeyCode::Char('j') => app.move_flow(1),
            KeyCode::Up | KeyCode::Left | KeyCode::Char('k') => app.move_flow(-1),
            KeyCode::Home | KeyCode::Char('g') => {
                app.flow_focus = app.flow_nodes.first().map(|(name, _)| name.clone());
            }
            KeyCode::End | KeyCode::Char('G') => {
                app.flow_focus = app.flow_nodes.last().map(|(name, _)| name.clone());
            }
            _ => {}
        },
        _ if app.tab.is_dashboard() => {}
        KeyCode::BackTab | KeyCode::Left => app.move_focus(-1),
        KeyCode::Tab if key.modifiers.contains(KeyModifiers::SHIFT) => app.move_focus(-1),
        KeyCode::Tab | KeyCode::Right | KeyCode::Enter => app.move_focus(1),
        KeyCode::Down | KeyCode::Char('j') => app.move_down(),
        KeyCode::Up | KeyCode::Char('k') => app.move_up(),
        KeyCode::Char('g') | KeyCode::Home => app.move_first(),
        KeyCode::Char('G') | KeyCode::End => app.move_last(),
        // visible_dates is newest first, while the timeline reads left to right.
        KeyCode::Char('[') => app.move_date(1),
        KeyCode::Char(']') => app.move_date(-1),
        KeyCode::Char('J') => app.scroll_down(),
        KeyCode::Char('K') => app.scroll_up(),
        KeyCode::PageDown => app.page_down(),
        KeyCode::PageUp => app.page_up(),
        KeyCode::Char('v') => app.toggle_breakdown(),
        KeyCode::Char('d') => app.open_session_dates(),
        KeyCode::Char('p') => app.toggle_pin(),
        KeyCode::Char('s') => app.toggle_sort(),
        KeyCode::Char('/') => app.start_search(),
        _ => {}
    }
    Ok(false)
}

pub fn handle_mouse(app: &mut App, mouse: MouseEvent, area: Rect) -> bool {
    if app.help_visible || app.period_input.editing || app.search.mode == SearchMode::Editing {
        return false;
    }
    let l = layout::for_app(area, app);
    if l.mode == layout::LayoutMode::TooSmall {
        return false;
    }
    let col = mouse.column;
    let row = mouse.row;
    if app.show_claude_guide() && !contains(l.header, col, row) {
        return false;
    }
    match mouse.kind {
        MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
            app.footer_notice = None;
            let delta = if mouse.kind == MouseEventKind::ScrollDown {
                1
            } else {
                -1
            };
            if l.dates.is_some_and(|r| contains(r, col, row))
                || l.comparison.is_some_and(|r| contains(r, col, row))
            {
                app.move_date(delta);
            } else if l.sessions.is_some_and(|r| contains(r, col, row)) {
                app.move_selection(delta);
            } else if l.models.is_some_and(|r| contains(r, col, row)) {
                app.move_model(delta);
            } else if contains(l.detail, col, row) {
                if app.tab == ViewTab::Flow {
                    app.move_flow(delta);
                } else if delta > 0 {
                    app.scroll_down();
                } else {
                    app.scroll_up();
                }
            }
        }
        MouseEventKind::Down(MouseButton::Left) => {
            app.footer_notice = None;
            let position = Position::new(col, row);
            let target = header::tab_at(l.header, position, app.is_claude_workspace());
            if let Some(target) = target {
                match target {
                    TabTarget::Main(tab) => app.switch_main_tab(tab),
                    TabTarget::Claude => app.open_claude_tab(),
                    TabTarget::ClaudeSubview(tab) => app.switch_claude_subview(tab),
                }
                return true;
            }
            if app.tab == ViewTab::Flow && l.detail.contains(position) {
                if let Some((name, _)) = app
                    .flow_nodes
                    .iter()
                    .find(|(_, rect)| rect.contains(position))
                    .or_else(|| {
                        let rows = app.flow_comparison.filter(|rect| rect.contains(position))?;
                        app.flow_nodes.get(usize::from(row - rows.y))
                    })
                {
                    app.flow_focus = (app.flow_focus.as_ref() != Some(name)).then(|| name.clone());
                }
            } else if let Some(chart) = l.chart
                && !l.adaptive_models
                && !app.treemap
                && chart.contains(position)
            {
                let (_, map) = treemap::chart_split(chart);
                if map.contains(position)
                    && let Some(pos) = treemap::at(app, map, position)
                {
                    app.focus = PaneFocus::Models;
                    app.select_model_at(pos);
                }
            } else if let Some(r) = l.comparison
                && r.contains(position)
            {
                app.focus = PaneFocus::Dates;
                if let Some(pos) = date_list::comparison_at(app, r, row) {
                    app.select_date_at(pos);
                }
            } else if let Some(r) = l.dates
                && contains(r, col, row)
            {
                app.focus = PaneFocus::Dates;
                if let Some(pos) = date_list::date_at(app, r, col, row) {
                    app.select_date_at(pos);
                }
            } else if let Some(r) = l.sessions
                && contains(r, col, row)
            {
                app.focus = PaneFocus::Sessions;
                let pos = if app.treemap {
                    treemap::at(app, treemap::expanded_area(r), position)
                } else {
                    table::row_at(r, row).map(|offset| app.session_list_state.offset() + offset)
                };
                if let Some(pos) = pos {
                    app.select_session_at(pos);
                }
            } else if let Some(r) = l.models
                && contains(r, col, row)
            {
                app.focus = PaneFocus::Models;
                let pos = if app.treemap {
                    treemap::at(app, treemap::expanded_area(r), position)
                } else {
                    let offset = if l.adaptive_models {
                        models_view::row_at(r, app.model_rows.len(), row)
                    } else {
                        table::row_at(r, row)
                    };
                    offset.map(|offset| app.model_list_state.offset() + offset)
                };
                if let Some(pos) = pos {
                    app.select_model_at(pos);
                }
            } else if contains(l.detail, col, row) {
                app.focus = PaneFocus::Details;
            }
        }
        _ => return false,
    }
    true
}

fn contains(rect: Rect, col: u16, row: u16) -> bool {
    col >= rect.x && col < rect.right() && row >= rect.y && row < rect.bottom()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::app::{ClientScope, PeriodFilter, SessionSort, daily_test_snapshot};
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn pointer_motion_does_not_request_a_redraw() {
        let mut app = App::new(daily_test_snapshot([true; 3]));
        let area = Rect::new(0, 0, 112, 24);
        let mut mouse = MouseEvent {
            kind: MouseEventKind::Moved,
            column: 3,
            row: 12,
            modifiers: KeyModifiers::NONE,
        };
        assert!(!handle_mouse(&mut app, mouse, area));
        mouse.kind = MouseEventKind::Down(MouseButton::Left);
        assert!(handle_mouse(&mut app, mouse, area));
    }

    fn click_rendered_label(app: &mut App, width: u16, row: u16, label: &str) {
        click_at_size(app, width, 16, row, label)
    }

    fn click_at_size(app: &mut App, width: u16, height: u16, row: u16, label: &str) {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        let area = terminal
            .draw(|frame| crate::ui::widgets::render(frame, app))
            .unwrap()
            .area;
        let buffer = terminal.backend().buffer();
        let text: String = (0..width).map(|x| buffer[(x, row)].symbol()).collect();
        let start = text
            .find(label)
            .unwrap_or_else(|| panic!("missing {label:?} at {width} columns: {text:?}"));
        let last_label_cell = crate::ui::format::display_width(&text[..start + label.len()]) - 1;
        handle_mouse(
            app,
            MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: u16::try_from(last_label_cell).unwrap(),
                row,
                modifiers: KeyModifiers::NONE,
            },
            area,
        );
    }

    #[test]
    fn comparison_and_chart_hitboxes_follow_resizes() {
        let mut app = App::new(daily_test_snapshot([true; 3]));
        app.switch_main_tab(ViewTab::Dates);
        let large = Rect::new(0, 0, 160, 34);
        let small = Rect::new(0, 0, 80, 16);
        let panel = layout::for_app(large, &app).comparison.unwrap();
        click_at_size(&mut app, 160, 34, panel.y + 3, "03/10");
        assert_eq!(app.selected_date_position(), Some(1));
        assert_eq!(app.focus, PaneFocus::Dates);
        assert!(layout::for_app(small, &app).comparison.is_none());
        let wheel = MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: panel.x + 4,
            row: panel.y + 3,
            modifiers: KeyModifiers::NONE,
        };
        assert!(handle_mouse(&mut app, wheel, large));
        assert_eq!(app.selected_date_position(), Some(2));
        app.switch_main_tab(ViewTab::Models);
        app.select_model_at(1);
        let chart = layout::for_app(large, &app).chart.unwrap();
        assert!(!layout::for_app(small, &app).adaptive_models);
        for point in [
            Position::new(chart.right() - 4, chart.y + 3),
            Position::new(chart.x + 1, chart.bottom() - 1),
        ] {
            handle_mouse(
                &mut app,
                MouseEvent {
                    kind: MouseEventKind::Down(MouseButton::Left),
                    column: point.x,
                    row: point.y,
                    modifiers: KeyModifiers::NONE,
                },
                large,
            );
            assert_eq!(app.selected_model_position(), Some(1));
        }
    }

    #[test]
    fn flow_focus_follows_rendered_order_and_stays_in_its_workspace() {
        let snapshot = daily_test_snapshot([true; 3]);
        let mut app = App::with_snapshots(snapshot.clone(), snapshot, None, false);
        let mut terminal = Terminal::new(TestBackend::new(120, 28)).unwrap();
        let mut draw = |app: &mut App| {
            terminal
                .draw(|frame| crate::ui::widgets::render(frame, app))
                .unwrap()
                .area
        };
        app.switch_main_tab(ViewTab::Flow);
        let area = draw(&mut app);
        assert_eq!(app.flow_nodes.len(), 3);
        let (first, rect) = app.flow_nodes[0].clone();
        let comparison = app.flow_comparison.unwrap();
        let click = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: comparison.x + 2,
            row: comparison.y + 1,
            modifiers: KeyModifiers::NONE,
        };
        assert!(handle_mouse(&mut app, click, area));
        assert_eq!(app.flow_focus.as_ref(), Some(&app.flow_nodes[1].0));
        assert!(handle_mouse(&mut app, click, area));
        assert!(app.flow_focus.is_none());
        let second = app.flow_nodes[1].0.clone();
        let mut mouse = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: rect.x,
            row: rect.y + rect.height / 2,
            modifiers: KeyModifiers::NONE,
        };
        assert!(handle_mouse(&mut app, mouse, area));
        assert_eq!(app.flow_focus.as_ref(), Some(&first));
        draw(&mut app);
        mouse.kind = MouseEventKind::ScrollDown;
        assert!(handle_mouse(&mut app, mouse, area));
        assert_eq!(app.flow_focus.as_ref(), Some(&second));
        app.switch_claude_subview(ViewTab::Flow);
        draw(&mut app);
        assert!(app.flow_focus.is_none());
        app.switch_main_tab(ViewTab::Flow);
        draw(&mut app);
        assert_eq!(app.flow_focus.as_ref(), Some(&second));
        let press =
            |app: &mut App, code| handle_key(app, key(code), &mut || unreachable!()).unwrap();
        assert!(!press(&mut app, KeyCode::Char('k')));
        assert_eq!(app.flow_focus.as_ref(), Some(&first));
        assert!(!press(&mut app, KeyCode::Esc));
        assert!(app.flow_focus.is_none());
        assert!(!press(&mut app, KeyCode::Down));
        assert_eq!(app.flow_focus.as_ref(), Some(&first));
        app.replace_snapshot(daily_test_snapshot([false; 3]));
        draw(&mut app);
        assert!(app.flow_focus.is_none());
        assert!(app.flow_nodes.is_empty());
    }

    #[test]
    fn dashboard_navigation_preserves_workspace_and_tab_settings() {
        let mut app = App::new(daily_test_snapshot([true; 3]));
        let press = |app: &mut App, c| {
            assert!(
                !handle_key(app, key(KeyCode::Char(c)), &mut || anyhow::bail!(
                    "unexpected reload"
                ))
                .unwrap()
            );
        };
        press(&mut app, 't');
        assert!(app.treemap);
        press(&mut app, '5');
        assert_eq!(app.tab, ViewTab::Overview);
        assert!(!app.treemap);
        press(&mut app, '/');
        assert_eq!(app.search.mode, SearchMode::Inactive);
        press(&mut app, '6');
        assert_eq!(app.tab, ViewTab::Flow);
        for width in [80, 96, 100, 112, 140] {
            click_at_size(&mut app, width, 24, 0, "5 Overview");
            assert_eq!(app.tab, ViewTab::Overview);
            click_at_size(&mut app, width, 24, 0, "6 Flow");
            assert_eq!(app.tab, ViewTab::Flow);
        }
        for tab in [
            ViewTab::Sessions,
            ViewTab::Dates,
            ViewTab::Models,
            ViewTab::Overview,
            ViewTab::Flow,
            ViewTab::Sessions,
        ] {
            press(&mut app, '4');
            assert!(app.is_claude_workspace());
            assert_eq!(app.tab, tab);
            assert!(!app.treemap);
        }
        click_at_size(&mut app, 112, 24, 1, "Overview");
        assert!(app.is_claude_workspace());
        assert_eq!(app.tab, ViewTab::Overview);
        click_at_size(&mut app, 112, 24, 1, "Flow");
        assert_eq!(app.tab, ViewTab::Flow);
        press(&mut app, '1');
        assert!(!app.is_claude_workspace());
        assert!(app.treemap);
        press(&mut app, '3');
        assert!(!app.treemap);
    }

    #[test]
    fn clicking_treemap_tiles_selects_the_corresponding_model() {
        let mut app = App::new(daily_test_snapshot([true; 3]));
        app.switch_tab(ViewTab::Models);
        let area = Rect::new(0, 0, 104, 28);
        let l = layout::for_app(area, &app);
        for expanded in [false, true] {
            app.treemap = expanded;
            app.select_model_at(0);
            let rect = if expanded {
                treemap::expanded_area(l.models.unwrap())
            } else {
                treemap::chart_split(l.chart.unwrap()).1
            };
            let pos = rect
                .positions()
                .find(|&p| treemap::at(&app, rect, p) == Some(1))
                .unwrap();
            assert!(handle_mouse(
                &mut app,
                MouseEvent {
                    kind: MouseEventKind::Down(MouseButton::Left),
                    column: pos.x,
                    row: pos.y,
                    modifiers: KeyModifiers::NONE
                },
                area
            ));
            assert_eq!(app.selected_model_position(), Some(1));
            assert_eq!(app.focus, PaneFocus::Models);
        }
    }

    #[test]
    fn rendered_header_labels_route_clicks_and_separators_do_not() {
        for (width, sessions, models, submodels) in [
            (40, "1 Sess", "3 Mods", "Mods"),
            (80, "1 Sessions", "3 Models", "Models"),
        ] {
            let mut app = App::new(daily_test_snapshot([true; 3]));
            click_rendered_label(
                &mut app,
                width,
                0,
                if width < 80 { "│" } else { "token-usage" },
            );
            assert!(!app.is_claude_workspace());
            assert_eq!(app.tab, ViewTab::Sessions);
            click_rendered_label(&mut app, width, 0, "4 Claude");
            assert!(app.is_claude_workspace());
            click_rendered_label(&mut app, width, 1, "·");
            assert_eq!(app.tab, ViewTab::Sessions);
            click_rendered_label(&mut app, width, 0, sessions);
            assert!(!app.is_claude_workspace());
            assert_eq!(app.tab, ViewTab::Sessions);
            click_rendered_label(&mut app, width, 0, "2 Dates");
            assert_eq!(app.tab, ViewTab::Dates);

            app.switch_main_tab(ViewTab::Sessions);
            click_rendered_label(&mut app, width, 0, models);
            assert_eq!(app.tab, ViewTab::Models);

            app.switch_main_tab(ViewTab::Sessions);
            app.open_claude_tab();
            click_rendered_label(&mut app, width, 1, submodels);
            assert!(app.is_claude_workspace());
            assert_eq!(app.tab, ViewTab::Models);
            if width == 80 {
                click_rendered_label(&mut app, width, 1, "Sessions");
                assert_eq!(app.tab, ViewTab::Sessions);
            } else {
                app.switch_claude_subview(ViewTab::Sessions);
            }
            click_rendered_label(&mut app, width, 1, "Dates");
            assert!(app.is_claude_workspace());
            assert_eq!(app.tab, ViewTab::Dates);
        }
    }

    #[test]
    fn clicks_follow_the_rendered_timeline_rankings_and_claude_tabs() {
        let snapshot = daily_test_snapshot([true; 3]);
        let mut app = App::with_snapshots(snapshot.clone(), snapshot, None, false);
        app.switch_main_tab(ViewTab::Dates);
        click_rendered_label(&mut app, 80, 5, "03/10");
        assert_eq!(app.selected_date_position(), Some(1));
        click_rendered_label(&mut app, 80, 9, "daily-se…");
        assert_eq!(app.focus, PaneFocus::Sessions);
        click_rendered_label(&mut app, 80, 0, "3 Models");
        click_at_size(&mut app, 120, 26, 7, "day-new");
        assert_eq!(app.selected_model.as_deref(), Some("day-new"));
        click_at_size(&mut app, 120, 26, 0, "4 Claude");
        assert!(app.is_claude_workspace());
        app.switch_claude_subview(ViewTab::Models);
        click_at_size(&mut app, 120, 26, 1, "Dates");
        assert_eq!(app.tab, ViewTab::Dates);
        assert!(app.is_claude_workspace());
        app.switch_claude_subview(ViewTab::Models);
        click_at_size(&mut app, 120, 26, 0, "1 Sessions");
        assert_eq!(app.tab, ViewTab::Sessions);
        assert!(!app.is_claude_workspace());
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }
    #[test]
    fn period_notice_expires_on_the_next_action() {
        let mut app = App::new(daily_test_snapshot([true; 3]));
        let mut reload = || anyhow::bail!("unexpected reload");
        for code in [KeyCode::Char('n'), KeyCode::Char('5'), KeyCode::Enter] {
            handle_key(&mut app, key(code), &mut reload).unwrap();
        }
        assert!(app.footer_notice.is_some());
        handle_key(&mut app, key(KeyCode::Char('f')), &mut reload).unwrap();
        assert_eq!(app.period_filter, PeriodFilter::All);
        assert!(app.footer_notice.is_none());
        app.footer_notice = Some("Reloaded".into());
        click_rendered_label(&mut app, 80, 0, "3 Models");
        assert!(app.footer_notice.is_none());
    }

    #[test]
    fn refresh_failure_keeps_snapshot_navigation_and_success_clears_error() {
        let mut app = App::new(daily_test_snapshot([true; 3]));
        app.open_session_dates();
        app.move_date(1);
        app.toggle_sort();
        app.detail_scroll = 4;
        let before = serde_json::to_value(&app.snapshot).unwrap();
        let before_dates = app
            .snapshot
            .dates
            .iter()
            .map(|d| (d.day, d.tokens.clone(), d.record_count))
            .collect::<Vec<_>>();
        let selection = (
            app.selected_session.clone(),
            app.selected_date,
            app.pinned_session.clone(),
        );
        let mut failed = || {
            Err(anyhow::anyhow!("overflow in total_tokens").context("controlled fixture failure"))
        };
        handle_key(&mut app, key(KeyCode::Char('r')), &mut failed).unwrap();
        assert_eq!(serde_json::to_value(&app.snapshot).unwrap(), before);
        assert_eq!(
            app.snapshot
                .dates
                .iter()
                .map(|d| (d.day, d.tokens.clone(), d.record_count))
                .collect::<Vec<_>>(),
            before_dates
        );
        assert_eq!(
            (
                app.selected_session.clone(),
                app.selected_date,
                app.pinned_session.clone()
            ),
            selection
        );
        assert_eq!(app.tab, ViewTab::Dates);
        assert_eq!(app.sort, SessionSort::Tokens);
        assert_eq!(app.detail_scroll, 4);
        assert!(
            app.footer_error
                .as_ref()
                .unwrap()
                .contains("controlled fixture failure")
        );
        assert!(
            app.footer_error
                .as_ref()
                .unwrap()
                .contains("overflow in total_tokens")
        );
        let mut success = || Ok(daily_test_snapshot([true; 3]));
        handle_key(&mut app, key(KeyCode::Char('r')), &mut success).unwrap();
        assert!(app.footer_error.is_none());
        assert_eq!(app.detail_scroll, 4);
        assert!(
            app.footer_notice
                .as_deref()
                .is_some_and(|n| n.starts_with("Reloaded at "))
        );
    }
    #[test]
    fn direct_tabs_focus_date_and_detail_routes_have_no_modal() {
        let mut app = App::new(daily_test_snapshot([true; 3]));
        let mut reload = || anyhow::bail!("unexpected reload");
        handle_key(&mut app, key(KeyCode::Char('2')), &mut reload).unwrap();
        assert_eq!(app.focus, PaneFocus::Dates);
        let first = app.selected_date;
        handle_key(&mut app, key(KeyCode::Char('j')), &mut reload).unwrap();
        assert_ne!(app.selected_date, first);
        handle_key(&mut app, key(KeyCode::Enter), &mut reload).unwrap();
        assert_eq!(app.focus, PaneFocus::Sessions);
        handle_key(&mut app, key(KeyCode::Right), &mut reload).unwrap();
        assert_eq!(app.focus, PaneFocus::Details);
        handle_key(&mut app, key(KeyCode::Char('j')), &mut reload).unwrap();
        assert_eq!(app.detail_scroll, 1);
        let older = app.selected_date;
        handle_key(&mut app, key(KeyCode::Char(']')), &mut reload).unwrap();
        assert_eq!(app.selected_date, first);
        handle_key(&mut app, key(KeyCode::Char('[')), &mut reload).unwrap();
        assert_eq!(app.selected_date, older);
        handle_key(&mut app, key(KeyCode::BackTab), &mut reload).unwrap();
        assert_eq!(app.focus, PaneFocus::Sessions);
        handle_key(&mut app, key(KeyCode::Char('s')), &mut reload).unwrap();
        assert_eq!(app.sort, SessionSort::Tokens);
        handle_key(&mut app, key(KeyCode::Char('1')), &mut reload).unwrap();
        assert_eq!(app.tab, ViewTab::Sessions);
        assert_eq!(app.sort, SessionSort::LastUsed);
        handle_key(&mut app, key(KeyCode::Char('3')), &mut reload).unwrap();
        assert_eq!(app.tab, ViewTab::Models);
        assert_eq!(app.focus, PaneFocus::Models);
        handle_key(&mut app, key(KeyCode::Char('d')), &mut reload).unwrap();
        assert_eq!(app.tab, ViewTab::Dates);
        assert!(app.pinned_session.is_some());
        handle_key(&mut app, key(KeyCode::Char('p')), &mut reload).unwrap();
        assert!(app.pinned_session.is_none());
        assert!(handle_key(&mut app, key(KeyCode::Esc), &mut reload).unwrap());
    }
    #[test]
    fn search_and_help_override_navigation_and_quit() {
        let mut app = App::new(daily_test_snapshot([true; 3]));
        let mut reload = || anyhow::bail!("unexpected reload");
        handle_key(&mut app, key(KeyCode::Char('/')), &mut reload).unwrap();
        for ch in ['1', '2', 's', 'd', 'p', 'q'] {
            assert!(!handle_key(&mut app, key(KeyCode::Char(ch)), &mut reload).unwrap());
        }
        assert_eq!(app.search.query, "12sdpq");
        assert_eq!(app.tab, ViewTab::Sessions);
        assert_eq!(app.sort, SessionSort::LastUsed);
        assert!(!handle_key(&mut app, key(KeyCode::Esc), &mut reload).unwrap());
        assert!(app.search.query.is_empty());
        handle_key(&mut app, key(KeyCode::Char('?')), &mut reload).unwrap();
        handle_key(&mut app, key(KeyCode::Char('2')), &mut reload).unwrap();
        assert_eq!(app.tab, ViewTab::Sessions);
        assert!(!handle_key(&mut app, key(KeyCode::Char('q')), &mut reload).unwrap());
        assert!(!app.help_visible);
    }
    #[test]
    fn esc_clears_confirmed_search_before_quitting_and_ctrl_c_quits() {
        let mut app = App::new(daily_test_snapshot([true; 3]));
        let mut reload = || anyhow::bail!("unexpected reload");
        handle_key(&mut app, key(KeyCode::Char('/')), &mut reload).unwrap();
        handle_key(&mut app, key(KeyCode::Char('x')), &mut reload).unwrap();
        handle_key(&mut app, key(KeyCode::Enter), &mut reload).unwrap();
        assert_eq!(app.search.mode, SearchMode::Confirmed);
        assert!(!handle_key(&mut app, key(KeyCode::Esc), &mut reload).unwrap());
        assert_eq!(app.search.mode, SearchMode::Inactive);
        assert!(app.search.query.is_empty());
        assert!(handle_key(&mut app, key(KeyCode::Esc), &mut reload).unwrap());

        assert!(
            handle_key(
                &mut app,
                KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
                &mut reload
            )
            .unwrap()
        );
    }
    #[test]
    fn client_period_quick_nav_and_mouse_events_work() {
        let mut app = App::new(daily_test_snapshot([true; 3]));
        let mut reload = || anyhow::bail!("unexpected reload");
        handle_key(&mut app, key(KeyCode::Char('c')), &mut reload).unwrap();
        assert_eq!(app.client_filter, ClientScope::Codex);
        handle_key(&mut app, key(KeyCode::Char('c')), &mut reload).unwrap();
        assert_eq!(app.client_filter, ClientScope::Gjc);
        handle_key(&mut app, key(KeyCode::Char('f')), &mut reload).unwrap();
        assert_eq!(app.period_filter, PeriodFilter::Today);
        handle_key(&mut app, key(KeyCode::Char('f')), &mut reload).unwrap();
        handle_key(&mut app, key(KeyCode::Char('f')), &mut reload).unwrap();
        handle_key(&mut app, key(KeyCode::Char('f')), &mut reload).unwrap();
        assert_eq!(app.period_filter, PeriodFilter::All);

        let area = Rect::new(0, 0, 120, 30);
        click_at_size(&mut app, 120, 30, 0, "3 Models");
        assert_eq!(app.tab, ViewTab::Models);
        assert_eq!(app.focus, PaneFocus::Models);

        // Mouse wheel down over detail pane (right side)
        handle_mouse(
            &mut app,
            MouseEvent {
                kind: MouseEventKind::ScrollDown,
                column: 80,
                row: 15,
                modifiers: KeyModifiers::NONE,
            },
            area,
        );
        assert_eq!(app.detail_scroll, 1);

        // Quick nav g / G on models
        handle_key(&mut app, key(KeyCode::Char('G')), &mut reload).unwrap();
        assert_eq!(app.selected_model_position(), Some(2));
        handle_key(&mut app, key(KeyCode::Char('g')), &mut reload).unwrap();
        assert_eq!(app.selected_model_position(), Some(0));
    }

    #[test]
    fn custom_period_input_accepts_digits_applies_on_enter_and_cancels_on_esc() {
        let mut app = App::new(daily_test_snapshot([true; 3]));
        let mut reload = || anyhow::bail!("unexpected reload");

        // Trigger with 'n', ignore non-digits and navigation keys, apply 14d on Enter
        assert!(!handle_key(&mut app, key(KeyCode::Char('n')), &mut reload).unwrap());
        assert!(app.period_input.editing);
        for ch in ['q', 's', 'x', '1', '4'] {
            assert!(!handle_key(&mut app, key(KeyCode::Char(ch)), &mut reload).unwrap());
        }
        assert_eq!(app.period_input.query, "14");
        assert!(!handle_key(&mut app, key(KeyCode::Enter), &mut reload).unwrap());
        assert!(!app.period_input.editing);
        assert_eq!(app.period_filter, PeriodFilter::CustomDays(14));

        // Trigger with 'F' (pre-fills "14"), edit to "7", then Esc cancels without quitting
        assert!(!handle_key(&mut app, key(KeyCode::Char('F')), &mut reload).unwrap());
        assert_eq!(app.period_input.query, "14");
        assert!(!handle_key(&mut app, key(KeyCode::Backspace), &mut reload).unwrap());
        assert!(!handle_key(&mut app, key(KeyCode::Char('7')), &mut reload).unwrap());
        assert_eq!(app.period_input.query, "17");
        assert!(!handle_key(&mut app, key(KeyCode::Esc), &mut reload).unwrap());
        assert!(!app.period_input.editing);
        assert!(app.period_input.query.is_empty());
        assert_eq!(app.period_filter, PeriodFilter::CustomDays(14));
    }
}
