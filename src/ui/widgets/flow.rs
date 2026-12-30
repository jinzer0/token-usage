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
    style::Modifier,
    text::{Line, Span},
};
use std::collections::BTreeMap;
mod chart;
mod metrics;

const CLIENTS: [&str; 4] = ["Codex", "GJC", "OpenCode", "Claude"];
const KINDS: [&str; 4] = ["Cache read", "New input", "Output", "Unknown"];

#[derive(Default, Debug)]
struct Mix {
    clients: [u64; 4],
    kinds: [u64; 4],
    uncached: u64,
    writes: u64,
    reasoning: u64,
    partial_reasoning: bool,
}

impl Mix {
    fn total(&self) -> u64 {
        self.clients.iter().copied().fold(0, u64::saturating_add)
    }

    fn merge(&mut self, other: &Mix) {
        self.uncached = self.uncached.saturating_add(other.uncached);
        self.writes = self.writes.saturating_add(other.writes);
        self.reasoning = self.reasoning.saturating_add(other.reasoning);
        self.partial_reasoning |= other.partial_reasoning;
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
        row.kinds = if t.valid_cache_input()
            && t.input_total.checked_add(t.output_total) == Some(t.total_tokens)
        {
            row.uncached = t.input_uncached;
            row.writes = t.cache_write;
            row.reasoning = t.reasoning_known;
            row.partial_reasoning = t.reasoning_has_unknown;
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

    // With fixed outer columns a pair of ribbons crosses exactly when the
    // upper model connects below the lower model. Weight by both volumes.
    fn crossings_above(&self, lower: &Self) -> f64 {
        let cost = |a: &[u64; 4], b: &[u64; 4]| {
            (1..4)
                .map(|i| a[i] as f64 * b[..i].iter().map(|&n| n as f64).sum::<f64>())
                .sum::<f64>()
        };
        cost(&self.clients, &lower.clients) + cost(&self.kinds, &lower.kinds)
    }
}

struct Flow {
    models: Vec<(String, Mix)>,
    sum: Mix,
    plot_height: u16,
}

impl Flow {
    fn collect<'a>(app: &'a App, height: u16) -> Self {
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
            .map(|(name, m)| {
                // Keep synthetic groups distinct from literal model names.
                let label = match name {
                    None => "Unknown model".to_owned(),
                    Some(s) if matches!(s, "Other" | "Unknown model") || s.starts_with('"') => {
                        format!(r#""{s}""#)
                    }
                    Some(s) => s.to_owned(),
                };
                (label, m)
            })
            .collect();
        models.sort_by_key(|(_, m)| std::cmp::Reverse(m.total()));
        let mut sum = Mix::default();
        for (_, model) in &models {
            sum.merge(model);
        }
        // Group for the full chart first. A supplementary table must never
        // hide a previously visible model as the terminal grows.
        let capacity = if height >= 16 { 6 } else { 4 };
        let gaps = models.len().min(capacity).saturating_sub(1) as u16;
        let limit_for = |rows: u16| {
            let pixels = 4 * u128::from(rows.saturating_sub(gaps).max(1));
            let visible = models.partition_point(|(_, m)| {
                u128::from(m.total()) * pixels >= u128::from(sum.total())
            });
            (visible + 1).clamp(2, capacity).min(models.len())
        };
        let limit = limit_for(height);
        let reduced = height.saturating_sub(limit as u16 + 2);
        let plot_height = if reduced >= 16 && limit_for(reduced) >= limit {
            reduced
        } else {
            height
        };
        if models.len() > limit {
            let mut other = Mix::default();
            for (_, m) in models.drain(limit - 1..) {
                other.merge(&m);
            }
            models.push(("Other".into(), other));
        }
        let mut flow = Self {
            models,
            sum,
            plot_height,
        };
        flow.order_models();
        flow
    }

    fn order_models(&mut self) {
        // At most six models. For each subset find its best first model,
        // reusing the optimum for the remaining stack. Ties keep size order.
        let n = self.models.len();
        let cost: Vec<Vec<_>> = self
            .models
            .iter()
            .map(|(_, a)| {
                self.models
                    .iter()
                    .map(|(_, b)| a.crossings_above(b))
                    .collect()
            })
            .collect();
        let mut best = vec![(0.0, 0); 1 << n];
        for mask in 1..best.len() {
            let mut min = f64::INFINITY;
            for (i, row) in cost.iter().enumerate() {
                if mask & (1 << i) == 0 {
                    continue;
                }
                let rest = mask ^ (1 << i);
                let score = best[rest].0
                    + (0..n)
                        .filter(|j| rest & (1 << j) != 0)
                        .map(|j| row[j])
                        .sum::<f64>();
                if score < min {
                    best[mask] = (score, i);
                    min = score;
                }
            }
        }
        let mut mask = best.len() - 1;
        let mut models = std::mem::take(&mut self.models);
        while mask != 0 {
            let i = best[mask].1;
            self.models.push(std::mem::take(&mut models[i]));
            mask ^= 1 << i;
        }
    }
}

pub fn render(frame: &mut Frame<'_>, area: Rect, app: &mut App, theme: &Theme) {
    app.flow_nodes.clear();
    app.flow_comparison = None;
    draw(frame, area, app, theme);
    if !app
        .flow_nodes
        .iter()
        .any(|(key, _)| Some(key) == app.flow_focus.as_ref())
    {
        app.flow_focus = None;
    }
}

fn draw(frame: &mut Frame<'_>, area: Rect, app: &mut App, theme: &Theme) {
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
    let focused = flow
        .models
        .iter()
        .find(|(name, _)| Some(name) == app.flow_focus.as_ref());
    let mix = focused.map_or(&flow.sum, |(_, m)| m);
    if body.height > 0 && width >= 64 {
        let summary = Rect::new(area.x, footer.y - 1, area.width, 1);
        metrics::summary(
            frame,
            summary,
            focused.map(|(name, _)| name.as_str()),
            mix,
            total,
            theme,
        );
    }
    let legend = |exact: bool| {
        let mut line = Line::default();
        for (i, value) in mix.kinds.into_iter().enumerate() {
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
        for (i, n) in mix.kinds.into_iter().enumerate() {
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

    let mut plot = body;
    if theme.monochrome || body.width < 76 || body.height < 9 {
        plot.height = body.height.min(flow.models.len() as u16 + 1);
        render_table(frame, plot, &flow, theme, app);
    } else {
        plot.height = flow.plot_height;
        chart::render(frame, plot, &flow, theme, app);
    }
    let rows = flow.models.len() as u16 + 1;
    if width >= 76 && body.height > plot.height + rows {
        let comparison = Rect::new(body.x, plot.bottom() + 1, body.width, rows);
        app.flow_comparison = Some(Rect::new(
            comparison.x,
            comparison.y + 1,
            comparison.width,
            rows - 1,
        ));
        metrics::comparison(frame, comparison, &flow, theme, app.flow_focus.as_deref());
    }
}

fn compact(n: u64) -> String {
    match n {
        1_000_000_000_000.. => format!("{:.1e}", n as f64),
        _ => format::token_count(n),
    }
}

fn render_table(frame: &mut Frame<'_>, area: Rect, flow: &Flow, theme: &Theme, app: &mut App) {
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
        if Some(name) == app.flow_focus.as_ref() {
            line = line.style(if theme.monochrome {
                theme.title().add_modifier(Modifier::REVERSED)
            } else {
                theme.selection(true)
            });
        }
        app.flow_nodes.push((name.clone(), row));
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
            input_uncached: count - count / 5 - count / 2 - count / 10,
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

    fn screen(app: &mut App, width: u16, height: u16, mono: bool) -> String {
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
        assert!(screen(&mut app, 80, 13, false).contains("No tokens"));
    }

    #[test]
    fn focused_path_metrics_follow_daily_data_and_keep_writes_separate() {
        let mut row = session(Client::Codex, "alpha", 200, true);
        row.daily[0].models[0].tokens.reasoning_has_unknown = true;
        let mut app = app(vec![
            row,
            session(Client::Gjc, "alpha", 900, false),
            session(Client::Claude, "beta", 300, true),
        ]);
        app.period_filter = PeriodFilter::Today;
        app.flow_focus = Some("alpha".into());
        for mono in [false, true] {
            let text = screen(&mut app, 120, 37, mono);
            let summary = text.lines().rev().nth(1).unwrap();
            assert!(
                summary.contains("Codex → alpha") && summary.contains("40.00% share"),
                "{text}"
            );
            assert!(
                summary.contains("40 uncached") && summary.contains("20+ reasoning"),
                "{text}"
            );
            let legend = text.lines().last().unwrap();
            assert!(
                legend.contains("Cache read 100")
                    && legend.contains("New input 60")
                    && legend.contains("Output 40"),
                "{text}"
            );
            let row = text.lines().find(|s| s.contains("› alpha")).unwrap();
            assert_eq!(
                row.split_whitespace().collect::<Vec<_>>(),
                ["›", "alpha", "40.00%", "62%", "40", "20", "40", "20+"]
            );
            assert_eq!(app.flow_nodes.len(), 2);
        }
    }

    #[test]
    fn comparison_leaves_six_chart_nodes_visible_at_its_breakpoint() {
        let mut app = app((0..6)
            .map(|i| session(Client::Claude, &format!("model-{i}"), 100, true))
            .collect());
        for h in [27, 28] {
            let text = screen(&mut app, 80, h, false);
            assert_eq!(text.contains("Read rate"), h == 28);
            assert!(text.contains("All paths") && text.contains('⣿'));
            assert_eq!(app.flow_nodes.len(), 6);
            if h == 28 {
                let header = text.lines().position(|l| l.contains("Read rate")).unwrap();
                assert!(
                    app.flow_nodes
                        .iter()
                        .all(|(_, node)| node.bottom() as usize <= header)
                );
            }
        }
    }

    #[test]
    fn adding_comparison_does_not_hide_thin_flows() {
        let mut app = app([90, 2, 2, 2, 2, 2]
            .into_iter()
            .enumerate()
            .map(|(i, n)| session(Client::Claude, &format!("model-{i}"), n, true))
            .collect());
        for h in 25..=34 {
            screen(&mut app, 80, h, false);
            assert_eq!(app.flow_nodes.len(), 6, "height {h}");
        }
    }

    #[test]
    fn inconsistent_cache_stays_unknown_even_when_merged_totals_look_valid() {
        let mut row = session(Client::Codex, "mixed", 100, true);
        row.models[0].tokens.cache_input_inconsistent = true;
        let mut app = app(vec![row]);
        assert_eq!(Flow::collect(&app, 9).sum.kinds, [0, 0, 0, 100]);
        assert!(screen(&mut app, 80, 13, false).contains("Unknown"));
    }

    #[test]
    fn invalid_breakdowns_do_not_invent_usage_or_overflow() {
        let mut row = session(Client::Claude, "test", u64::MAX, true);
        row.models[0].tokens.input_total = u64::MAX;
        let mut app = app(vec![row]);
        let flow = Flow::collect(&app, 9);
        assert_eq!(flow.sum.kinds, [0, 0, 0, u64::MAX]);
        let screen = screen(&mut app, 80, 13, false);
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
        let mut app = App::with_snapshots(aggregate(vec![]).unwrap(), claude, None, true);
        for (width, height) in [(112, 21), (120, 25)] {
            let text = screen(&mut app, width, height, false);
            assert!(
                text.contains("Claude") && text.contains("1,000,000 tokens"),
                "{text}"
            );
            assert!(text.contains("Other 5"), "{text}");
        }
    }

    #[test]
    fn sankey_keeps_distinct_nodes_and_other_at_minimum_width() {
        let mut app = app([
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
        let text = screen(&mut app, 80, 13, false);
        assert!(
            text.contains("Other 60")
                && text.contains("Output 60")
                && text.contains("Codex 50")
                && text.contains('長')
                && text.contains("… 40"),
            "{text}"
        );
        assert!(text.contains('\u{28ff}') && !text.contains('█'), "{text}");
        let mono = screen(&mut app, 112, 21, true);
        assert!(mono.contains("Codex → Output") && !mono.contains('█'));
    }
    #[test]
    fn six_models_retain_weight_and_long_labels_leave_visible_outgoing_paths() {
        let mut app = app((0..6)
            .map(|i| {
                session(
                    Client::Codex,
                    &format!("model-{i}-with-a-very-long-name"),
                    if i == 0 { 75 } else { 5 },
                    true,
                )
            })
            .collect());
        screen(&mut app, 80, 20, false);
        assert_eq!(app.flow_nodes.len(), 6);
        let largest = app
            .flow_nodes
            .iter()
            .find(|(name, _)| name.starts_with("model-0"))
            .unwrap()
            .1;
        for (name, node) in &app.flow_nodes {
            if !name.starts_with("model-0") {
                assert!(largest.height > node.height);
            }
            // The rightmost node starts before the token-type labels.
            assert!(node.right() + 4 <= 80 - 2 - 2 - "Cache read 47 ".len() as u16);
        }
    }

    #[test]
    fn orders_models_by_crossings_on_both_sides() {
        let mut a = session(Client::Codex, "output", 200, true);
        a.models[0].tokens = TokenStats {
            total_tokens: 200,
            output_total: 200,
            ..Default::default()
        };
        let mut b = session(Client::Codex, "cache", 100, true);
        b.models[0].tokens = TokenStats {
            total_tokens: 100,
            input_total: 100,
            cache_read: 100,
            ..Default::default()
        };
        let app = app(vec![a, b, session(Client::Claude, "third", 300, true)]);
        let flow = Flow::collect(&app, 20);
        assert_eq!(
            flow.models
                .iter()
                .map(|(s, _)| s.as_str())
                .collect::<Vec<_>>(),
            ["cache", "output", "third"]
        );
    }

    #[test]
    fn focus_colors_both_halves_and_survives_table_fallback() {
        let mut app = app(vec![
            session(Client::Claude, "beta", 300, true),
            session(Client::Codex, "alpha", 200, true),
        ]);
        let theme = Theme::default();
        let mut term = Terminal::new(TestBackend::new(120, 24)).unwrap();
        app.flow_focus = Some("alpha".into());
        term.draw(|f| render(f, f.area(), &mut app, &theme))
            .unwrap();
        let buf = term.backend().buffer();
        let [(first, a), (second, b)] = app.flow_nodes.as_slice() else {
            panic!()
        };
        assert_eq!((first.as_str(), second.as_str()), ("alpha", "beta"));
        assert!(a.bottom() <= b.top());
        let mut partial = false;
        for (x, color) in [
            (a.x - 6, theme.series(0)),
            (a.right() + 2, theme.flow_model(0)),
        ] {
            let mut selected = false;
            let mut dimmed = false;
            for y in a.top()..b.bottom() {
                let cell = &buf[(x, y)];
                let ch = cell.symbol().chars().next().unwrap();
                if ch == ' ' {
                    continue;
                }
                assert!(('⠁'..='⣿').contains(&ch));
                partial |= ch != '⣿';
                if cell.modifier.contains(Modifier::BOLD) {
                    assert_eq!(Some(cell.fg), color.fg);
                    assert!(!cell.modifier.contains(Modifier::DIM));
                    selected = true;
                }
                dimmed |= cell.modifier.contains(Modifier::DIM);
            }
            assert!(selected && dimmed);
        }
        assert!(partial);
        let text = screen(&mut app, 72, 15, true);
        assert!(text.contains("alpha") && text.contains("beta") && text.contains("500 tokens"));
        assert_eq!(app.flow_nodes.len(), 2);
        assert_eq!(app.flow_focus.as_deref(), Some("alpha"));
        app.snapshot.sessions.clear();
        screen(&mut app, 120, 24, false);
        assert!(app.flow_nodes.is_empty() && app.flow_focus.is_none());
    }

    #[test]
    fn first_and_last_labels_stay_inside_compact_plot() {
        let mut app = app(vec![
            session(Client::Codex, "alpha", 100, true),
            session(Client::Gjc, "beta", 100, true),
            session(Client::OpenCode, "gamma", 100, true),
            session(Client::Claude, "delta", 100, true),
        ]);
        for name in ["alpha", "delta"] {
            app.flow_focus = Some(name.into());
            let text = screen(&mut app, 80, 16, false);
            assert!(text.contains(&format!("›{name} 100")), "{text}");
            assert_eq!(app.flow_nodes.len(), 4);
            for (key, rect) in &app.flow_nodes {
                assert!(rect.top() >= 2 && rect.bottom() <= 14 && rect.right() <= 78);
                assert!(
                    text.lines()
                        .skip(rect.top() as usize)
                        .take(rect.height as usize)
                        .any(|line| line.contains(key))
                );
            }
            let text = screen(&mut app, 80, 16, true);
            assert!(text.contains(name) && !text.contains('⣿'));
        }
    }
}
