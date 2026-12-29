use super::{charts, overview, table};
use crate::{
    domain::TokenStats,
    ui::{
        app::App,
        format::{single_line, token_count, truncate_ellipsis},
        theme::Theme,
    },
};
use ratatui::{
    Frame,
    layout::Rect,
    text::{Line, Span},
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct Project {
    pub name: String,
    pub tokens: u64,
    sessions: usize,
    input: u64,
    cache: u64,
    invalid_cache: bool,
}

#[derive(Default)]
pub(super) struct Projects<'a>(BTreeMap<&'a str, Project>);

fn project_path(workspace: Option<&str>) -> &str {
    workspace
        .unwrap_or_default()
        .trim()
        .trim_end_matches(['/', '\\'])
}

pub(super) fn valid_cache(tokens: &TokenStats) -> bool {
    u128::from(tokens.cache_read) + u128::from(tokens.input_uncached)
        <= u128::from(tokens.input_total)
}

impl<'a> Projects<'a> {
    pub fn add(&mut self, workspace: Option<&'a str>, tokens: &TokenStats) {
        // The short name is only for display. Independent checkouts can share it.
        let path = project_path(workspace);
        let project = self.0.entry(path).or_default();
        project.sessions += 1;
        project.invalid_cache |= !valid_cache(tokens);
        project.tokens = project.tokens.saturating_add(tokens.total_tokens);
        project.input = project.input.saturating_add(tokens.input_total);
        project.cache = project.cache.saturating_add(tokens.cache_read);
    }

    pub fn ranked(self) -> Vec<Project> {
        let basename = |path: &'a str| path.rsplit(['/', '\\']).next().unwrap_or_default();
        let mut names = BTreeSet::new();
        let mut duplicates = BTreeSet::new();
        for &path in self.0.keys() {
            if !names.insert(basename(path)) {
                duplicates.insert(basename(path));
            }
        }
        let mut rows: Vec<_> = self
            .0
            .into_iter()
            .map(|(path, mut project)| {
                project.name = if path.is_empty() {
                    "No workspace".into()
                } else if duplicates.contains(basename(path)) {
                    single_line(path)
                } else {
                    single_line(basename(path))
                };
                project
            })
            .collect();
        rows.sort_by_key(|p| std::cmp::Reverse(p.tokens));
        rows
    }
}

fn row(area: Rect, offset: u16) -> Rect {
    Rect::new(area.x, area.y + offset, area.width, 1)
}

pub(super) fn render(frame: &mut Frame<'_>, area: Rect, app: &App, theme: &Theme) {
    if area.width < 50 || area.height < 5 {
        return;
    }
    let mut projects = Projects::default();
    for &index in &app.filtered_sessions {
        if let Some(tokens) = app.filtered_session_tokens(index) {
            projects.add(app.snapshot.sessions[index].workspace.as_deref(), &tokens);
        }
    }
    let projects = projects.ranked();
    if projects.is_empty() {
        return;
    }

    let mut area = area.inner(ratatui::layout::Margin::new(2, 0));
    if usize::from(area.height) > projects.len() + 2 {
        area.y += 1;
        area.height -= 1;
    }
    let total = projects
        .iter()
        .map(|p| p.tokens)
        .fold(0, u64::saturating_add);
    let width = usize::from(area.width);
    let count = projects.len().min(usize::from(area.height - 2));
    let title = if count < projects.len() {
        format!("Top projects ({count}/{})", projects.len())
    } else {
        format!("Top projects ({count})")
    };
    frame.render_widget(
        table::heading(
            &title,
            &format!("{} tokens", token_count(total)),
            &[],
            width,
            false,
            theme,
        ),
        row(area, 0),
    );

    let tokens_w = projects
        .iter()
        .take(count)
        .map(|p| token_count(p.tokens).len())
        .max()
        .unwrap_or(0)
        .max(7)
        + 1;
    let cache = width >= tokens_w + 55;
    let space = width - tokens_w - 10 - 8 - if cache { 12 } else { 0 };
    let name_w = (space * 3 / 5).min(38);
    let bar_w = space - name_w;
    let cache_label = if cache { "  Cache read" } else { "" };
    let labels = format!(
        "{:<name_w$}{:<bar_w$}{:>8}{:>10}{cache_label}{:>tokens_w$}",
        "Project",
        if bar_w >= 11 { "Usage" } else { "" },
        "Share",
        "Sessions",
        "Tokens"
    );
    frame.render_widget(Line::styled(labels, theme.column_header()), row(area, 1));
    let reserve = if usize::from(area.height) >= 2 + count + 7 {
        7
    } else {
        0
    };
    let stride: u16 = if usize::from(area.height) >= 2 + count * 2 + reserve {
        2
    } else {
        1
    };
    let used = 2 + stride * count as u16;
    if area.height - used >= 7 {
        render_trend(
            frame,
            Rect::new(area.x, area.y + used, area.width, area.height - used),
            app,
            theme,
        );
    }
    for (i, p) in projects.into_iter().take(count).enumerate() {
        let line = row(area, 1 + stride * (i as u16 + 1));
        let accent = theme.series(i);
        frame.render_widget(
            Line::styled(truncate_ellipsis(&p.name, name_w - 1), accent),
            line,
        );
        let filled = if total == 0 {
            0
        } else {
            (p.tokens as f64 / total as f64 * bar_w as f64).round() as usize
        };
        let filled_mark = if filled == 0 && p.tokens > 0 {
            "▏".into()
        } else {
            theme.series_mark(i).repeat(filled)
        };
        let unfilled = bar_w - crate::ui::format::display_width(&filled_mark);
        let share = if total == 0 {
            "—".into()
        } else {
            charts::precise_percentage(p.tokens, total)
        };
        let cache_value = if !cache {
            String::new()
        } else if p.input == 0 || p.invalid_cache || p.cache > p.input {
            format!("{:>12}", "—")
        } else {
            format!("{:>12}", crate::ui::format::percentage(p.cache, p.input))
        };
        frame.render_widget(
            Line::from(vec![
                Span::styled(filled_mark, accent),
                Span::styled("─".repeat(unfilled), theme.border()),
                Span::styled(format!("{share:>8}"), accent),
                Span::styled(format!("{:>10}{cache_value}", p.sessions), theme.header()),
                Span::styled(
                    format!("{:>tokens_w$}", token_count(p.tokens)),
                    theme.title(),
                ),
            ])
            .right_aligned(),
            line,
        );
    }
}

fn render_trend(frame: &mut Frame<'_>, area: Rect, app: &App, theme: &Theme) {
    let Some(selected) = app.selected_session() else {
        return;
    };
    let Some(&end) = app.recent_days().last() else {
        return;
    };
    let days = overview::recent_window(app, end);
    if days.len() < 2 {
        return;
    }
    let path = project_path(selected.workspace.as_deref());
    let mut values = vec![0u64; days.len()];
    for &index in &app.filtered_sessions {
        let session = &app.snapshot.sessions[index];
        if project_path(session.workspace.as_deref()) != path {
            continue;
        }
        for bucket in &session.daily {
            if let Some(day) = bucket.day
                && let Ok(i) = days.binary_search(&day)
            {
                values[i] = values[i].saturating_add(bucket.tokens.total_tokens);
            }
        }
    }
    let peak = values.iter().max().copied().unwrap_or(0);
    if peak == 0 {
        return;
    }
    let title = crate::ui::format::project_name(selected).unwrap_or_else(|| "No workspace".into());
    let dates = format!("{}–{}", days[0].format("%m/%d"), end.format("%m/%d"));
    frame.render_widget(
        table::heading(
            &format!("Daily usage  /  {title}"),
            &dates,
            &[],
            usize::from(area.width),
            false,
            theme,
        ),
        row(area, 1),
    );
    charts::trend(
        frame,
        Rect::new(area.x, area.y + 3, area.width, area.height - 4),
        &values,
        theme,
    );
    let active = values.iter().filter(|&&n| n > 0).count();
    frame.render_widget(
        table::heading(
            &format!("Peak  {}", token_count(peak)),
            &format!(
                "{active} active {}",
                if active == 1 { "day" } else { "days" }
            ),
            &[],
            usize::from(area.width),
            false,
            theme,
        ),
        row(area, area.height - 1),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::app::daily_test_snapshot;
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn valid_rows_do_not_mask_impossible_cache_rates() {
        let mut projects = Projects::default();
        for (input_total, cache_read, input_uncached) in [(10, 20, 0), (90, 0, 90)] {
            projects.add(
                Some("demo"),
                &TokenStats {
                    input_total,
                    cache_read,
                    input_uncached,
                    ..Default::default()
                },
            );
        }
        assert!(projects.ranked()[0].invalid_cache);
    }

    #[test]
    fn grouping_distinguishes_checkouts_and_keeps_missing_workspaces() {
        let mut data = Projects::default();
        for (path, tokens) in [
            (Some("/first/demo/"), 44),
            (Some("/second/demo"), 55),
            (Some("/first/demo"), 12),
            (None, 10),
        ] {
            data.add(
                path,
                &TokenStats {
                    total_tokens: tokens,
                    ..Default::default()
                },
            );
        }
        let ranked = data.ranked();
        assert_eq!(ranked.len(), 3);
        assert_eq!(ranked[0].name, "/first/demo");
        assert_eq!((ranked[0].sessions, ranked[0].tokens), (2, 56));
        assert_eq!(ranked[1].name, "/second/demo");
        assert_eq!(ranked[2].name, "No workspace");
    }

    #[test]
    fn extra_height_shows_project_trend_for_matching_sessions_only() {
        let mut snapshot = daily_test_snapshot([true, true, false]);
        snapshot.sessions[0].workspace = Some("/work/demo".into());
        let mut second = snapshot.sessions[0].clone();
        second.key.id.0 = "second".into();
        snapshot.sessions.push(second);
        let mut app = App::new(snapshot);
        let draw = |app: &App| {
            let mut terminal = Terminal::new(TestBackend::new(70, 16)).unwrap();
            terminal
                .draw(|frame| render(frame, frame.area(), app, &Theme::default()))
                .unwrap();
            terminal
                .backend()
                .buffer()
                .content()
                .iter()
                .map(|c| c.symbol())
                .collect::<String>()
        };
        let output = draw(&app);
        assert!(
            output.contains("Daily usage  /  demo") && output.contains("Peak  600"),
            "{output}"
        );
        app.search.query = "second".into();
        app.rebuild_filter();
        assert!(draw(&app).contains("Peak  300"));
    }

    #[test]
    fn narrow_ranking_uses_all_matches_for_share_and_adapts_to_search() {
        let mut snapshot = daily_test_snapshot([true, false, false]);
        let session = &snapshot.sessions[0];
        snapshot.sessions = (0..4)
            .map(|i| {
                let mut s = session.clone();
                s.workspace = Some(format!("/work/proj-{i}"));
                s.key.id.0 = i.to_string();
                s
            })
            .collect();
        let mut app = App::new(snapshot);
        let draw = |app: &App, width| {
            let mut terminal = Terminal::new(TestBackend::new(width, 5)).unwrap();
            terminal
                .draw(|frame| render(frame, frame.area(), app, &Theme::default()))
                .unwrap();
            terminal
                .backend()
                .buffer()
                .content()
                .iter()
                .map(|c| c.symbol())
                .collect::<String>()
        };
        let output = draw(&app, 50);
        assert!(
            output.contains("3/4") && output.matches("25.00%").count() == 3,
            "{output}"
        );
        app.start_search();
        for c in "proj-3".chars() {
            app.push_search_char(c);
        }
        let output = draw(&app, 80);
        assert!(
            output.contains("proj-3")
                && output.contains("100.00%")
                && output.contains("Cache read"),
            "{output}"
        );
        app.snapshot.sessions[3].tokens.total_tokens = u64::MAX;
        assert!(draw(&app, 50).contains(&token_count(u64::MAX)));
    }
}
