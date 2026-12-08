//! Colours: the user's generated fzf theme when there is one, Catppuccin Mocha otherwise.

use crate::util::{home, sha256_hex};
use ratatui::style::Color;
use std::collections::HashMap;

#[derive(Clone, Debug)]
pub struct Theme {
    pub fg: Color,
    pub bg: Option<Color>,
    /// Background of the highlighted row.
    pub current: Color,
    pub accent: Color,
    pub marker: Color,
    pub hl: Color,
    pub border: Color,
    pub label: Color,
    pub prompt: Color,
    pub pointer: Color,
    pub dim: Color,
    /// Field labels: halfway between the text and the dim colour.
    pub muted: Color,
    /// Titles of shortcut groups: the accent toned down towards the dim colour.
    pub subtle: Color,
    pub installed: Color,
    pub warning: Color,
    palette: HashMap<String, String>,
}

pub fn hex_color(value: &str) -> Option<Color> {
    let value = value.strip_prefix('#')?;
    if value.len() != 6 {
        return None;
    }
    let channel = |at: usize| u8::from_str_radix(&value[at..at + 2], 16).ok();
    Some(Color::Rgb(channel(0)?, channel(2)?, channel(4)?))
}

/// `--color=name:#rrggbb` lines of a generated theme file. Never sourced or evaluated.
pub fn parse(content: &str) -> HashMap<String, String> {
    let mut palette = HashMap::new();
    for line in content.lines() {
        let line = line.strip_suffix('"').unwrap_or(line);
        let Some((name, value)) = line.strip_prefix("--color=").and_then(|rest| rest.split_once(':')) else { continue };
        if !name.is_empty() && name.chars().all(|c| c.is_ascii_lowercase() || "+_-".contains(c)) && hex_color(value).is_some() {
            palette.insert(name.to_string(), value.to_string());
        }
    }
    palette
}

impl Theme {
    pub fn load() -> Self {
        let content = std::fs::read_to_string(home().join(".config/fzf/themes/noctalia.sh")).unwrap_or_default();
        Self::from_palette(parse(&content))
    }

    pub fn from_palette(palette: HashMap<String, String>) -> Self {
        let get = |name: &str, fallback: &str| palette.get(name).and_then(|v| hex_color(v)).unwrap_or_else(|| hex_color(fallback).unwrap());
        let (fg, accent, dim) = (get("fg", "#cdd6f4"), get("info", "#cba6f7"), hex_color("#7f849c").unwrap());
        Theme {
            fg,
            bg: palette.get("bg").and_then(|v| hex_color(v)),
            current: get("bg+", "#313244"),
            accent,
            marker: get("marker", "#a6e3a1"),
            hl: get("hl", "#f38ba8"),
            border: get("border", "#585b70"),
            label: get("label", "#cdd6f4"),
            prompt: get("prompt", "#cba6f7"),
            pointer: get("pointer", "#f5e0dc"),
            dim,
            muted: blend(fg, dim, 0.5),
            subtle: blend(accent, dim, 0.45),
            installed: hex_color("#a6e3a1").unwrap(),
            warning: hex_color("#f9e2af").unwrap(),
            palette,
        }
    }

    /// One colour per source, stable across runs, including repositories never seen before.
    pub fn source(&self, source: &str, aur: bool) -> Color {
        let source = source.to_lowercase();
        if source.is_empty() || source == "local" || source == "local/unknown" {
            return self.fg;
        }
        if aur || source == "aur" {
            return hex_color("#f9e2af").unwrap();
        }
        if source.starts_with("cachyos") {
            return self.accent;
        }
        if ["core", "extra", "multilib"].contains(&source.split('-').next().unwrap_or("")) {
            return self.palette.get("marker").and_then(|v| hex_color(v)).unwrap_or_else(|| hex_color("#a6e3a1").unwrap());
        }
        let digest = sha256_hex(source.as_bytes());
        let hue = u32::from_str_radix(&digest[..8], 16).unwrap_or(0) as f64 / 2f64.powi(32);
        let (r, g, b) = hls_to_rgb(hue, 0.74, 0.72);
        Color::Rgb((r * 255.0).round() as u8, (g * 255.0).round() as u8, (b * 255.0).round() as u8)
    }
}

/// `a` moved towards `b` by `t` (0: `a`, 1: `b`); colours other than RGB stay as they are.
pub fn blend(a: Color, b: Color, t: f64) -> Color {
    match (a, b) {
        (Color::Rgb(r1, g1, b1), Color::Rgb(r2, g2, b2)) => {
            let mix = |x: u8, y: u8| (x as f64 + (y as f64 - x as f64) * t).round() as u8;
            Color::Rgb(mix(r1, r2), mix(g1, g2), mix(b1, b2))
        }
        _ => a,
    }
}

/// Python's `colorsys.hls_to_rgb`, so repository colours match the Python version.
fn hls_to_rgb(h: f64, l: f64, s: f64) -> (f64, f64, f64) {
    let m2 = if l <= 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let m1 = 2.0 * l - m2;
    let v = |hue: f64| {
        let hue = hue.rem_euclid(1.0);
        if hue < 1.0 / 6.0 {
            m1 + (m2 - m1) * hue * 6.0
        } else if hue < 0.5 {
            m2
        } else if hue < 2.0 / 3.0 {
            m1 + (m2 - m1) * (2.0 / 3.0 - hue) * 6.0
        } else {
            m1
        }
    };
    (v(h + 1.0 / 3.0), v(h), v(h - 1.0 / 3.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_colour_declarations_are_read() {
        let palette = parse("fzf_theme_opts=\"\\\n--color=bg+:#313244\n--color=fg:#cdd6f4\"\n--color=x:red\n$(rm -rf /)\n--color=Bad:#000000\n");
        assert_eq!(palette.len(), 2);
        assert_eq!(Theme::from_palette(palette).current, Color::Rgb(0x31, 0x32, 0x44));
    }

    #[test]
    fn derived_colours_sit_between_their_sources() {
        let theme = Theme::from_palette(HashMap::new());
        // Catppuccin Mocha: halfway between Text and Overlay1 is Subtext0.
        assert_eq!(theme.muted, Color::Rgb(0xa6, 0xad, 0xc8));
        assert_eq!(blend(Color::Rgb(0, 100, 200), Color::Rgb(100, 0, 200), 0.25), Color::Rgb(25, 75, 200));
        assert_eq!(blend(Color::Reset, Color::Rgb(1, 2, 3), 0.5), Color::Reset);
        assert!(![theme.accent, theme.dim].contains(&theme.subtle));
    }

    #[test]
    fn sources_have_fixed_or_stable_colours() {
        let theme = Theme::from_palette(HashMap::new());
        assert_eq!(theme.source("aur", false), Color::Rgb(0xf9, 0xe2, 0xaf));
        assert_eq!(theme.source("extra-testing", false), theme.source("core", false));
        assert_eq!(theme.source("local", false), theme.fg);
        assert_eq!(theme.source("chaotic-aur", false), theme.source("chaotic-aur", false));
        // Same value as Python's colorsys for the same hue.
        let (r, g, b) = hls_to_rgb(0.25, 0.74, 0.72);
        assert_eq!(((r * 255.0).round() as u8, (g * 255.0).round() as u8, (b * 255.0).round() as u8), (189, 236, 141));
    }
}
