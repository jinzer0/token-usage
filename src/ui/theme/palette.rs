//! Terminal capabilities are mapped to colors here, never in individual views.
use ratatui::style::Color::{self, *};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Depth {
    Ansi,
    Indexed,
    Rgb,
}

impl Depth {
    pub(super) fn detect(term: &str, colorterm: &str) -> Self {
        if matches!(colorterm, "truecolor" | "24bit") || term.contains("direct") {
            Self::Rgb
        } else if term.contains("256color") {
            Self::Indexed
        } else {
            Self::Ansi
        }
    }

    fn pick(self, rgb: u32, indexed: u8, ansi: Color) -> Color {
        match self {
            Self::Rgb => Rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8),
            Self::Indexed => Indexed(indexed),
            Self::Ansi => ansi,
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct Palette {
    pub canvas: Color,
    pub panel: Color,
    pub on_mint: Color,
    pub selection: Color,
    pub text: Color,
    pub secondary: Color,
    pub muted: Color,
    pub rule: Color,
    pub mint: Color,
    pub warning: Color,
    pub error: Color,
    pub series: [Color; 4],
    pub heat: [Color; 6],
}

impl Palette {
    pub(super) fn new(depth: Depth, light: bool) -> Self {
        let shade = |rgb, index, fallback| depth.pick(rgb, index, fallback);
        if light {
            let mint = shade(0x00715e, 23, Cyan);
            let text = shade(0x1b3042, 235, Black);
            return Self {
                canvas: shade(0xf5f9fb, 255, Reset),
                panel: shade(0xe6edf2, 254, Reset),
                on_mint: shade(0xf5f9fb, 255, Black),
                selection: shade(0xd0e5e3, 158, Cyan),
                text,
                secondary: shade(0x354e64, 238, Black),
                muted: shade(0x506777, 240, DarkGray),
                rule: shade(0xbacbd5, 250, Gray),
                mint,
                warning: shade(0x965200, 130, Yellow),
                error: shade(0xb52540, 124, Red),
                series: [
                    mint,
                    shade(0x246aa0, 25, Blue),
                    shade(0x7850a0, 97, Magenta),
                    shade(0xa85619, 130, Yellow),
                ],
                heat: [
                    shade(0xe1e6f5, 254, Reset),
                    shade(0xc4d1f5, 153, Gray),
                    shade(0x9db0ef, 147, LightCyan),
                    shade(0x8199e7, 111, Cyan),
                    shade(0x506cca, 61, LightBlue),
                    shade(0x3555c9, 25, Blue),
                ],
            };
        }
        let mint = shade(0x69e4bd, 79, Cyan);
        let text = shade(0xe2ebf1, 255, Reset);
        Self {
            canvas: shade(0x10171e, 233, Reset),
            panel: shade(0x1c242d, 235, Reset),
            on_mint: shade(0x10171e, 233, Black),
            selection: shade(0x1d3636, 23, Cyan),
            text,
            secondary: shade(0xc4cfdd, 252, Gray),
            muted: shade(0x9aacbf, 248, Gray),
            rule: shade(0x36414b, 239, DarkGray),
            mint,
            warning: shade(0xffc477, 222, Yellow),
            error: shade(0xff8493, 210, Red),
            series: [
                mint,
                shade(0x84bdf4, 110, LightBlue),
                shade(0xc59afa, 183, LightMagenta),
                shade(0xf0bf77, 222, LightYellow),
            ],
            heat: [
                shade(0x2a3043, 235, Reset),
                shade(0x374471, 24, DarkGray),
                shade(0x465990, 25, Blue),
                shade(0x586da4, 61, LightBlue),
                shade(0x748cd0, 68, Cyan),
                shade(0x97b1ff, 111, LightCyan),
            ],
        }
    }
}
