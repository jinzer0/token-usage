use crate::{
    domain::Client,
    ui::{
        app::{App, ClientScope, PeriodFilter, ViewTab},
        format,
        theme::Theme,
    },
};
use chrono::Local;
use ratatui::{
    Frame,
    layout::{Position, Rect},
    text::{Line, Span},
    widgets::Paragraph,
};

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
    Workspace,
    Tab(TabTarget),
}

use Role::{Separator, Tab, Title, Workspace};
use TabTarget::{Claude, ClaudeSubview, Main};
use ViewTab::{Dates, Models, Sessions};

type Segment = (Role, &'static str, &'static str);

const TOP: &[Segment] = &[
    (Title, " ▟▙ token-usage ", "usage"),
    (Separator, " ", " "),
    (Tab(Main(Sessions)), " 1 Sessions ", "1 Sess"),
    (Separator, " ", "  "),
    (Tab(Main(Dates)), " 2 Dates ", "2 Dates"),
    (Separator, " ", "  "),
    (Tab(Main(Models)), " 3 Models ", "3 Mods"),
    (Separator, " │ ", " │ "),
    (Tab(Claude), " 4 Claude ", "4 Claude"),
];

const CLAUDE: &[Segment] = &[
    (Separator, " ", ""),
    (Workspace, " Claude ", ""),
    (Separator, "  ", ""),
    (Tab(ClaudeSubview(Sessions)), "Sessions", "Sess"),
    (Separator, " · ", " · "),
    (Tab(ClaudeSubview(Dates)), "Dates", "Dates"),
    (Separator, " · ", " · "),
    (Tab(ClaudeSubview(Models)), "Models", "Mods"),
];

fn navigation(width: u16, row: u16, in_claude: bool) -> impl Iterator<Item = (Role, &'static str)> {
    let segments = match (row, in_claude) {
        (0, _) => TOP,
        (1, true) => CLAUDE,
        _ => &[],
    };
    segments
        .iter()
        .map(move |&(role, full, compact)| (role, if width >= FULL_WIDTH { full } else { compact }))
}

pub(in crate::ui) fn tab_at(area: Rect, position: Position, in_claude: bool) -> Option<TabTarget> {
    if !area.contains(position) {
        return None;
    }
    navigation_at(
        area.width,
        position.x - area.x,
        position.y - area.y,
        in_claude,
    )
}

pub(in crate::ui) fn subtab_at(area: Rect, position: Position) -> Option<TabTarget> {
    if !area.contains(position) {
        return None;
    }
    navigation_at(area.width, position.x - area.x, 1, true)
}

fn navigation_at(width: u16, col: u16, row: u16, in_claude: bool) -> Option<TabTarget> {
    let col = usize::from(col);
    let mut start = 0;
    for (role, label) in navigation(width, row, in_claude) {
        let end = start + Span::raw(label).width();
        if col < end {
            return match role {
                Role::Tab(target) => Some(target),
                Role::Title | Role::Separator | Role::Workspace => None,
            };
        }
        start = end;
    }
    None
}

fn navigation_line(width: u16, row: u16, app: &App, theme: &Theme) -> Vec<Span<'static>> {
    let in_claude = app.is_claude_workspace();
    navigation(width, row, in_claude)
        .map(|(role, label)| {
            let style = match role {
                Role::Title => theme.key_hint(),
                Role::Separator => theme.muted_text(),
                Role::Workspace => theme.tab_claude_active(),
                Tab(Main(tab)) if !in_claude && tab == app.tab => theme.tab_active(),
                Tab(Claude) if in_claude => theme.tab_claude_active(),
                Tab(ClaudeSubview(tab)) if tab == app.tab => theme.subtab_active(),
                Tab(_) => theme.tab_inactive(),
            };
            Span::styled(label, style)
        })
        .collect()
}

const RAIL_ITEMS: [(u16, TabTarget, &str); 4] = [
    (3, Main(Sessions), " 1 Sessions "),
    (5, Main(Dates), " 2 Dates    "),
    (7, Main(Models), " 3 Models   "),
    (9, Claude, " 4 Claude   "),
];

pub(in crate::ui) fn rail_at(area: Rect, position: Position) -> Option<TabTarget> {
    if !area.contains(position) {
        return None;
    }
    RAIL_ITEMS.iter().find_map(|&(y, target, label)| {
        let x = position.x - area.x;
        (y == position.y - area.y && x >= 2 && x < 2 + label.len() as u16).then_some(target)
    })
}

pub fn render_rail(frame: &mut Frame<'_>, rail: Rect, header: Rect, app: &App, theme: &Theme) {
    frame.buffer_mut().set_style(rail, theme.band());
    let mut lines = vec![Line::default(); rail.height as usize];
    lines[0] = Line::from(vec![
        Span::styled("  ▟▙ ", theme.key_hint()),
        Span::styled("usage", theme.title()),
    ]);
    for (y, target, label) in RAIL_ITEMS {
        let style = match target {
            Claude if app.is_claude_workspace() => theme.tab_claude_active(),
            Main(tab) if tab == app.tab && !app.is_claude_workspace() => theme.tab_active(),
            _ => theme.tab_inactive(),
        };
        lines[y as usize] = Line::from(vec![Span::raw("  "), Span::styled(label, style)]);
    }
    lines[rail.height as usize - 2] = Line::styled(
        concat!("  v", env!("CARGO_PKG_VERSION")),
        theme.muted_text(),
    );
    frame.render_widget(Paragraph::new(lines), rail);
    frame.render_widget(
        Line::from(summary_line(header.width, app, theme)).style(theme.band()),
        header,
    );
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
    let width = area.width;
    let in_claude = app.is_claude_workspace();
    let mut tabs = HeaderLine::new(width, navigation_line(width, 0, app, theme));
    let snapshot = &app.snapshot;
    if width >= 110 {
        let counts = if in_claude {
            format!("   isolated · claude {}", snapshot.sessions.len())
        } else {
            let count = |client| {
                snapshot
                    .sessions
                    .iter()
                    .filter(|s| s.key.client == client)
                    .count()
            };
            let (codex, gjc, opencode) = (
                count(Client::Codex),
                count(Client::Gjc),
                count(Client::OpenCode),
            );
            format!("   codex {codex} · gjc {gjc} · opencode {opencode}")
        };
        tabs.append(Span::styled(counts, theme.muted_text()));
    }
    if width >= FULL_WIDTH {
        let refreshed = snapshot.generated_at.with_timezone(&Local).format("%H:%M");
        let text = format!("   refreshed {refreshed}");
        tabs.append(Span::styled(text, theme.muted_text()));
    }
    let version = concat!("v", env!("CARGO_PKG_VERSION"), " ");
    if tabs.room > version.len() {
        tabs.append(Span::raw(" ".repeat(tabs.room - version.len())));
        tabs.append(Span::styled(version, theme.muted_text()));
    }
    let lines = vec![
        Line::from(tabs.spans),
        Line::from(summary_line(width, app, theme)).style(theme.band()),
    ];
    frame.render_widget(Paragraph::new(lines), area);
}

fn summary_line(width: u16, app: &App, theme: &Theme) -> Vec<Span<'static>> {
    let in_claude = app.is_claude_workspace();
    let filtered = app.period_filter != PeriodFilter::All
        || (!in_claude && app.client_filter != ClientScope::All);
    let mut summary = HeaderLine::new(width, navigation_line(width, 1, app, theme));
    let snapshot = &app.snapshot;
    let errors = snapshot.source_counts.errors;
    let warnings = snapshot.source_counts.warnings;
    let lead = if in_claude { "  · " } else { " " };
    let totals_lead = if errors > 0 || warnings > 0 {
        let (text, style) = if errors > 0 {
            (
                format!("{lead}{errors} error{}", if errors == 1 { "" } else { "s" }),
                theme.error(),
            )
        } else {
            (
                format!(
                    "{lead}{warnings} warning{}",
                    if warnings == 1 { "" } else { "s" }
                ),
                theme.warning(),
            )
        };
        summary.append(Span::styled(text, style));
        "  · "
    } else {
        lead
    };
    let (sessions, tokens) = if filtered {
        (app.filtered_session_count(), app.filtered_total_tokens())
    } else {
        (snapshot.sessions.len(), snapshot.totals.total_tokens)
    };
    let scope = match (in_claude, filtered, width >= FULL_WIDTH) {
        (false, true, true) => "Filtered ",
        (false, false, _) => "All ",
        _ => "",
    };
    let tokens = format::token_count(tokens);
    let totals = format!("{totals_lead}{scope}{sessions} sessions · {tokens} tokens");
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
            format!("   {} models", app.model_rows.len()),
            theme.header(),
        ));
        if !app.trend_points.is_empty() && summary.room >= 14 {
            let points = &app.trend_points[app.trend_points.len().saturating_sub(7)..];
            let trend = super::charts::spark(&points.iter().map(|p| p.tokens).collect::<Vec<_>>());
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
    use ratatui::{Terminal, backend::TestBackend, style::Color};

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

    #[test]
    fn active_tab_has_cyan_pill_style() {
        let app = App::new(crate::ui::app::daily_test_snapshot([true; 3]));
        let mut terminal = Terminal::new(TestBackend::new(110, 2)).unwrap();
        terminal
            .draw(|frame| render(frame, frame.area(), &app, &Theme::default()))
            .unwrap();
        let buf = terminal.backend().buffer();
        let row0: String = (0..110).map(|x| buf[(x, 0)].symbol()).collect();
        let s_pos = format::display_width(&row0[..row0.find(" 1 Sessions ").unwrap()]);
        let d_pos = format::display_width(&row0[..row0.find(" 2 Dates ").unwrap()]);
        let m_pos = format::display_width(&row0[..row0.find(" 3 Models ").unwrap()]);
        assert_eq!(buf[(s_pos as u16 + 1, 0)].bg, Color::Cyan);
        assert_eq!(buf[(s_pos as u16 + 1, 0)].fg, Color::Black);
        assert_eq!(buf[(d_pos as u16 + 1, 0)].fg, Color::Gray);
        assert_eq!(buf[(m_pos as u16 + 1, 0)].fg, Color::Gray);
    }
}
