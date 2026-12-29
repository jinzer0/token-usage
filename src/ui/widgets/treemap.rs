//! Clickable treemaps share the same weighted geometry for drawing and hit tests.
use super::{charts, table};
use crate::ui::{
    app::{App, ViewTab},
    format,
    theme::Theme,
};
use ratatui::{
    Frame,
    layout::{Margin, Position, Rect},
    style::Modifier,
    text::{Line, Span},
};
use tui_chart::Treemap;

struct Tile {
    pos: Option<usize>,
    tokens: u64,
    rect: Rect,
    legend: Rect,
}

pub(in crate::ui) fn chart_split(area: Rect) -> (Rect, Rect) {
    let width = (area.width / 2).max(45).min(area.width);
    let chart = Rect { width, ..area };
    let map =
        Rect::new(chart.right(), area.y, area.width - width, area.height).inner(Margin::new(2, 0));
    (chart, map)
}

fn selected(app: &App) -> Option<usize> {
    if app.tab == ViewTab::Models {
        app.selected_model_position()
    } else {
        app.selected_filtered_position()
    }
}

fn tiles(app: &App, area: Rect) -> Vec<Tile> {
    if area.width == 0 || area.height < 2 {
        return Vec::new();
    }
    let mut entries: Vec<_> = if app.tab == ViewTab::Models {
        app.model_rows
            .iter()
            .map(|row| row.tokens.total_tokens)
            .enumerate()
            .collect()
    } else {
        app.filtered_sessions
            .iter()
            .map(|&i| app.display_session_tokens(i).map_or(0, |t| t.total_tokens))
            .enumerate()
            .collect()
    };
    entries.retain(|&(_, tokens)| tokens > 0);
    // Short, wide charts can keep their full height with a legend on the right.
    let beside = area.height <= 6 && area.width >= 52;
    let capacity = if beside {
        area.height
    } else {
        area.height.div_ceil(2).clamp(2, 16)
    };
    // Reserve a legend row for the active item even if its proportional area
    // rounds to zero cells. Only format names for the rows we actually draw.
    let cap = usize::from(capacity);
    let active = selected(app);
    let mut other = 0;
    if entries.len() > cap {
        entries.select_nth_unstable_by_key(cap - 1, |&(i, n)| {
            (Some(i) != active, std::cmp::Reverse(n), i)
        });
        other = entries
            .drain(cap - 1..)
            .fold(0u64, |sum, (_, n)| sum.saturating_add(n));
    }
    entries.sort_by_key(|&(i, n)| (std::cmp::Reverse(n), i));
    let rows = entries.len() as u16 + u16::from(other > 0);
    let (area, legend) = if beside {
        let width = (area.width / 2).max(32);
        let x = area.right() - width;
        (
            Rect {
                width: area.width - width - 1,
                ..area
            },
            Rect::new(x, area.y, width, rows),
        )
    } else {
        let gap = u16::from(area.height >= rows + 5);
        (
            Rect {
                height: area.height.saturating_sub(rows + gap),
                ..area
            },
            Rect::new(area.x, area.bottom().saturating_sub(rows), area.width, rows),
        )
    };
    let mut tiles: Vec<_> = entries
        .into_iter()
        .map(|(i, n)| (Some(i), n))
        .chain((other > 0).then_some((None, other)))
        .enumerate()
        .map(|(i, (pos, tokens))| Tile {
            pos,
            tokens,
            rect: Rect::default(),
            legend: Rect::new(legend.x, legend.y + i as u16, legend.width, 1),
        })
        .collect();
    let weights = tiles.iter().map(|t| t.tokens as f64).collect::<Vec<_>>();
    for (tile, rect) in tiles.iter_mut().zip(Treemap::layout(&weights, area)) {
        // One-column gutter. Leave a row between large vertically adjacent tiles.
        tile.rect = Rect {
            width: rect
                .width
                .saturating_sub(u16::from(rect.width > 2 && rect.right() < area.right())),
            height: rect
                .height
                .saturating_sub(u16::from(rect.height > 3 && rect.bottom() < area.bottom())),
            ..rect
        };
    }
    tiles
}

fn plot(area: Rect) -> Rect {
    Rect::new(
        area.x,
        area.y + 1,
        area.width,
        area.height.saturating_sub(1),
    )
}

pub(in crate::ui) fn at(app: &App, area: Rect, position: Position) -> Option<usize> {
    tiles(app, plot(area))
        .into_iter()
        .find(|t| t.rect.contains(position) || t.legend.contains(position))?
        .pos
}

pub(in crate::ui) fn expanded_area(area: Rect) -> Rect {
    let body = table::body(area);
    Rect::new(body.x, area.y, body.width, area.height)
}

pub(super) fn render_expanded(frame: &mut Frame<'_>, area: Rect, app: &App, theme: &Theme) {
    render(frame, expanded_area(area), app, theme, true);
}

pub(super) fn render(frame: &mut Frame<'_>, area: Rect, app: &App, theme: &Theme, expanded: bool) {
    let is_models = app.tab == ViewTab::Models;
    let heading = if is_models {
        "Model treemap"
    } else {
        "Session treemap"
    };
    let counts = if is_models {
        app.model_rows.len()
    } else {
        app.filtered_sessions.len()
    };
    let hint = if expanded { "t table" } else { "t expand" };
    let query = if app.search.query.is_empty() {
        String::new()
    } else {
        format!(" /{}", app.search.query)
    };
    frame.render_widget(
        table::heading(
            &format!("{heading} ({counts}){query}"),
            hint,
            &[],
            area.width as usize,
            expanded,
            theme,
        ),
        Rect { height: 1, ..area },
    );
    let area = plot(area);
    let tiles = tiles(app, area);
    if tiles.is_empty() {
        frame.render_widget(
            Line::styled(
                if counts == 0 {
                    "No matching usage"
                } else {
                    "No tokens in scope"
                },
                theme.muted_text(),
            ),
            area,
        );
        return;
    }
    let selected = selected(app);
    // Session shares match the roster, whereas Models keeps the client-period
    // denominator when a search hides part of the model ranking.
    let total = if is_models {
        app.filtered_total_tokens()
    } else {
        tiles
            .iter()
            .map(|t| t.tokens)
            .fold(0u64, u64::saturating_add)
    };
    for (index, tile) in tiles.into_iter().enumerate() {
        let active = tile.pos.is_some() && tile.pos == selected;
        let number = format!("{:02}", index + 1);
        let name = |width| match tile.pos {
            None => format::truncate_ellipsis("Other", width),
            Some(i) if is_models => format::truncate_ellipsis(&app.model_rows[i].model, width),
            Some(i) => format::session_label_at_width(
                &app.snapshot.sessions[app.filtered_sessions[i]],
                width,
            ),
        };
        let value = format::token_count(tile.tokens);
        let share = tile.tokens as f64 * 100.0 / total.max(1) as f64;
        let pct = if share < 0.005 {
            "<0.01%".into()
        } else {
            format!("{share:.2}%")
        };
        let accent = tile
            .pos
            .map_or_else(|| theme.muted_text(), |i| theme.series(i));
        let accent = accent.add_modifier(Modifier::BOLD);
        let marker = if active { "›" } else { " " };
        let width = usize::from(tile.legend.width);
        let amounts = format!("{value}  {} ", format::pad_left(&pct, 7));
        let space = width.saturating_sub(6 + amounts.len());
        let label = name(space);
        let padding = " ".repeat(space - format::display_width(&label));
        frame.render_widget(
            Line::from(vec![
                Span::styled(format!("{marker}{number}  {label}"), accent),
                Span::styled(format!("{padding} {amounts}"), theme.number()),
            ]),
            tile.legend,
        );

        let r = tile.rect;
        if r.is_empty() {
            continue;
        }
        let style = theme.tile(tile.pos, active);
        frame.buffer_mut().set_style(r, style);
        let padding = u16::from(r.width >= 4);
        let width = usize::from(r.width - padding);
        let label = if width >= 10 {
            format!("{number}  {}", name(width - 4))
        } else if width >= 2 {
            number
        } else {
            // Circled numerals fit a single column even for entries 10–16.
            char::from_u32('①' as u32 + index as u32)
                .unwrap()
                .to_string()
        };
        let y = r.y + u16::from(r.height >= 5);
        let line = |y| Rect::new(r.x + padding, y, r.width - padding, 1);
        frame.render_widget(
            Line::styled(label, style.add_modifier(Modifier::BOLD)),
            line(y),
        );
        if r.height > 1 && width >= 8 {
            let both = format!("{value} · {pct}");
            if format::display_width(&both) <= width {
                frame.render_widget(Line::styled(both, style), line(y + 1));
            } else if value.len() <= width {
                frame.render_widget(Line::styled(value, style), line(y + 1));
            }
        }
        if expanded
            && width >= 12
            && r.height >= 5
            && let Some(pos) = tile.pos
        {
            let cache_row = r.bottom() - 1 - u16::from(r.height >= 6);
            let (cache, trend) = tile_metrics(app, pos, width);
            frame.render_widget(Line::styled(cache, style), line(cache_row));
            if let Some(trend) = trend {
                frame.render_widget(Line::styled(trend, style), line(cache_row - 1));
            }
        }
    }
}

fn tile_metrics(app: &App, pos: usize, width: usize) -> (String, Option<String>) {
    // The date view reports only the selected day's counters.
    let days = if app.tab == ViewTab::Dates {
        Vec::new()
    } else {
        app.recent_days()
    };
    let (tokens, values): (_, Vec<u64>) = if app.tab == ViewTab::Models {
        let model = &app.model_rows[pos];
        (
            Some(model.tokens.clone()),
            days.iter()
                .map(|&day| app.model_tokens_on(&model.model, day))
                .collect(),
        )
    } else {
        let index = app.filtered_sessions[pos];
        let session = &app.snapshot.sessions[index];
        (
            app.display_session_tokens(index),
            days.iter()
                .map(|&day| {
                    session
                        .daily
                        .iter()
                        .find(|d| d.day == Some(day))
                        .map_or(0, |d| d.tokens.total_tokens)
                })
                .collect(),
        )
    };
    let rate = tokens
        .filter(|t| t.input_total > 0 && t.cache_read <= t.input_total)
        .map_or_else(
            || "—".into(),
            |t| format::percentage(t.cache_read, t.input_total),
        );
    let label = if width >= 17 { "Cache read" } else { "Cache" };
    let trend = (!days.is_empty()).then(|| {
        let prefix = if width >= 22 { "Activity  " } else { "" };
        format!("{prefix}{}d  {}", days.len(), charts::spark(&values))
    });
    (format!("{label}  {rate}"), trend)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::app::daily_test_snapshot;

    #[test]
    fn grouping_keeps_selection_and_totals_with_precise_hits() {
        let mut app = App::new(daily_test_snapshot([true; 3]));
        app.switch_tab(ViewTab::Models);
        let model = app.model_rows[0].clone();
        app.model_rows = (1..=40)
            .map(|n| {
                let mut row = model.clone();
                row.model = format!("모델 {n}");
                row.tokens.total_tokens = n + 20;
                row
            })
            .collect();
        app.select_model_at(1);
        let area = Rect::new(3, 2, 50, 8);
        let all = tiles(&app, plot(area));
        assert!(all.len() <= 16);
        assert!(all.iter().any(|tile| tile.pos == Some(1)));
        assert!(all.iter().any(|tile| tile.pos.is_none()));
        assert_eq!(all.iter().map(|tile| tile.tokens).sum::<u64>(), 1620);
        assert_eq!(at(&app, area, Position::new(area.x, area.y)), None);
        for tile in all {
            assert!(!tile.rect.is_empty());
            assert_eq!(
                at(&app, area, Position::new(tile.rect.x, tile.rect.y)),
                tile.pos
            );
        }
    }

    fn draw(app: &App, area: Rect, mono: bool) -> String {
        use ratatui::{Terminal, backend::TestBackend};
        let mut terminal = Terminal::new(TestBackend::new(area.width, area.height)).unwrap();
        let mut theme = Theme::default();
        theme.monochrome = mono;
        terminal
            .draw(|frame| render(frame, area, app, &theme, true))
            .unwrap();
        terminal
            .backend()
            .buffer()
            .content
            .chunks(area.width as usize)
            .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn expanded_metrics_follow_filtered_rows_and_stay_inside_tiles() {
        let mut app = App::new(daily_test_snapshot([true; 3]));
        let area = Rect::new(0, 0, 64, 14);
        let screen = draw(&app, area, true);
        assert!(
            screen.contains("7d  ·····▃█") && screen.contains("Cache read  4.5%"),
            "{screen}"
        );
        assert!(!draw(&app, Rect::new(0, 0, 30, 6), true).contains("Cache"));
        app.switch_tab(ViewTab::Models);
        app.start_search();
        for c in "day-new".chars() {
            app.push_search_char(c);
        }
        let screen = draw(&app, area, false);
        assert!(
            screen.contains("7d  ······█") && screen.contains("Cache read  5.0%"),
            "{screen}"
        );
        assert!(!screen.contains("day-old"));
        let tile = tiles(&app, plot(area)).remove(0);
        assert_eq!(
            at(
                &app,
                area,
                Position::new(tile.rect.x + 1, tile.rect.bottom() - 2)
            ),
            Some(0)
        );
        app.model_rows[0].tokens.input_total = 0;
        assert!(draw(&app, area, true).contains("Cache read  —"));
    }

    #[test]
    fn compact_and_expanded_legends_match_numbered_tiles() {
        let mut app = App::new(daily_test_snapshot([true; 3]));
        app.switch_tab(ViewTab::Models);
        app.select_model_at(1);
        for (w, h) in [(32, 6), (60, 6), (68, 22)] {
            let area = Rect::new(0, 0, w, h);
            let screen = draw(&app, area, false);
            let all = tiles(&app, plot(area));
            assert_eq!(all.len(), 3);
            for (i, tile) in all.iter().enumerate() {
                let entry = screen.lines().nth(tile.legend.y as usize).unwrap();
                assert!(
                    entry.contains(&format!("{:02}  {}", i + 1, app.model_rows[i].model)),
                    "{screen}"
                );
                assert!(entry.contains(["63.64%", "27.27%", "9.09%"][i]), "{screen}");
                assert_eq!(
                    at(
                        &app,
                        area,
                        Position::new(tile.legend.right() - 1, tile.legend.y)
                    ),
                    Some(i)
                );
            }
            assert!(screen.contains("›02"), "{screen}");
            assert!(screen.matches("03").count() >= 2, "{screen}");
        }
    }

    #[test]
    fn single_column_tiles_keep_their_two_digit_legend_reference() {
        let mut app = App::new(daily_test_snapshot([true; 3]));
        app.switch_tab(ViewTab::Models);
        let model = app.model_rows[0].clone();
        app.model_rows = (0..10)
            .map(|i| {
                let mut row = model.clone();
                row.model = format!("Model {i}");
                row.tokens.total_tokens = if i == 0 { 2190 } else { 10 };
                row
            })
            .collect();
        let area = Rect::new(0, 0, 38, 26);
        let all = tiles(&app, plot(area));
        assert_eq!(all[9].rect.width, 1);
        let screen = draw(&app, area, false);
        assert!(
            screen.contains('⑩') && screen.contains("10  Model 9"),
            "{screen}"
        );
    }

    #[test]
    fn tiny_selected_model_remains_clickable_in_monochrome_legend() {
        let mut app = App::new(daily_test_snapshot([true; 3]));
        app.switch_tab(ViewTab::Models);
        app.model_rows[0].tokens.total_tokens = 1_000_000;
        app.model_rows[2].tokens.total_tokens = 1;
        app.snapshot.sessions[0].tokens.total_tokens = 1_000_301;
        app.select_model_at(2);
        let area = Rect::new(0, 0, 68, 22);
        let all = tiles(&app, plot(area));
        let tiny = &all[2];
        assert!(tiny.rect.is_empty());
        assert_eq!(
            at(&app, area, Position::new(tiny.legend.x, tiny.legend.y)),
            Some(2)
        );
        let screen = draw(&app, area, true);
        assert!(screen.contains("›03  day-old"), "{screen}");
        assert!(screen.contains("<0.01%"), "{screen}");
    }

    #[test]
    fn session_tile_and_legend_share_a_single_line_title() {
        let mut app = App::new(daily_test_snapshot([true; 3]));
        app.snapshot.sessions[0].name = Some("작업\n테스트".into());
        let area = Rect::new(0, 0, 50, 10);
        let screen = draw(&app, area, false);
        // TestBackend inserts a blank continuation cell after each wide character.
        assert_eq!(
            screen.replace(' ', "").matches("01작업테스트").count(),
            2,
            "{screen}"
        );
        assert_eq!(screen.matches("100.00%").count(), 2, "{screen}");
        assert_eq!(at(&app, area, Position::new(1, 9)), Some(0));
        assert_eq!(at(&app, area, Position::new(1, 8)), None);
    }

    #[test]
    fn zero_tokens_have_no_clickable_tiles() {
        let mut app = App::new(daily_test_snapshot([true; 3]));
        app.snapshot.sessions[0].tokens.total_tokens = 0;
        assert!(tiles(&app, Rect::new(0, 0, 40, 5)).is_empty());
    }
}
