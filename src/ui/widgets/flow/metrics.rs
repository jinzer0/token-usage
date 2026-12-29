use super::{CLIENTS, Flow, Mix, Theme, compact, format};
use ratatui::{
    Frame,
    layout::Rect,
    style::Modifier,
    text::{Line, Span},
};

impl Mix {
    fn cache_rate(&self) -> String {
        let [read, new, _, unknown] = self.kinds;
        if unknown == 0
            && let Some(input) = read.checked_add(new)
        {
            return format::cache_hit_rate(read, input).unwrap_or_else(|| "—".into());
        }
        "—".into()
    }

    fn count(&self, n: u64) -> String {
        if self.kinds[3] > 0 {
            "—".into()
        } else {
            compact(n)
        }
    }

    fn reasoning_count(&self) -> String {
        let mut value = self.count(self.reasoning);
        if self.partial_reasoning && self.kinds[3] == 0 {
            value.push('+');
        }
        value
    }
}

pub(super) fn summary(
    frame: &mut Frame<'_>,
    area: Rect,
    name: Option<&str>,
    mix: &Mix,
    total: u64,
    theme: &Theme,
) {
    let width = area.width as usize;
    let mut stats = Line::default();
    for (label, value) in [
        (
            "share",
            crate::ui::widgets::charts::precise_percentage(mix.total(), total),
        ),
        ("cache read", mix.cache_rate()),
        ("uncached", mix.count(mix.uncached)),
        ("reasoning", mix.reasoning_count()),
    ] {
        if label == "share" && name.is_none() {
            continue;
        }
        if stats.width() + label.len() + format::display_width(&value) + 3 + 14 > width {
            break;
        }
        stats.push_span(Span::styled(format!("  {value}"), theme.number()));
        stats.push_span(Span::styled(format!(" {label}"), theme.muted_text()));
    }
    let available = width - stats.width();
    let path = if let Some(name) = name {
        let clients = CLIENTS
            .iter()
            .zip(mix.clients)
            .filter_map(|(client, count)| (count > 0).then_some(*client))
            .collect::<Vec<_>>()
            .join("+");
        if clients.len() + 3 + format::display_width(name).min(14) <= available {
            format!("{clients} → {name}")
        } else {
            name.to_owned()
        }
    } else {
        "All paths".into()
    };
    let mut line = Line::styled(
        format::truncate_ellipsis(&path, available),
        theme.focused_title(),
    );
    line.spans.extend(stats.spans);
    frame.render_widget(line.centered(), area);
}

pub(super) fn comparison(
    frame: &mut Frame<'_>,
    area: Rect,
    flow: &Flow,
    theme: &Theme,
    focus: Option<&str>,
) {
    let labels = [
        "Share",
        "Read rate",
        "Uncached",
        "Writes",
        "Output",
        "Reasoning",
    ];
    let width = area.width as usize;
    let col = ((width - 16) / labels.len()).min(14);
    let name_width = width - col * labels.len();
    let mut rows = area.rows();
    let mut heading = format!("{:<name_width$}", "Model");
    for label in labels {
        heading.push_str(&format::pad_left(label, col));
    }
    frame.render_widget(
        Line::styled(heading, theme.column_header()),
        rows.next().unwrap(),
    );
    for (i, ((name, model), row)) in flow.models.iter().zip(rows).enumerate() {
        let active = focus == Some(name.as_str());
        let mut line = Line::styled(
            format!(
                "{}{}",
                if active { "› " } else { "  " },
                format::truncate_ellipsis(name, name_width - 3)
            ),
            theme.flow_model(i),
        );
        line.push_span(" ".repeat(name_width - line.width()));
        for (value, style) in [
            (
                crate::ui::widgets::charts::precise_percentage(model.total(), flow.sum.total()),
                theme.percentage(),
            ),
            (model.cache_rate(), theme.series(0)),
            (model.count(model.uncached), theme.number()),
            (model.count(model.writes), theme.number()),
            (model.count(model.kinds[2]), theme.series(2)),
            (model.reasoning_count(), theme.reasoning()),
        ] {
            line.push_span(Span::styled(format::pad_left(&value, col), style));
        }
        if active {
            line = line.style(if theme.monochrome {
                theme.title().add_modifier(Modifier::REVERSED)
            } else {
                theme.selection(true)
            });
        }
        frame.render_widget(line, row);
    }
}
