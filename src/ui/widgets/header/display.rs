use crate::ui::theme::Theme;
use ratatui::{
    text::{Line, Span},
    widgets::Paragraph,
};

// Two pixels per terminal row. Keep the decimal point narrow so the
// fractional part reads as part of the same number.
pub(super) fn digits(value: &str, width: usize, theme: &Theme) -> Option<Paragraph<'static>> {
    let mut lines = [Line::default(), Line::default(), Line::default()];
    for (index, ch) in value.chars().enumerate() {
        let glyph = match ch {
            '0' => ["▄▀▀▀▄", "█   █", "▀▄▄▄▀"],
            '1' => [" ▄█  ", "  █  ", " ▄█▄ "],
            '2' => ["▀▀▀▀▄", "▄▀▀▀ ", "█▄▄▄▄"],
            '3' => ["▀▀▀▀▄", " ▀▀▀▄", "▄▄▄▄▀"],
            '4' => ["█  █ ", "▀▀▀█▀", "   █ "],
            '5' => ["█▀▀▀▀", "▀▀▀▀▄", "▄▄▄▄▀"],
            '6' => ["▄▀▀▀ ", "█▀▀▀▄", "▀▄▄▄▀"],
            '7' => ["▀▀▀▀█", "  ▄▀ ", " █   "],
            '8' => ["▄▀▀▀▄", "▄▀▀▀▄", "▀▄▄▄▀"],
            '9' => ["▄▀▀▀▄", "▀▄▄▄█", " ▄▄▄▀"],
            '.' => [" ", " ", "▄"],
            'K' => ["█  ▄▀", "█▀▄  ", "█  ▀▄"],
            'M' => ["█▄ ▄█", "█ ▀ █", "█   █"],
            'B' => ["█▀▀▀▄", "█▀▀▀▄", "█▄▄▄▀"],
            _ => return None,
        };
        let style = if ch.is_ascii_alphabetic() {
            theme.bar_full()
        } else {
            theme.primary_text()
        };
        for (line, part) in lines.iter_mut().zip(glyph) {
            if index > 0 {
                line.push_span(" ");
            }
            line.push_span(Span::styled(part, style));
        }
    }
    (lines[0].width() <= width).then(|| Paragraph::new(Vec::from(lines)))
}
