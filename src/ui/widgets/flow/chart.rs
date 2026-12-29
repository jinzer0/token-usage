use super::{App, CLIENTS, Flow, KINDS, Theme, compact, format};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Modifier, Style},
    symbols::braille::BRAILLE,
};

// Vertical coordinates are half-open intervals in dots, local to the plot.
#[derive(Clone, Copy, Default, Debug)]
struct Band {
    top: i32,
    bottom: i32,
}

impl Band {
    fn row(self) -> u16 {
        ((self.top + self.bottom) / 8) as u16
    }

    // Allocate the smallest links first so rounding a very small flow up
    // to one dot never pushes the last one off the edge.
    fn split(self, weights: &[u64], spacing: i32, minimum: i32) -> Vec<Self> {
        let mut order: Vec<_> = (0..weights.len()).filter(|&i| weights[i] > 0).collect();
        order.sort_by_key(|&i| weights[i]);
        let mut total: u128 = weights.iter().map(|&n| n as u128).sum();
        let mut dots = self.bottom - self.top;
        let mut sizes = vec![0; weights.len()];
        for i in order {
            let weight = weights[i] as u128;
            let size = ((weight * dots as u128 + total / 2) / total) as i32;
            sizes[i] = size.max(minimum);
            dots -= sizes[i];
            total -= weight;
        }
        let mut top = self.top;
        sizes
            .into_iter()
            .map(|size| {
                let band = Self {
                    top,
                    bottom: top + size,
                };
                if size > 0 {
                    top += size + spacing;
                }
                band
            })
            .collect()
    }
}

struct Ribbon {
    area: Rect,
    start: Band,
    end: Band,
    style: Style,
}

impl Ribbon {
    fn draw(&self, frame: &mut Frame<'_>) {
        let width = i32::from(self.area.width) * 2;
        let sample = |x: i32| {
            let t = x as f64 / (width - 1) as f64;
            let smooth = t * t * (3.0 - 2.0 * t);
            let blend = |a: i32, b: i32| a + ((b - a) as f64 * smooth).round() as i32;
            Band {
                top: blend(self.start.top, self.end.top),
                bottom: blend(self.start.bottom, self.end.bottom),
            }
        };
        let buf = frame.buffer_mut();
        for col in 0..self.area.width {
            let x = i32::from(col) * 2;
            let halves = [sample(x), sample(x + 1)];
            let top = halves[0].top.min(halves[1].top);
            let bottom = halves[0].bottom.max(halves[1].bottom);
            for row in top / 4..(bottom + 3) / 4 {
                let mut mask = 0;
                for (dx, band) in halves.iter().enumerate() {
                    for dy in 0..4 {
                        if (band.top..band.bottom).contains(&(row * 4 + dy)) {
                            mask |= 1 << (dy * 2 + dx as i32);
                        }
                    }
                }
                if mask != 0 {
                    // A cell has only one foreground color. The last ribbon
                    // owns its mask, so a selected thin curve stays thin.
                    buf[(self.area.x + col, self.area.y + row as u16)]
                        .set_char(BRAILLE[mask])
                        .set_style(self.style);
                }
            }
        }
    }
}

pub(super) fn render(frame: &mut Frame<'_>, area: Rect, flow: &Flow, theme: &Theme, app: &mut App) {
    let labels = |names: [&str; 4], counts: [u64; 4]| {
        std::array::from_fn::<_, 4, _>(|i| {
            if counts[i] > 0 {
                format!("{} {}", names[i], compact(counts[i]))
            } else {
                String::new()
            }
        })
    };
    let clients = labels(CLIENTS, flow.sum.clients);
    let kinds = labels(KINDS, flow.sum.kinds);
    let width = |names: &[String]| names.iter().map(String::len).max().unwrap() as u16 + 1;
    let left = area.left() + width(&clients);
    let right = area.right() - width(&kinds) - 2;
    let middle = (left + (right - left) / 2) - 1;
    let plot = |x, w| Rect::new(x, area.y, w, area.height);
    let models = &flow.models;
    let focus = models
        .iter()
        .position(|(name, _)| app.flow_focus.as_ref() == Some(name));
    let totals: Vec<_> = models.iter().map(|(_, m)| m.total()).collect();
    let active = |counts: &[u64]| counts.iter().filter(|&&n| n > 0).count() as i32;
    let count = active(&totals)
        .max(active(&flow.sum.clients))
        .max(active(&flow.sum.kinds));
    // Widen gaps only when every visible model retains at least one dot.
    let double_gap_dots = i32::from(area.height) * 4 - (count - 1) * 8;
    let spacing = if area.height >= 22
        && totals
            .iter()
            .all(|&n| u128::from(n) * double_gap_dots as u128 >= u128::from(flow.sum.total()))
    {
        8
    } else {
        4
    };
    let column = |counts: &[u64], min| {
        let top = (count - active(counts)) * spacing / 2;
        let bottom = top + i32::from(area.height) * 4 - (count - 1) * spacing;
        Band { top, bottom }.split(counts, spacing, min)
    };
    let center = column(&totals, 4);
    let mut links = Vec::new();
    for incoming in [true, false] {
        let (x, names, sums, span) = if incoming {
            (
                left,
                &clients,
                &flow.sum.clients,
                plot(left + 2, middle - left - 2),
            )
        } else {
            (
                right,
                &kinds,
                &flow.sum.kinds,
                plot(middle + 3, right - middle - 3),
            )
        };
        let outer = column(sums, 4.max(models.len() as i32));
        let weights: Vec<_> = models
            .iter()
            .map(|(_, m)| if incoming { m.clients } else { m.kinds })
            .collect();
        let ports: Vec<_> = center
            .iter()
            .zip(&weights)
            .map(|(band, w)| band.split(w, 0, 1))
            .collect();
        for i in 0..4 {
            if sums[i] == 0 {
                continue;
            }
            let parts: Vec<_> = weights.iter().map(|w| w[i]).collect();
            let ends = outer[i].split(&parts, 0, 1);
            for (j, &value) in parts.iter().enumerate() {
                if value == 0 {
                    continue;
                }
                let (start, end, color) = if incoming {
                    (ends[j], ports[j][i], theme.series(i))
                } else {
                    (ports[j][i], ends[j], theme.flow_model(j))
                };
                let style = theme.flow_ribbon(color, focus.map(|k| k == j));
                let style = if focus == Some(j) {
                    style.remove_modifier(Modifier::DIM)
                } else {
                    style
                };
                links.push((
                    focus == Some(j),
                    std::cmp::Reverse(value),
                    Ribbon {
                        area: span,
                        start,
                        end,
                        style,
                    },
                ));
            }
            let node = outer[i];
            let style = if focus.is_some_and(|j| parts[j] == 0) {
                theme.muted_text()
            } else {
                theme.series(i)
            };
            Ribbon {
                area: plot(x, 2),
                start: node,
                end: node,
                style,
            }
            .draw(frame);
            let label_x = if incoming {
                left - 1 - names[i].len() as u16
            } else {
                right + 3
            };
            frame
                .buffer_mut()
                .set_string(label_x, area.y + node.row(), &names[i], theme.title());
        }
    }
    // Paint narrow paths above thick ones, and the selection above both.
    links.sort_by_key(|(selected, size, _)| (*selected, *size));
    for (_, _, link) in links {
        link.draw(frame);
    }

    // Even a one-row ribbon must extend beyond its label.
    let available = (right - middle - 3).saturating_sub(4) as usize;
    for (j, (name, _)) in models.iter().enumerate() {
        let node = center[j];
        let color = theme.flow_model(j);
        let style = if focus.is_some_and(|k| k != j) {
            theme.muted_text()
        } else {
            color
        };
        Ribbon {
            area: plot(middle, 3),
            start: node,
            end: node,
            style,
        }
        .draw(frame);
        let n = compact(totals[j]);
        let short = format::truncate_ellipsis(name, available.saturating_sub(n.len() + 3));
        let (mark, style) = match focus {
            Some(k) if k == j => ("›", theme.band().patch(color).add_modifier(Modifier::BOLD)),
            Some(_) => (" ", theme.muted_text()),
            None => (" ", color.add_modifier(Modifier::BOLD)),
        };
        let label = format!("{mark}{short} {n} ");
        let y = area.y + node.row();
        let buf = frame.buffer_mut();
        // Clear any ribbon modifiers beneath the text.
        let width = format::display_width(&label) as u16;
        for x in middle + 3..middle + 3 + width {
            buf[(x, y)].reset();
        }
        buf.set_string(middle + 3, y, label, theme.surface().patch(style));
        app.flow_nodes.push((
            name.clone(),
            Rect::new(
                middle,
                area.y + (node.top / 4) as u16,
                3 + width,
                ((node.bottom + 3) / 4 - node.top / 4) as u16,
            ),
        ));
    }
}
