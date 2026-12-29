use crate::ui::{
    app::{App, ClientScope, PeriodFilter, ViewTab},
    format,
    theme::Theme,
};

use chrono::{Datelike, Days, NaiveDate};
use ratatui::{
    Frame,
    layout::{Position, Rect},
    text::{Line, Span},
};
use ratcn::{TabsStyle, TabsWidget};

const FULL_WIDTH: u16 = 80;

#[derive(Clone, Copy)]
pub(in crate::ui) enum TabTarget {
    Main(ViewTab),
    Claude,
    ClaudeSubview(ViewTab),
}

#[derive(Clone, Copy)]
enum Role {
    Title,
    Separator,
    Tab(TabTarget),
}

use Role::{Separator, Tab, Title};
use TabTarget::{Claude, ClaudeSubview, Main};
use ViewTab::{Dates, Flow, Models, Overview, Sessions};

type Segment = (Role, &'static str);

const LABELS: [&str; 6] = [
    "1 Sessions",
    "2 Dates",
    "3 Models",
    "4 Claude",
    "5 Overview",
    "6 Flow",
];
const TARGETS: [TabTarget; 6] = [
    Main(Sessions),
    Main(Dates),
    Main(Models),
    Claude,
    Main(Overview),
    Main(Flow),
];

fn brand(width: u16) -> [&'static str; 2] {
    [
        "   ▂▅▇  ",
        if width >= 110 {
            "token-usage      "
        } else {
            "token-usage  "
        },
    ]
}

fn brand_width(width: u16) -> u16 {
    brand(width)
        .iter()
        .map(|s| format::display_width(s) as u16)
        .sum()
}

// ratcn pads each tab with two cells per side, which does not fit at 40 columns.
const COMPACT: &[Segment] = &[
    (Title, "usage "),
    (Tab(Main(Sessions)), "1 Sess"),
    (Separator, "  "),
    (Tab(Main(Dates)), "2 Dates"),
    (Separator, "  "),
    (Tab(Main(Models)), "3 Mods"),
    (Separator, " │ "),
    (Tab(Claude), "4 Claude"),
];

fn navigation(width: u16, subviews: bool) -> &'static [Segment] {
    if !subviews {
        if width < FULL_WIDTH {
            return COMPACT;
        }
        return &[
            (Title, "  token-usage   "),
            (Tab(Main(Sessions)), LABELS[0]),
            (Separator, "  "),
            (Tab(Main(Dates)), LABELS[1]),
            (Separator, "  "),
            (Tab(Main(Models)), LABELS[2]),
            (Separator, "  "),
            (Tab(Claude), LABELS[3]),
            (Separator, "  "),
            (Tab(Main(Overview)), LABELS[4]),
            (Separator, "  "),
            (Tab(Main(Flow)), LABELS[5]),
        ];
    }
    if width < FULL_WIDTH {
        &[
            (Tab(ClaudeSubview(Sessions)), "Sess"),
            (Separator, " · "),
            (Tab(ClaudeSubview(Dates)), "Dates"),
            (Separator, " · "),
            (Tab(ClaudeSubview(Models)), "Mods"),
        ]
    } else {
        &[
            (Separator, "   "),
            (Tab(ClaudeSubview(Sessions)), "Sessions"),
            (Separator, " · "),
            (Tab(ClaudeSubview(Dates)), "Dates"),
            (Separator, " · "),
            (Tab(ClaudeSubview(Models)), "Models"),
            (Separator, " · "),
            (Tab(ClaudeSubview(Overview)), "Overview"),
            (Separator, " · "),
            (Tab(ClaudeSubview(Flow)), "Flow"),
        ]
    }
}

fn padded_tabs(width: u16) -> bool {
    width >= brand_width(width) + TabsWidget::new(&LABELS).width()
}

fn tab_rects(area: Rect) -> impl Iterator<Item = (TabTarget, Rect)> {
    let mut x = area.x + brand_width(area.width);
    TARGETS.into_iter().zip(LABELS).map(move |(target, label)| {
        let rect = Rect::new(x, tab_rows(area).0, TabsWidget::new(&[label]).width(), 1);
        x = rect.right() + 1;
        (target, rect)
    })
}

fn tab_rows(area: Rect) -> (u16, u16) {
    (area.y, area.y + 1)
}

pub(in crate::ui) fn tab_at(area: Rect, position: Position, in_claude: bool) -> Option<TabTarget> {
    let (top, sub) = tab_rows(area);
    let subviews = position.y == sub && in_claude;
    if !area.contains(position) || !(position.y == top || subviews) {
        return None;
    }
    if !subviews && padded_tabs(area.width) {
        return tab_rects(area)
            .find_map(|(target, rect)| rect.contains(position).then_some(target));
    }
    let mut x = area.x;
    for &(role, label) in navigation(area.width, subviews) {
        x += format::display_width(label) as u16;
        if position.x < x {
            return if let Tab(target) = role {
                Some(target)
            } else {
                None
            };
        }
    }
    None
}

fn navigation_line(area: Rect, subviews: bool, app: &App, theme: &Theme) -> Vec<Span<'static>> {
    let in_claude = app.is_claude_workspace();
    if subviews && !in_claude {
        return vec![];
    }
    navigation(area.width, subviews)
        .iter()
        .map(|&(role, label)| {
            let style = match role {
                Title => theme.title(),
                Separator => theme.muted_text(),
                Tab(Main(tab)) if !in_claude && tab == app.tab => theme.tab_active(),
                Tab(Claude) if in_claude => theme.tab_active(),
                Tab(ClaudeSubview(tab)) if tab == app.tab => theme.subtab_active(),
                Tab(_) => theme.tab_inactive(),
            };
            Span::styled(label, style)
        })
        .collect()
}

struct HeaderLine {
    spans: Vec<Span<'static>>,
    room: usize,
}

impl HeaderLine {
    fn new(width: u16, spans: Vec<Span<'static>>) -> Self {
        let room = usize::from(width).saturating_sub(spans.iter().map(Span::width).sum());
        Self { spans, room }
    }

    fn append(&mut self, span: Span<'static>) {
        let width = span.width();
        if width <= self.room {
            self.room -= width;
            self.spans.push(span);
        }
    }
}

pub fn render(frame: &mut Frame<'_>, area: Rect, app: &App, theme: &Theme) {
    let (top, sub) = tab_rows(area);
    let row = |y| Rect::new(area.x, y, area.width, 1);
    let used = if padded_tabs(area.width) {
        let [mark, title] = brand(area.width);
        frame.render_widget(
            Line::from(vec![
                Span::styled(mark, theme.key_hint()),
                Span::styled(title, theme.title()),
            ]),
            row(top),
        );
        let active = theme.tab_active();
        let style = TabsStyle {
            selected_foreground: active.fg.unwrap_or_default(),
            selected_background: active.bg.unwrap_or_default(),
            foreground: theme.tab_inactive().fg.unwrap_or_default(),
            background: theme.surface().bg.unwrap_or_default(),
            ..TabsStyle::fallback()
        };
        let selected = tab_rects(area).position(|(target, _)| match target {
            Main(tab) => !app.is_claude_workspace() && tab == app.tab,
            Claude => app.is_claude_workspace(),
            ClaudeSubview(_) => false,
        });
        let tabs = TabsWidget::new(&LABELS)
            .style(style)
            .selected_item(selected);
        let offset = brand_width(area.width);
        frame.render_widget(tabs, Rect::new(area.x + offset, top, tabs.width(), 1));
        // TabsStyle only carries colors. Keep bold and monochrome reverse video.
        if let Some((_, rect)) = selected.and_then(|index| tab_rects(area).nth(index)) {
            frame.buffer_mut().set_style(rect, active);
        }
        offset + tabs.width()
    } else {
        let tabs = Line::from(navigation_line(area, false, app, theme));
        let width = tabs.width() as u16;
        frame.render_widget(tabs, row(top));
        width
    };
    let room = area.width.saturating_sub(used + 4);
    let mut period = period_caption(app);
    if format::display_width(&period) > usize::from(room) {
        period = app.period_filter.label().into_owned();
    }
    if format::display_width(&period) <= usize::from(room) {
        frame.render_widget(
            Line::from(Span::styled(period, theme.muted_text())).right_aligned(),
            Rect::new(area.x, top, area.width - 3, 1),
        );
    }

    frame.render_widget(
        Line::from(summary_line(area, app, theme)).style(theme.band()),
        row(sub),
    );
}

fn period_caption(app: &App) -> String {
    let end = app.trend_today;
    let days = match app.period_filter {
        PeriodFilter::All => return "All time".into(),
        PeriodFilter::Today | PeriodFilter::CustomDays(1) => {
            return end.format("%b %d").to_string();
        }
        PeriodFilter::SevenDays => 7,
        PeriodFilter::ThirtyDays => 30,
        PeriodFilter::CustomDays(n) => n,
    };
    if days > 365 {
        return app.period_filter.label().into_owned();
    }
    let Some(start) = end.checked_sub_days(Days::new(days.saturating_sub(1).into())) else {
        return app.period_filter.label().into_owned();
    };
    let end_format = if start.month() == end.month() && start.year() == end.year() {
        "%d"
    } else {
        "%b %d"
    };
    format!("{} – {}", start.format("%b %d"), end.format(end_format))
}

fn totals(app: &App) -> (usize, u64) {
    if app.period_filter == PeriodFilter::All && app.client_filter == ClientScope::All {
        (
            app.snapshot.sessions.len(),
            app.snapshot.totals.total_tokens,
        )
    } else {
        (app.filtered_session_count(), app.filtered_total_tokens())
    }
}

fn diagnostic(app: &App, theme: &Theme) -> Option<Span<'static>> {
    let counts = &app.snapshot.source_counts;
    let (count, kind, style) = if counts.errors > 0 {
        (counts.errors, "error", theme.error())
    } else if counts.warnings > 0 {
        (counts.warnings, "warning", theme.warning())
    } else {
        return None;
    };
    Some(Span::styled(
        format!("{count} {kind}{}", if count == 1 { "" } else { "s" }),
        style,
    ))
}

fn suffix(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}

fn recent_values(app: &App, days: &[NaiveDate]) -> Vec<u64> {
    days.iter()
        .map(|day| {
            app.trend_points
                .binary_search_by_key(day, |point| point.day)
                .map(|i| app.trend_points[i].tokens)
                .unwrap_or_default()
        })
        .collect()
}

fn summary_line(area: Rect, app: &App, theme: &Theme) -> Vec<Span<'static>> {
    let in_claude = app.is_claude_workspace();
    let width = area.width;
    let filtered = app.period_filter != PeriodFilter::All
        || (!in_claude && app.client_filter != ClientScope::All);
    let mut summary = HeaderLine::new(width, navigation_line(area, true, app, theme));
    let snapshot = &app.snapshot;
    let lead = if in_claude {
        "  · "
    } else if width >= FULL_WIDTH {
        "   "
    } else {
        " "
    };
    let totals_lead = if let Some(message) = diagnostic(app, theme) {
        summary.append(Span::raw(lead));
        summary.append(message);
        "  · "
    } else {
        lead
    };
    let (sessions, tokens) = totals(app);
    let scope = match (in_claude, filtered, width >= FULL_WIDTH) {
        (false, true, true) => "Filtered ",
        (false, false, _) => "All ",
        _ => "",
    };
    let tokens = format::token_count(tokens);
    let totals = format!(
        "{totals_lead}{scope}{sessions} session{} · {tokens} tokens",
        suffix(sessions)
    );
    let compact_scope = if filtered { "" } else { scope };
    let compact = format!("{totals_lead}{compact_scope}{sessions}s {tokens} tok");
    let badge = filtered.then(|| {
        let period = app.period_filter.label();
        let client = app.client_filter.label();
        let text = if in_claude || (width < FULL_WIDTH && app.client_filter == ClientScope::All) {
            format!("  {period} ")
        } else if width < FULL_WIDTH && app.period_filter == PeriodFilter::All {
            format!("  {client} ")
        } else {
            format!("  {client} · {period} ")
        };
        Span::styled(text, theme.filter_badge())
    });
    let badge_width = badge.as_ref().map_or(0, |span| span.width() + 1);
    let totals_room = summary.room.saturating_sub(badge_width);
    for text in [totals, compact] {
        if format::display_width(&text) <= totals_room {
            summary.append(Span::styled(text, theme.header()));
            break;
        }
    }
    if let Some(badge) = badge
        && badge.width() < summary.room
    {
        summary.append(Span::raw(" "));
        summary.append(badge);
    }
    if app.tab == ViewTab::Sessions && app.search.query.is_empty() {
        summary.append(Span::styled(
            format!(
                "   {} model{}",
                app.model_rows.len(),
                suffix(app.model_rows.len())
            ),
            theme.header(),
        ));
        if !app.trend_points.is_empty() && summary.room >= 14 {
            let trend = super::charts::spark(&recent_values(app, &app.recent_days()));
            summary.append(Span::styled(format!("   {trend}"), theme.bar_full()));
        }
    }
    if app.tab == ViewTab::Dates {
        if let Some(pos) = app.selected_date_position()
            && let Some(date_index) = app.visible_dates.get(pos).copied()
            && let Some(date_tokens) = app.client_date_tokens(date_index)
        {
            let scope = app
                .selected_date
                .map(|scope| scope.label())
                .unwrap_or_default();
            let all = format::token_count(date_tokens.total_tokens);
            let text = format!("   {scope} · all {all}");
            summary.append(Span::styled(text, theme.muted_text()));
        }
    } else if width >= if in_claude { 130 } else { 110 } && !filtered {
        let periods = &snapshot.periods;
        let totals = format!(
            "   today {} · 7d {} · 30d {}",
            format::token_count(periods.today.total_tokens),
            format::token_count(periods.seven_days.total_tokens),
            format::token_count(periods.thirty_days.total_tokens)
        );
        summary.append(Span::styled(totals, theme.muted_text()));
    }
    summary.spans
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{app::daily_test_snapshot, event::handle_key, widgets};
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn compact_summary_keeps_diagnostic_and_active_period_visible() {
        let mut snapshot = daily_test_snapshot([true; 3]);
        snapshot.source_counts.errors = 1;
        for (in_claude, client, badge) in [
            (false, ClientScope::OpenCode, "OpenCode · Today"),
            (false, ClientScope::All, "Today"),
            (true, ClientScope::All, "Today"),
        ] {
            let mut app = App::with_snapshots(snapshot.clone(), snapshot.clone(), None, in_claude);
            app.client_filter = client;
            let key = KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE);
            handle_key(&mut app, key, &mut || anyhow::bail!("unexpected reload")).unwrap();

            let mut terminal = Terminal::new(TestBackend::new(40, 12)).unwrap();
            terminal
                .draw(|frame| widgets::render(frame, &mut app))
                .unwrap();
            let buf = terminal.backend().buffer();
            let row: String = (0..40).map(|x| buf[(x, 1)].symbol()).collect();
            assert!(row.contains("1 error") && row.contains(badge), "{row:?}");
            assert!(!row.contains("Filtered"), "{row:?}");
            if in_claude {
                assert!(row.contains("Sess · Dates · Mods"), "{row:?}");
            }
        }
    }

    fn rows(app: &App, width: u16, height: u16) -> Vec<String> {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| render(frame, frame.area(), app, &Theme::default()))
            .unwrap();
        let buf = terminal.backend().buffer();
        (0..height)
            .map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect())
            .collect()
    }

    #[test]
    fn two_rows_keep_calendar_trend_and_scope() {
        let mut app = App::new(daily_test_snapshot([true; 3]));
        let end = app.trend_points.last().unwrap().day;
        app.trend_today = end.succ_opt().unwrap();
        let series = recent_values(&app, &app.recent_days());
        assert_eq!(series, [0, 0, 0, 0, 0, 100, 300]);
        let lines = rows(&app, 112, 2);
        assert!(lines[0].contains("▂▅▇  token-usage") && lines[0].contains("1 Sessions"));
        assert!(lines[1].contains("1 session") && lines[1].contains("3 models"));
        assert!(lines[1].contains(&super::super::charts::spark(&series)));
    }

    #[test]
    fn summary_fits_extreme_totals() {
        let mut app = App::new(daily_test_snapshot([true; 3]));
        app.snapshot.totals.total_tokens = u64::MAX;
        app.snapshot.source_counts.warnings = 2;
        let lines = rows(&app, 100, 2);
        assert!(lines[1].contains(&format::token_count(u64::MAX)));
        assert!(lines[1].contains("2 warnings"));
        assert!(lines[1].contains("3 models"));
    }

    #[test]
    fn active_tab_padding_is_accented() {
        let mut app = App::new(daily_test_snapshot([true; 3]));
        app.snapshot.totals.total_tokens = 12_000;
        let theme = Theme::default();
        let mut terminal = Terminal::new(TestBackend::new(100, 2)).unwrap();
        terminal
            .draw(|frame| render(frame, frame.area(), &app, &theme))
            .unwrap();
        let buf = terminal.backend().buffer();
        let (target, rect) = tab_rects(buf.area).next().unwrap();
        assert!(matches!(target, Main(Sessions)));
        for x in rect.x..rect.right() {
            assert_eq!(Some(buf[(x, 0)].bg), theme.tab_active().bg);
            assert!(matches!(
                tab_at(buf.area, Position::new(x, 0), false),
                Some(Main(Sessions))
            ));
        }
        assert!(tab_at(buf.area, Position::new(rect.right(), 0), false).is_none());
    }

    #[test]
    fn main_and_claude_hits_use_the_rendered_rows() {
        let mut app = App::new(daily_test_snapshot([true; 3]));
        app.open_claude_tab();
        for (width, height) in [(40, 2), (80, 4), (88, 5), (100, 8)] {
            let area = Rect::new(0, 0, width, height);
            let lines = rows(&app, width, height);
            let (top, sub) = tab_rows(area);
            let hit = |row: u16, label: &str| {
                let (prefix, _) = lines[row as usize].split_once(label).unwrap();
                let x = format::display_width(prefix) as u16;
                tab_at(area, Position::new(x, row), true)
            };
            assert!(matches!(hit(top, "4 Claude"), Some(Claude)));
            assert!(matches!(hit(sub, "Dates"), Some(ClaudeSubview(Dates))));
            assert!(hit(sub, "·").is_none());
        }
    }
}
