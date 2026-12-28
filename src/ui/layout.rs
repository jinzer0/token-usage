use super::app::ViewTab;
use ratatui::layout::{Constraint, Layout, Rect};

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum LayoutMode {
    TooSmall,
    Narrow,
    Medium,
    Wide,
}

#[derive(Debug, Clone, Copy)]
pub struct AppLayout {
    pub mode: LayoutMode,
    pub header: Rect,
    pub dates: Option<Rect>,
    pub sessions: Option<Rect>,
    pub chart: Option<Rect>,
    pub models: Option<Rect>,
    pub detail: Rect,
    pub footer: Rect,
}

pub fn mode_for(width: u16, height: u16) -> LayoutMode {
    if width < 40 || height < 10 {
        LayoutMode::TooSmall
    } else if width < 80 {
        LayoutMode::Narrow
    } else if width < 110 {
        LayoutMode::Medium
    } else {
        LayoutMode::Wide
    }
}

pub fn calculate(area: Rect, tab: ViewTab) -> AppLayout {
    let mode = match tab {
        ViewTab::Dates
            if area.width < 80 || area.height < 12 || (area.width < 110 && area.height < 16) =>
        {
            LayoutMode::TooSmall
        }
        ViewTab::Overview | ViewTab::Flow if area.width < 80 || area.height < 16 => {
            LayoutMode::TooSmall
        }
        ViewTab::Models if area.width < 80 || area.height < 14 => LayoutMode::TooSmall,
        _ => mode_for(area.width, area.height),
    };
    let [main, footer] = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(area);
    // Spend rows on the overview only when the table retains useful height.
    let header_height = match (tab, area.width, area.height) {
        (ViewTab::Sessions, 100.., 24..) => 9,
        (ViewTab::Sessions, 100.., 23..) => 8,
        (ViewTab::Sessions, 80.., 19..) => 5,
        (_, 80.., 19..) => 4,
        _ => 2,
    };
    let [header, body] =
        Layout::vertical([Constraint::Length(header_height), Constraint::Min(0)]).areas(main);
    let mut layout = AppLayout {
        mode,
        header,
        footer,
        dates: None,
        sessions: None,
        chart: None,
        models: None,
        detail: body,
    };
    if matches!(mode, LayoutMode::TooSmall | LayoutMode::Narrow) {
        return layout;
    }
    match tab {
        ViewTab::Overview | ViewTab::Flow => {}
        ViewTab::Dates if area.height < 16 => {
            let [dates, sessions, detail] = Layout::horizontal([
                Constraint::Length(24),
                Constraint::Length(30),
                Constraint::Min(56),
            ])
            .areas(body);
            layout.dates = Some(dates);
            layout.sessions = Some(sessions);
            layout.detail = detail;
        }
        ViewTab::Models => {
            let chart_height = (body.height - 7).min(6);
            let [chart, panels] =
                Layout::vertical([Constraint::Length(chart_height), Constraint::Min(7)])
                    .areas(body);
            let [models, detail] = split_inspector(panels);
            layout.chart = Some(chart);
            layout.models = Some(models);
            layout.detail = detail;
        }
        ViewTab::Sessions | ViewTab::Dates => {
            let panels = if tab == ViewTab::Dates {
                let height = match (area.width, area.height) {
                    (110.., 26..) => 11,
                    (110.., 24..) => 10,
                    _ => (body.height / 3).clamp(5, 9),
                };
                let [dates, panels] =
                    Layout::vertical([Constraint::Length(height), Constraint::Min(0)]).areas(body);
                layout.dates = Some(dates);
                panels
            } else {
                body
            };
            let [sessions, detail] = split_inspector(panels);
            layout.sessions = Some(sessions);
            layout.detail = detail;
        }
    }
    layout
}

/// Keep at least 40 columns for inspection at the two-pane breakpoint.
fn split_inspector(area: Rect) -> [Rect; 2] {
    let left = (u32::from(area.width) * 3 + 2) / 5;
    let split = (left as u16).min(area.width.saturating_sub(40));
    Layout::horizontal([Constraint::Length(split), Constraint::Min(0)]).areas(area)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sessions_retain_breakpoints() {
        for (width, height, mode) in [
            (39, 10, LayoutMode::TooSmall),
            (40, 9, LayoutMode::TooSmall),
            (40, 10, LayoutMode::Narrow),
            (79, 12, LayoutMode::Narrow),
            (80, 12, LayoutMode::Medium),
            (109, 12, LayoutMode::Medium),
            (110, 12, LayoutMode::Wide),
        ] {
            assert_eq!(
                calculate(Rect::new(0, 0, width, height), ViewTab::Sessions).mode,
                mode
            );
        }
    }
    #[test]
    fn dates_require_all_three_panes_at_exact_boundary() {
        for (width, height) in [(109, 12), (110, 11)] {
            let layout = calculate(Rect::new(0, 0, width, height), ViewTab::Dates);
            assert_eq!(layout.mode, LayoutMode::TooSmall);
            assert!(layout.dates.is_none() && layout.sessions.is_none());
        }
        let layout = calculate(Rect::new(0, 0, 110, 12), ViewTab::Dates);
        assert_eq!(layout.mode, LayoutMode::Wide);
        assert_eq!(layout.header.height, 2);
        assert_eq!(layout.footer.height, 1);
        assert_eq!(layout.dates.unwrap(), Rect::new(0, 2, 24, 9));
        assert_eq!(layout.sessions.unwrap(), Rect::new(24, 2, 30, 9));
        assert_eq!(layout.detail, Rect::new(54, 2, 56, 9));
        let wide = calculate(Rect::new(0, 0, 140, 15), ViewTab::Dates);
        assert_eq!(wide.detail.width, 86);
    }
    #[test]
    fn models_require_minimum_80x14_and_split_chart_list_detail() {
        for (width, height) in [(79, 14), (80, 13)] {
            let layout = calculate(Rect::new(0, 0, width, height), ViewTab::Models);
            assert_eq!(layout.mode, LayoutMode::TooSmall);
            assert!(layout.chart.is_none() && layout.models.is_none());
        }
        let layout = calculate(Rect::new(0, 0, 80, 14), ViewTab::Models);
        assert_eq!(layout.mode, LayoutMode::Medium);
        assert_eq!(layout.chart.unwrap(), Rect::new(0, 2, 80, 4));
        assert_eq!(layout.models.unwrap(), Rect::new(0, 6, 40, 7));
        assert_eq!(layout.detail, Rect::new(40, 6, 40, 7));
        let wide = calculate(Rect::new(0, 0, 120, 30), ViewTab::Models);
        assert_eq!(wide.mode, LayoutMode::Wide);
        assert_eq!(wide.chart.unwrap().height, 6);
    }
    #[test]
    fn timeline_sits_above_both_panes() {
        for (w, h) in [(80, 16), (109, 24), (140, 40)] {
            let dates = calculate(Rect::new(2, 3, w, h), ViewTab::Dates);
            let strip = dates.dates.unwrap();
            assert_eq!(strip.width, w);
            assert_eq!(strip.bottom(), dates.sessions.unwrap().y);
            assert_eq!(strip.bottom(), dates.detail.y);
            assert_eq!(dates.detail.right(), 2 + w);
            assert!(dates.detail.height >= 8);
        }
    }

    #[test]
    fn navigation_and_inspector_use_the_same_grid_across_views() {
        for (w, h, rows) in [
            (80, 16, 2),
            (80, 19, 5),
            (99, 23, 5),
            (100, 23, 8),
            (112, 24, 9),
            (112, 26, 9),
            (160, 48, 9),
        ] {
            let area = Rect::new(1, 2, w, h);
            let sessions = calculate(area, ViewTab::Sessions);
            assert_eq!(sessions.header.height, rows);
            if w == 112 {
                assert_eq!(sessions.sessions.unwrap().width, 67);
            }
            for tab in [ViewTab::Sessions, ViewTab::Dates, ViewTab::Models] {
                let layout = calculate(area, tab);
                assert_eq!(layout.header.width, w);
                assert_eq!(layout.header.x, area.x);
                let table = layout.sessions.or(layout.models).unwrap();
                assert_eq!(table.right(), layout.detail.x);
                assert_eq!(layout.detail.x, sessions.detail.x);
                assert!(layout.detail.width >= 40);
                assert_eq!(layout.detail.right(), area.right());
                assert_eq!(layout.detail.bottom(), layout.footer.y);
            }
        }
    }

    #[test]
    fn zero_dimensions_are_safe_and_bounded() {
        for tab in [ViewTab::Sessions, ViewTab::Dates, ViewTab::Models] {
            for (width, height) in [(0, 0), (0, 12), (110, 0), (1, 1)] {
                let area = Rect::new(0, 0, width, height);
                let layout = calculate(area, tab);
                assert_eq!(layout.mode, LayoutMode::TooSmall);
                for rect in [layout.header, layout.detail, layout.footer] {
                    assert!(rect.right() <= area.right() && rect.bottom() <= area.bottom());
                }
            }
        }
    }
}
