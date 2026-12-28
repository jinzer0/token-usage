use crate::{
    aggregate::ModelStats,
    domain::{Client, TokenStats},
    ui::{
        app::{App, PeriodFilter},
        format,
        theme::Theme,
    },
};
use chrono::Local;
use ratatui::{
    Frame,
    layout::{Margin, Rect},
    style::{Color, Modifier},
    text::{Line, Span},
};
use std::collections::BTreeMap;
use tui_chart::{Sankey, SankeyLink};

const CLIENTS: [&str; 4] = ["Codex", "GJC", "OpenCode", "Claude"];
const KINDS: [&str; 4] = ["Cache read", "New input", "Output", "Unknown"];

#[derive(Default, Debug)]
struct Mix {
    clients: [u64; 4],
    kinds: [u64; 4],
}

impl Mix {
    fn total(&self) -> u64 {
        self.clients.iter().copied().fold(0, u64::saturating_add)
    }

    fn merge(&mut self, other: &Mix) {
        for i in 0..4 {
            self.clients[i] = self.clients[i].saturating_add(other.clients[i]);
            self.kinds[i] = self.kinds[i].saturating_add(other.kinds[i]);
        }
    }

    fn add(&mut self, client: Client, t: &TokenStats) {
        let mut row = Mix::default();
        row.clients[match client {
            Client::Codex => 0,
            Client::Gjc => 1,
            Client::OpenCode => 2,
            Client::Claude => 3,
        }] = t.total_tokens;
        // Writes can already be in input, and reasoning is part of output.
        // Never assign a discrepancy to a category we can't substantiate.
        row.kinds = if t.cache_read <= t.input_total
            && t.input_total.checked_add(t.output_total) == Some(t.total_tokens)
        {
            [
                t.cache_read,
                t.input_total - t.cache_read,
                t.output_total,
                0,
            ]
        } else {
            [0, 0, 0, t.total_tokens]
        };
        self.merge(&row);
    }

    fn primary_client(&self) -> usize {
        (0..4).max_by_key(|&i| self.clients[i]).unwrap()
    }
}

struct Flow<'a> {
    models: Vec<(&'a str, Mix)>,
    sum: Mix,
}

impl<'a> Flow<'a> {
    fn collect(app: &'a App, height: u16) -> Self {
        let today = Local::now().date_naive();
        let mut by_model = BTreeMap::<Option<&str>, Mix>::new();
        let mut include = |client, tokens: &TokenStats, models: &'a [ModelStats]| {
            let total = models
                .iter()
                .try_fold(0u64, |sum, m| sum.checked_add(m.tokens.total_tokens));
            if total != Some(tokens.total_tokens) {
                by_model.entry(None).or_default().add(client, tokens);
                return;
            }
            for m in models {
                by_model
                    .entry(Some(&m.model))
                    .or_default()
                    .add(client, &m.tokens);
            }
        };
        for session in &app.snapshot.sessions {
            let client = session.key.client;
            if !app.client_filter.matches(client) {
                continue;
            }
            if app.period_filter == PeriodFilter::All {
                include(client, &session.tokens, &session.models);
            } else {
                for day in &session.daily {
                    if day.record_count > 0 && app.period_filter.matches_day(day.day, today) {
                        include(client, &day.tokens, &day.models);
                    }
                }
            }
        }
        let mut models: Vec<_> = by_model
            .into_iter()
            .filter(|(_, m)| m.total() > 0)
            .map(|(name, m)| (name.unwrap_or("Unknown model"), m))
            .collect();
        models.sort_by_key(|(_, m)| std::cmp::Reverse(m.total()));
        let mut sum = Mix::default();
        for (_, model) in &models {
            sum.merge(model);
        }
        // Sankey paints at least half a cell per node. Group sub-pixel
        // models before their minimum heights push later labels offscreen.
        let capacity = if height >= 16 { 6 } else { 4 };
        let gaps = (models.len().min(capacity).saturating_sub(1) as u16) * gap(height);
        let pixels = 2 * u128::from(height.saturating_sub(gaps).max(1));
        let visible = models
            .partition_point(|(_, m)| u128::from(m.total()) * pixels >= u128::from(sum.total()));
        let limit = (visible + 1).clamp(2, capacity);
        if models.len() > limit {
            let mut other = Mix::default();
            for (_, m) in models.drain(limit - 1..) {
                other.merge(&m);
            }
            models.push(("Other", other));
        }
        // Keep adjacent ribbons from the same client together.
        models.sort_by_key(|(_, m)| m.primary_client());
        Self { models, sum }
    }
}

fn gap(height: u16) -> u16 {
    if height >= 16 { 2 } else { 1 }
}

pub fn render(frame: &mut Frame<'_>, area: Rect, app: &App, theme: &Theme) {
    let area = area.inner(Margin::new(2, 0));
    let mut rows = area.rows();
    let Some(title) = rows.next() else { return };
    let body = area.inner(Margin::new(0, 2));
    let flow = Flow::collect(app, body.height);
    let total = flow.sum.total();
    let count = Line::from(vec![
        Span::styled(format::with_commas(total), theme.focused_title()),
        Span::styled(" tokens", theme.muted_text()),
    ]);
    let mut heading = Line::from(vec![
        Span::styled(" 06 ", theme.tab_active()),
        Span::styled("  Token flow", theme.title()),
    ]);
    if area.width as usize >= count.width() + 51 {
        heading.push_span(Span::styled(
            "  /  Client → Model → Token type",
            theme.muted_text(),
        ));
    }
    frame.render_widget(heading, title);
    if area.width as usize >= count.width() + 18 {
        frame.render_widget(count.right_aligned(), title);
    }
    if total == 0 {
        frame.render_widget(
            Line::styled("No tokens in current filter.", theme.muted_text()).centered(),
            Rect::new(area.x, area.y + area.height / 2, area.width, 1),
        );
        return;
    }
    let Some(footer) = rows.next_back() else {
        return;
    };
    let width = area.width as usize;
    let legend = |exact: bool| {
        let mut line = Line::default();
        for (i, value) in flow.sum.kinds.into_iter().enumerate() {
            if i == 3 && value == 0 {
                continue;
            }
            if i > 0 {
                line.push_span("   ");
            }
            let n = if exact {
                format::with_commas(value)
            } else {
                compact(value)
            };
            line.push_span(Span::styled(
                format!("{} ", theme.series_mark(i)),
                theme.series(i),
            ));
            line.push_span(Span::styled(format!("{} ", KINDS[i]), theme.header()));
            line.push_span(Span::styled(n, theme.title()));
        }
        line
    };
    let mut line = legend(true);
    if line.width() > width {
        line = legend(false);
    }
    if line.width() > width {
        let mut short = Line::default();
        for (i, n) in flow.sum.kinds.into_iter().enumerate() {
            if n > 0 {
                short.push_span(Span::styled(
                    format!(" {} {} ", KINDS[i], compact(n)),
                    theme.series(i),
                ));
            }
        }
        line = short;
    }
    frame.render_widget(line.centered(), footer);

    if theme.monochrome || body.width < 76 || body.height < 9 {
        render_table(frame, body, &flow, theme);
    } else {
        render_chart(frame, body, &flow, theme);
    }
}

fn compact(n: u64) -> String {
    match n {
        1_000_000_000_000.. => format!("{:.1e}", n as f64),
        _ => format::token_count(n),
    }
}

fn render_chart(frame: &mut Frame<'_>, area: Rect, flow: &Flow<'_>, theme: &Theme) {
    // tui-chart shades ribbons in RGB and converts every indexed color to
    // the same gray. Use named series for layout in limited-color terminals
    // and translate both bars and ribbons back to native styles below.
    let ansi = Theme::default();
    let truecolor = matches!(theme.series(0).fg, Some(Color::Rgb(..)));
    let colors = if truecolor { theme } else { &ansi };
    let color = |i| colors.series(i).fg.unwrap_or_default();
    let ribbons = [0, 1, 2, 3].map(|i| tui_chart::util::darken(color(i), 0.55));
    let labels = |names: [&str; 4], counts: [u64; 4]| {
        std::array::from_fn::<_, 4, _>(|i| format!("{} {}", names[i], compact(counts[i])))
    };
    let clients = labels(CLIENTS, flow.sum.clients);
    let kinds = labels(KINDS, flow.sum.kinds);
    // Sankey identifies nodes by label and draws one cell per char. Use
    // unique anchors and let ratatui lay out arbitrary Unicode model names.
    let ids = ["①", "②", "③", "④", "⑤", "⑥"];
    let mut links = Vec::new();
    for (i, client) in clients.iter().enumerate() {
        for (j, (_, model)) in flow.models.iter().enumerate() {
            if model.clients[i] > 0 {
                links.push(SankeyLink::new(client, ids[j], model.clients[i] as f64));
            }
        }
    }
    for (i, kind) in kinds.iter().enumerate() {
        for (j, (_, model)) in flow.models.iter().enumerate() {
            if model.kinds[i] > 0 {
                links.push(SankeyLink::new(ids[j], kind, model.kinds[i] as f64));
            }
        }
    }
    let mut chart = Sankey::new(links)
        .show_values(false)
        .node_gap(gap(area.height));
    for i in 0..4 {
        chart = chart
            .node_color(&clients[i], color(i))
            .node_color(&kinds[i], color(i));
    }
    for (j, (_, model)) in flow.models.iter().enumerate() {
        chart = chart.node_color(ids[j], color(model.primary_client()));
    }
    frame.render_widget(chart, area);
    let right = kinds
        .iter()
        .enumerate()
        .filter(|(i, _)| flow.sum.kinds[*i] > 0)
        .map(|(_, s)| s.len())
        .max()
        .unwrap_or_default();
    let end = area.right() - right as u16 - 3;
    let buf = frame.buffer_mut();
    let mut anchors = Vec::new();
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            let cell = &mut buf[(x, y)];
            if !cell.modifier.contains(Modifier::BOLD) {
                if !truecolor {
                    if let Some(i) = ribbons.iter().position(|&shade| shade == cell.fg) {
                        cell.set_style(theme.series(i).add_modifier(Modifier::DIM));
                    } else if let Some(i) = (0..4).find(|&i| color(i) == cell.fg) {
                        cell.set_style(theme.series(i));
                    }
                }
                continue;
            }
            cell.set_style(theme.title());
            if let Some(j) = ids.iter().position(|id| *id == cell.symbol()) {
                anchors.push((x, y, j));
            }
        }
    }
    for (x, y, j) in anchors {
        let (name, model) = &flow.models[j];
        let n = compact(model.total());
        let available = end.saturating_sub(x) as usize;
        let max = available.saturating_sub(n.len() + 3);
        let name = if format::display_width(name) > max
            || flow.models.iter().filter(|(s, _)| s == name).count() > 1
        {
            format!(
                "{} {}",
                ids[j],
                format::truncate_ellipsis(name, max.saturating_sub(2))
            )
        } else {
            name.to_string()
        };
        let label = format!(" {name} {n} ");
        buf.set_stringn(x, y, label, available, theme.surface().patch(theme.title()));
    }
}

fn render_table(frame: &mut Frame<'_>, area: Rect, flow: &Flow<'_>, theme: &Theme) {
    let mut rows = area.rows();
    let Some(title) = rows.next() else { return };
    let mut header = Line::styled("Client → Model", theme.column_header());
    let columns = if flow.sum.kinds[3] == 0 { 3 } else { 4 };
    let w = (area.width as usize / (columns + 3)).min(14);
    let name_width = (area.width as usize).saturating_sub(w * (columns + 1));
    header.push_span(" ".repeat(name_width.saturating_sub(header.width())));
    for label in KINDS.iter().take(columns).chain(["Total"].iter()) {
        header.push_span(format::pad_left(label, w));
    }
    frame.render_widget(header, title);
    for ((name, model), row) in flow.models.iter().zip(rows) {
        let clients = CLIENTS
            .iter()
            .enumerate()
            .filter(|(i, _)| model.clients[*i] > 0)
            .map(|(_, name)| *name)
            .collect::<Vec<_>>()
            .join("+");
        let clients = if clients.len() + 12 > name_width {
            clients
                .split('+')
                .filter_map(|s| s.get(..1))
                .collect::<Vec<_>>()
                .join("+")
        } else {
            clients
        };
        let label =
            format::truncate_ellipsis(&format!("{clients} → {name}"), name_width.saturating_sub(1));
        let mut line = Line::styled(label, theme.model_name());
        line.push_span(" ".repeat(name_width.saturating_sub(line.width())));
        for n in model.kinds.into_iter().take(columns).chain([model.total()]) {
            line.push_span(format::pad_left(&compact(n), w));
        }
        frame.render_widget(line, row);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        aggregate::{SessionDayStats, SessionStats, aggregate},
        domain::{SessionId, SessionKey},
        ui::app::ClientScope,
    };
    use ratatui::{Terminal, backend::TestBackend};

    fn session(client: Client, model: &str, count: u64, dated: bool) -> SessionStats {
        let tokens = TokenStats {
            total_tokens: count,
            input_total: count - count / 5,
            output_total: count / 5,
            cache_read: count / 2,
            cache_write: count / 10,
            reasoning_known: count / 10,
            ..Default::default()
        };
        let models = vec![ModelStats {
            model: model.into(),
            tokens: tokens.clone(),
            record_count: 1,
            efforts: vec![],
        }];
        SessionStats {
            key: SessionKey {
                client,
                id: SessionId(model.into()),
            },
            parent: None,
            name: None,
            workspace: None,
            started_at: None,
            last_used_at: None,
            record_count: 1,
            daily: vec![SessionDayStats {
                day: dated.then(|| Local::now().date_naive()),
                tokens: tokens.clone(),
                models: models.clone(),
                record_count: 1,
            }],
            tokens,
            models,
        }
    }

    fn app(sessions: Vec<SessionStats>) -> App {
        let mut app = App::new(aggregate(vec![]).unwrap());
        app.snapshot.sessions = sessions;
        app
    }

    fn screen(app: &App, width: u16, height: u16, mono: bool) -> String {
        let mut theme = Theme::default();
        theme.monochrome = mono;
        let mut term = Terminal::new(TestBackend::new(width, height)).unwrap();
        term.draw(|frame| render(frame, frame.area(), app, &theme))
            .unwrap();
        term.backend()
            .buffer()
            .content()
            .chunks(width as usize)
            .map(|row| row.iter().map(|c| c.symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn same_model_across_clients_and_periods_counts_each_token_once() {
        let mut app = app(vec![
            session(Client::Gjc, "shared", 100, false),
            session(Client::Codex, "shared", 200, true),
        ]);
        let flow = Flow::collect(&app, 9);
        assert_eq!(flow.models.len(), 1);
        assert_eq!(flow.sum.clients, [200, 100, 0, 0]);
        assert_eq!(flow.sum.kinds, [150, 90, 60, 0]);
        app.period_filter = PeriodFilter::Today;
        assert_eq!(Flow::collect(&app, 9).sum.total(), 200);
        app.client_filter = ClientScope::Gjc;
        assert!(screen(&app, 80, 13, false).contains("No tokens"));
    }

    #[test]
    fn invalid_breakdowns_do_not_invent_usage_or_overflow() {
        let mut row = session(Client::Claude, "test", u64::MAX, true);
        row.models[0].tokens.input_total = u64::MAX;
        let app = app(vec![row]);
        let flow = Flow::collect(&app, 9);
        assert_eq!(flow.sum.kinds, [0, 0, 0, u64::MAX]);
        let screen = screen(&app, 80, 13, false);
        assert!(
            screen.contains("Unknown")
                && screen.contains("Claude")
                && screen.contains(&format::with_commas(u64::MAX))
        );
    }

    #[test]
    fn claude_workspace_groups_subpixel_models_in_a_skewed_distribution() {
        let mut claude = aggregate(vec![]).unwrap();
        claude.sessions = ["large", "tiny1", "tiny2", "tiny3", "tiny4", "tiny5"]
            .into_iter()
            .enumerate()
            .map(|(i, name)| session(Client::Claude, name, if i == 0 { 999_995 } else { 1 }, true))
            .collect();
        let app = App::with_snapshots(aggregate(vec![]).unwrap(), claude, None, true);
        for (width, height) in [(112, 21), (120, 25)] {
            let text = screen(&app, width, height, false);
            assert!(
                text.contains("Claude") && text.contains("1,000,000 tokens"),
                "{text}"
            );
            assert!(text.contains("Other 5"), "{text}");
        }
    }

    #[test]
    fn sankey_keeps_distinct_nodes_and_other_at_minimum_width() {
        let app = app([
            "Output",
            "Codex",
            "長いモデル① abcdefghijklmnopqrstuvwxyz",
            "a",
            "b",
            "c",
        ]
        .into_iter()
        .enumerate()
        .map(|(i, name)| session(Client::Codex, name, 60 - i as u64 * 10, true))
        .collect());
        let flow = Flow::collect(&app, 9);
        assert_eq!(flow.models.len(), 4);
        assert_eq!(flow.models.last().unwrap().1.total(), 60);
        assert_eq!(flow.sum.total(), 210);
        let text = screen(&app, 80, 13, false);
        assert!(
            text.contains("Other 60")
                && text.contains("Output 60")
                && text.contains("Codex 50")
                && text.contains('長')
                && text.contains("… 40"),
            "{text}"
        );
        assert!(text.contains('█'));
        let mono = screen(&app, 112, 21, true);
        assert!(mono.contains("Codex → Output") && !mono.contains('█'));
    }
}
