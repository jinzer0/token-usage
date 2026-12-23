use super::app::ViewTab;
use ratatui::style::{Color, Modifier, Style};

#[derive(Debug, Clone)]
pub struct Theme {
    tab: ViewTab,
    extended: bool,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            tab: ViewTab::Sessions,
            extended: false,
        }
    }
}

impl Theme {
    pub fn for_tab(tab: ViewTab) -> Self {
        let extended = std::env::var("TERM")
            .is_ok_and(|s| s.contains("256color") || s.contains("direct"))
            || std::env::var("COLORTERM")
                .is_ok_and(|s| matches!(s.as_str(), "truecolor" | "24bit"));
        Self { tab, extended }
    }

    fn color(&self, index: u8, fallback: Color) -> Color {
        if self.extended {
            Color::Indexed(index)
        } else {
            fallback
        }
    }

    fn accent(&self) -> Color {
        match self.tab {
            ViewTab::Sessions => self.color(79, Color::Cyan),
            ViewTab::Dates => self.color(209, Color::LightRed),
            ViewTab::Models => self.color(111, Color::LightBlue),
        }
    }

    pub fn surface(&self) -> Style {
        self.primary_text().bg(self.color(233, Color::Reset))
    }

    pub fn band(&self) -> Style {
        self.header().bg(self.color(235, Color::Reset))
    }

    pub fn series(&self, index: usize) -> Style {
        let teal = self.color(79, Color::Cyan);
        let blue = self.color(111, Color::LightBlue);
        let violet = self.color(141, Color::LightMagenta);
        let orange = self.color(215, Color::LightYellow);
        let palette = match self.tab {
            ViewTab::Sessions => [teal, blue, orange, violet],
            ViewTab::Dates => [self.accent(), teal, blue, violet],
            ViewTab::Models => [blue, teal, violet, orange],
        };
        Style::default().fg(palette[index % palette.len()])
    }

    pub fn header(&self) -> Style {
        Style::default().fg(self.color(252, Color::Gray))
    }
    pub fn title(&self) -> Style {
        self.primary_text().add_modifier(Modifier::BOLD)
    }
    pub fn primary_text(&self) -> Style {
        Style::default().fg(self.color(255, Color::White))
    }
    pub fn muted_text(&self) -> Style {
        Style::default().fg(self.color(248, Color::Gray))
    }
    pub fn number(&self) -> Style {
        self.title()
    }
    pub fn percentage(&self) -> Style {
        self.header()
    }
    pub fn reasoning(&self) -> Style {
        self.bar_full()
    }
    pub fn border(&self) -> Style {
        Style::default().fg(self.color(240, Color::DarkGray))
    }
    pub fn selected_row(&self) -> Style {
        self.bar_full().add_modifier(Modifier::BOLD)
    }
    pub fn model_name(&self) -> Style {
        self.selected_row()
    }
    pub fn key_hint(&self) -> Style {
        self.selected_row()
    }
    pub fn warning(&self) -> Style {
        Style::default().fg(Color::Yellow)
    }
    pub fn error(&self) -> Style {
        Style::default()
            .fg(self.color(203, Color::Red))
            .add_modifier(Modifier::BOLD)
    }
    pub fn client_codex(&self) -> Style {
        Style::default().fg(self.color(111, Color::LightBlue))
    }
    pub fn client_gjc(&self) -> Style {
        Style::default().fg(self.color(141, Color::LightMagenta))
    }
    pub fn client_opencode(&self) -> Style {
        Style::default().fg(self.color(79, Color::Green))
    }
    pub fn client_claude(&self) -> Style {
        Style::default().fg(self.color(209, Color::LightRed))
    }
    pub fn bar_full(&self) -> Style {
        Style::default().fg(self.accent())
    }
    pub fn tab_active(&self) -> Style {
        Style::default()
            .fg(Color::Black)
            .bg(self.accent())
            .add_modifier(Modifier::BOLD)
    }
    pub fn tab_claude_active(&self) -> Style {
        self.tab_active().bg(self.color(209, Color::LightRed))
    }
    pub fn subtab_active(&self) -> Style {
        self.client_claude()
            .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
    }
    pub fn tab_inactive(&self) -> Style {
        self.muted_text()
    }
    pub fn selected_row_focused(&self) -> Style {
        if !self.extended {
            return self.tab_active();
        }
        let shade = match self.tab {
            ViewTab::Sessions => 23,
            ViewTab::Dates => 52,
            ViewTab::Models => 17,
        };
        self.selected_row().bg(Color::Indexed(shade))
    }
    pub fn selected_row_unfocused(&self) -> Style {
        self.selected_row()
    }
    pub fn delta_positive(&self) -> Style {
        Style::default().fg(self.color(215, Color::Yellow))
    }
    pub fn delta_negative(&self) -> Style {
        Style::default().fg(self.color(79, Color::Green))
    }
    pub fn filter_badge(&self) -> Style {
        self.tab_active()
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
    fn semantic_styles_are_distinct_and_ansi_safe() {
        for extended in [false, true] {
            for tab in [ViewTab::Sessions, ViewTab::Dates, ViewTab::Models] {
                let theme = Theme { tab, extended };
                assert_ne!(theme.tab_active(), theme.tab_inactive());
                assert_ne!(theme.selected_row_focused(), theme.selected_row_unfocused());
                assert_ne!(theme.delta_positive(), theme.delta_negative());
                assert_ne!(theme.border(), theme.border_focused());
                assert_ne!(theme.hint_key(), theme.hint_desc());
                assert_ne!(theme.chart_bar(), theme.chart_peak());
                assert_ne!(theme.filter_badge().bg, theme.surface().bg);
                assert_eq!(theme.series(0).fg, Some(theme.accent()));
            }
        }
    }
}
