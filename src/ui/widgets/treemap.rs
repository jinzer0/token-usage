//! Clickable treemaps share the same weighted geometry for drawing and hit tests.
use super::table;
use crate::ui::{
    app::{App, ViewTab},
    format,
    theme::Theme,
};
use ratatui::{
    Frame,
    layout::{Margin, Position, Rect},
    style::Modifier,
    text::Line,
};
use tui_chart::Treemap;

struct Tile<'a> {
    pos: Option<usize>,
    name: &'a str,
    tokens: u64,
    rect: Rect,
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

fn tiles(app: &App, area: Rect) -> Vec<Tile<'_>> {
    let mut entries: Vec<_> = if app.tab == ViewTab::Models {
        app.model_rows
            .iter()
            .enumerate()
            .map(|(i, row)| (i, row.model.as_str(), row.tokens.total_tokens))
            .collect()
    } else {
        app.filtered_sessions
            .iter()
            .enumerate()
            .map(|(pos, &i)| {
                let row = &app.snapshot.sessions[i];
                (
                    pos,
                    row.name.as_deref().unwrap_or(&row.key.id.0),
                    app.display_session_tokens(i).map_or(0, |t| t.total_tokens),
                )
            })
            .collect()
    };
    entries.retain(|&(_, _, tokens)| tokens > 0);
    // Bound geometry cost and group the tail. Include the active item even
    // when a user navigates to a smaller row using the keyboard.
    let cap = (usize::from(area.width) * usize::from(area.height) / 38).clamp(3, 16);
    let active = selected(app);
    let mut other = 0;
    if entries.len() > cap {
        entries.select_nth_unstable_by_key(cap - 1, |&(i, _, n)| {
            (Some(i) != active, std::cmp::Reverse(n), i)
        });
        other = entries
            .drain(cap - 1..)
            .fold(0u64, |sum, (_, _, n)| sum.saturating_add(n));
    }
    entries.sort_by_key(|&(i, _, n)| (std::cmp::Reverse(n), i));
    let mut tiles: Vec<_> = entries
        .into_iter()
        .map(|(i, name, tokens)| Tile {
            pos: Some(i),
            name,
            tokens,
            rect: Rect::default(),
        })
        .collect();
    if other > 0 {
        tiles.push(Tile {
            pos: None,
            name: "Other",
            tokens: other,
            rect: Rect::default(),
        });
    }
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
        .find(|t| t.rect.contains(position))?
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
    for tile in tiles {
        let r = tile.rect;
        if r.is_empty() {
            continue;
        }
        let active = tile.pos.is_some() && tile.pos == selected;
        let style = theme.tile(tile.pos, active);
        frame.buffer_mut().set_style(r, style);
        let padding = u16::from(r.width >= 9);
        let label_width = usize::from(r.width - padding);
        let label = if active {
            format!("› {}", tile.name)
        } else {
            tile.name.to_owned()
        };
        let y = r.y + u16::from(r.height >= 5);
        let line = |y| Rect::new(r.x + padding, y, r.width - padding, 1);
        let label = format::truncate_ellipsis(&label, label_width);
        frame.render_widget(
            Line::styled(label, style.add_modifier(Modifier::BOLD)),
            line(y),
        );
        if r.height > 1 {
            let value = format::token_count(tile.tokens);
            let pct = format::percentage(tile.tokens, total);
            let both = format!("{value} · {pct}");
            let text = if format::display_width(&both) <= label_width {
                both
            } else if value.len() <= label_width {
                value
            } else if pct.len() <= label_width {
                pct
            } else {
                continue;
            };
            frame.render_widget(Line::styled(text, style), line(y + 1));
        }
    }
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

    #[test]
    fn zero_tokens_have_no_clickable_tiles() {
        let mut app = App::new(daily_test_snapshot([true; 3]));
        app.snapshot.sessions[0].tokens.total_tokens = 0;
        assert!(tiles(&app, Rect::new(0, 0, 40, 5)).is_empty());
    }
}
