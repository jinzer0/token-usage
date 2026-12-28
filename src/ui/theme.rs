mod palette;
use palette::{Depth, Palette};
use ratatui::style::{Color, Modifier, Style};

// Visual roles stay constant when switching tabs or entering Claude.
#[derive(Debug, Clone)]
pub struct Theme {
    colors: Palette,
    pub(super) monochrome: bool,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            colors: Palette::new(Depth::Ansi, false),
            monochrome: false,
        }
    }
}

impl Theme {
    pub fn detect() -> Self {
        let env = |name| std::env::var(name).unwrap_or_default();
        let depth = Depth::detect(&env("TERM"), &env("COLORTERM"));
        let background = env("COLORFGBG");
        let light = matches!(background.rsplit(';').next(), Some("7" | "15"));
        Self {
            colors: Palette::new(depth, light),
            monochrome: !env("NO_COLOR").is_empty(),
        }
    }

    pub fn surface(&self) -> Style {
        self.primary_text().bg(self.colors.canvas)
    }

    pub fn band(&self) -> Style {
        self.primary_text().bg(self.colors.panel)
    }

    pub fn input_style(&self) -> ratcn::InputStyle {
        ratcn::InputStyle {
            foreground: self.colors.text,
            background: self.colors.panel,
            adornment_foreground: self.colors.muted,
            ..ratcn::InputStyle::fallback()
        }
    }

    pub fn column_header(&self) -> Style {
        self.header().bg(self.colors.panel)
    }

    pub fn focused_title(&self) -> Style {
        self.title().fg(self.colors.mint)
    }

    pub fn selection(&self, focused: bool) -> Style {
        if focused {
            self.selected_row_focused()
        } else {
            self.selected_row_unfocused()
        }
    }

    pub fn series(&self, index: usize) -> Style {
        Style::default().fg(self.colors.series[index % self.colors.series.len()])
    }

    pub fn tile(&self, index: Option<usize>, active: bool) -> Style {
        let Some(index) = index else {
            return self.band();
        };
        if self.monochrome {
            return if active {
                self.title().add_modifier(Modifier::REVERSED)
            } else {
                self.primary_text().add_modifier(Modifier::UNDERLINED)
            };
        }
        let color = self.colors.series[index % self.colors.series.len()];
        let ink = if self.colors.canvas == Color::Reset {
            Color::Black
        } else {
            self.colors.canvas
        };
        if active {
            return Style::default().fg(ink).bg(color);
        }
        match (self.colors.canvas, color) {
            (Color::Rgb(r, g, b), Color::Rgb(x, y, z)) => {
                let tint = |base: u8, tone: u8| ((u16::from(base) * 3 + u16::from(tone)) / 4) as u8;
                self.primary_text()
                    .bg(Color::Rgb(tint(r, x), tint(g, y), tint(b, z)))
            }
            _ => self.band().fg(color),
        }
    }

    pub fn series_mark(&self, index: usize) -> &'static str {
        if self.monochrome {
            ["━", "╌", "═", "┅"][index % 4]
        } else {
            "━"
        }
    }

    /// One empty tone and five steps. Keep small nonzero values visible
    /// even in a week containing a single very large session.
    pub fn heat(&self, value: u64, peak: u64) -> Style {
        let level = Self::heat_level(value, peak);
        let bg = self.colors.heat[level];
        let fg = if level == 0 {
            self.colors.muted
        } else if matches!(bg, Color::Cyan | Color::LightCyan | Color::LightBlue) {
            Color::Black
        } else if matches!(bg, Color::Blue | Color::DarkGray) {
            Color::White
        } else if level >= 4 {
            self.colors.canvas
        } else {
            self.colors.text
        };
        Style::default().bg(bg).fg(fg)
    }

    pub fn heat_marker(&self, value: u64, peak: u64) -> &'static str {
        if self.monochrome {
            ["·", "▁", "▂", "▄", "▆", "█"][Self::heat_level(value, peak)]
        } else if value == 0 {
            "·"
        } else {
            " "
        }
    }

    fn heat_level(value: u64, peak: u64) -> usize {
        if peak == 0 || value == 0 {
            0
        } else {
            let ratio = (value.min(peak) as f64 / peak as f64).sqrt();
            (ratio * 5.0).ceil() as usize
        }
    }

    pub fn header(&self) -> Style {
        Style::default().fg(self.colors.secondary)
    }
    pub fn title(&self) -> Style {
        self.primary_text().add_modifier(Modifier::BOLD)
    }
    pub fn primary_text(&self) -> Style {
        Style::default().fg(self.colors.text)
    }
    pub fn muted_text(&self) -> Style {
        Style::default().fg(self.colors.muted)
    }
    pub fn number(&self) -> Style {
        self.primary_text()
    }
    pub fn percentage(&self) -> Style {
        self.muted_text()
    }
    pub fn reasoning(&self) -> Style {
        self.header()
    }
    pub fn border(&self) -> Style {
        Style::default().fg(self.colors.rule)
    }
    pub fn selected_row(&self) -> Style {
        self.bar_full().add_modifier(Modifier::BOLD)
    }
    pub fn model_name(&self) -> Style {
        self.primary_text()
    }
    pub fn key_hint(&self) -> Style {
        self.selected_row()
    }
    pub fn warning(&self) -> Style {
        Style::default().fg(self.colors.warning)
    }
    pub fn error(&self) -> Style {
        Style::default()
            .fg(self.colors.error)
            .add_modifier(Modifier::BOLD)
    }
    pub fn bar_full(&self) -> Style {
        Style::default().fg(self.colors.mint)
    }
    pub fn tab_active(&self) -> Style {
        if self.monochrome {
            self.title().add_modifier(Modifier::REVERSED)
        } else {
            self.title().fg(self.colors.on_mint).bg(self.colors.mint)
        }
    }
    pub fn subtab_active(&self) -> Style {
        self.focused_title().add_modifier(Modifier::UNDERLINED)
    }
    pub fn tab_inactive(&self) -> Style {
        self.muted_text()
    }
    pub fn selected_row_focused(&self) -> Style {
        let fg = if self.colors.selection == self.colors.mint {
            Color::Black
        } else {
            self.colors.mint
        };
        self.selected_row().fg(fg).bg(self.colors.selection)
    }
    pub fn selected_row_unfocused(&self) -> Style {
        self.selected_row()
    }
    pub fn delta_positive(&self) -> Style {
        self.warning()
    }
    pub fn delta_negative(&self) -> Style {
        self.bar_full()
    }
    pub fn filter_badge(&self) -> Style {
        self.selected_row_focused()
    }
    pub fn hint_key(&self) -> Style {
        self.key_hint()
    }
    pub fn hint_desc(&self) -> Style {
        self.muted_text()
    }
    pub fn chart_bar(&self) -> Style {
        self.bar_full()
    }
    pub fn chart_peak(&self) -> Style {
        self.title()
    }
    pub fn border_focused(&self) -> Style {
        self.selected_row()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_capabilities_choose_native_colors() {
        assert_eq!(Depth::detect("xterm", ""), Depth::Ansi);
        assert_eq!(Depth::detect("tmux-256color", ""), Depth::Indexed);
        assert_eq!(Depth::detect("xterm-direct", ""), Depth::Rgb);
        assert_eq!(Depth::detect("xterm-256color", "truecolor"), Depth::Rgb);
    }
    #[test]
    fn monochrome_distinguishes_series_and_activity_without_color() {
        let theme = Theme {
            monochrome: true,
            ..Theme::default()
        };
        assert_ne!(theme.series_mark(0), theme.series_mark(1));
        assert_eq!(theme.heat_marker(0, 0), "·");
        assert_eq!(theme.heat_marker(1, u64::MAX), "▁");
        assert_eq!(theme.heat_marker(100, 100), "█");
    }

    #[test]
    fn semantic_styles_keep_contrast_and_heat_levels() {
        for depth in [Depth::Ansi, Depth::Indexed, Depth::Rgb] {
            for light in [true, false] {
                let theme = Theme {
                    colors: Palette::new(depth, light),
                    monochrome: false,
                };
                assert_ne!(theme.tab_active(), theme.tab_inactive());
                assert_ne!(theme.selected_row_focused(), theme.selected_row_unfocused());
                assert_ne!(
                    theme.selected_row_focused().bg,
                    theme.selected_row_focused().fg
                );
                assert_ne!(theme.delta_positive(), theme.delta_negative());
                assert_ne!(theme.border(), theme.border_focused());
                assert_ne!(theme.hint_key(), theme.hint_desc());
                assert_ne!(theme.chart_bar(), theme.chart_peak());
                assert_ne!(theme.filter_badge().bg, theme.surface().bg);
                assert_eq!(theme.series(0).fg, theme.tab_active().bg);
                assert_ne!(theme.tab_active().fg, theme.tab_active().bg);
                assert_eq!(theme.column_header().bg, theme.band().bg);
                assert_eq!(theme.selection(true), theme.selected_row_focused());
                let heat = |value, peak| theme.heat(value, peak).bg;
                assert_ne!(heat(0, 0), heat(1, u64::MAX));
                assert_eq!(heat(1, 1), heat(u64::MAX, u64::MAX));
                let levels = [0, 1, 9, 25, 49, 100].map(|v| heat(v, 100));
                for pair in levels.windows(2) {
                    assert_ne!(pair[0], pair[1]);
                }
            }
        }
    }
}
