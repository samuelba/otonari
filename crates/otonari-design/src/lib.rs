//! Otonari's design language: rooms are windows at night, and a room that plays has its light on.
//! Lapis is for what can be pressed. Lamplight is only for what is playing.

use std::fmt::Write as _;

mod color;

pub use color::Rgb;

/// Spacing steps on the 4 px grid.
pub mod space {
    pub const XS: f32 = 4.0;
    pub const S: f32 = 8.0;
    pub const M: f32 = 12.0;
    pub const L: f32 = 16.0;
    pub const XL: f32 = 24.0;
    pub const XXL: f32 = 40.0;
}

/// Corner radii.
pub mod radius {
    pub const CONTROL: f32 = 8.0;
    pub const CARD: f32 = 14.0;
    pub const FLOATING: f32 = 20.0;
    pub const PILL: f32 = 999.0;
}

/// Window widths where the layout changes.
pub mod breakpoint {
    /// Below: bottom tabs and a mini player.
    pub const TABLET: f32 = 720.0;
    /// From here: sidebar with labels and the rooms panel.
    pub const DESKTOP: f32 = 1100.0;
}

/// The smallest side of anything a finger has to hit.
pub const TOUCH_TARGET: f32 = 44.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Scheme {
    #[default]
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    pub background: Rgb,
    /// Raised surfaces, from the lowest (cards) to the highest (pressed controls).
    pub surface: [Rgb; 3],
    pub border: Rgb,
    pub text: Rgb,
    pub muted: Rgb,
    /// Ruri, lapis. Fills the main action.
    pub accent: Rgb,
    pub on_accent: Rgb,
    /// The accent where it is text or an icon on a surface.
    pub accent_text: Rgb,
    /// Lamplight. Fills a room that plays.
    pub lamp: Rgb,
    pub on_lamp: Rgb,
    /// Lamplight where it is text or an icon on a surface.
    pub lamp_text: Rgb,
    pub danger: Rgb,
}

impl Palette {
    pub const DARK: Self = Self {
        background: Rgb(0x14, 0x16, 0x1d),
        surface: [
            Rgb(0x1b, 0x1e, 0x27),
            Rgb(0x24, 0x28, 0x34),
            Rgb(0x2e, 0x33, 0x42),
        ],
        border: Rgb(0x31, 0x36, 0x44),
        text: Rgb(0xe8, 0xea, 0xf1),
        muted: Rgb(0xa2, 0xa9, 0xb8),
        accent: Rgb(0x4c, 0x67, 0xe8),
        on_accent: Rgb(0xff, 0xff, 0xff),
        accent_text: Rgb(0x9d, 0xae, 0xff),
        lamp: Rgb(0xff, 0xc2, 0x7a),
        on_lamp: Rgb(0x2b, 0x1b, 0x08),
        lamp_text: Rgb(0xff, 0xc2, 0x7a),
        danger: Rgb(0xff, 0x8a, 0x8a),
    };

    pub const LIGHT: Self = Self {
        background: Rgb(0xf5, 0xf1, 0xe9),
        surface: [
            Rgb(0xfd, 0xfb, 0xf7),
            Rgb(0xee, 0xe8, 0xdd),
            Rgb(0xe4, 0xdc, 0xcf),
        ],
        border: Rgb(0xd9, 0xd0, 0xc1),
        text: Rgb(0x1e, 0x1f, 0x26),
        muted: Rgb(0x5b, 0x59, 0x58),
        accent: Rgb(0x4c, 0x67, 0xe8),
        on_accent: Rgb(0xff, 0xff, 0xff),
        accent_text: Rgb(0x34, 0x49, 0xb8),
        lamp: Rgb(0xff, 0xc2, 0x7a),
        on_lamp: Rgb(0x2b, 0x1b, 0x08),
        lamp_text: Rgb(0x7a, 0x47, 0x08),
        danger: Rgb(0xa8, 0x26, 0x26),
    };

    pub const fn of(scheme: Scheme) -> Self {
        match scheme {
            Scheme::Dark => Self::DARK,
            Scheme::Light => Self::LIGHT,
        }
    }

    fn named(&self) -> [(&'static str, Rgb); 14] {
        [
            ("background", self.background),
            ("surface-1", self.surface[0]),
            ("surface-2", self.surface[1]),
            ("surface-3", self.surface[2]),
            ("border", self.border),
            ("text", self.text),
            ("muted", self.muted),
            ("accent", self.accent),
            ("on-accent", self.on_accent),
            ("accent-text", self.accent_text),
            ("lamp", self.lamp),
            ("on-lamp", self.on_lamp),
            ("lamp-text", self.lamp_text),
            ("danger", self.danger),
        ]
    }

    fn css(&self, scheme: &str) -> String {
        self.named().iter().fold(
            format!("color-scheme: {scheme};"),
            |mut css, (name, color)| {
                let _ = write!(css, " --{name}: {color};");
                css
            },
        )
    }
}

/// The tokens as CSS variables. The system decides between dark and light unless
/// `<html data-theme>` says `dark` or `light`.
pub fn css() -> String {
    let (dark, light) = (Palette::DARK.css("dark"), Palette::LIGHT.css("light"));
    let sizes = [
        ("space-xs", space::XS),
        ("space-s", space::S),
        ("space-m", space::M),
        ("space-l", space::L),
        ("space-xl", space::XL),
        ("space-xxl", space::XXL),
        ("radius-control", radius::CONTROL),
        ("radius-card", radius::CARD),
        ("radius-floating", radius::FLOATING),
        ("radius-pill", radius::PILL),
        ("touch-target", TOUCH_TARGET),
    ]
    .iter()
    .fold(String::new(), |mut css, (name, size)| {
        let _ = write!(css, " --{name}: {size}px;");
        css
    });
    format!(
        ":root {{ {dark}{sizes} }}\n\
         @media (prefers-color-scheme: light) {{ :root:not([data-theme=\"dark\"]) {{ {light} }} }}\n\
         :root[data-theme=\"light\"] {{ {light} }}\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WCAG AA for normal text.
    const READABLE: f64 = 4.5;

    #[test]
    fn everything_is_readable_in_both_schemes() {
        for scheme in [Scheme::Dark, Scheme::Light] {
            let p = Palette::of(scheme);
            for ground in [p.background, p.surface[0], p.surface[1]] {
                for (name, ink) in [
                    ("text", p.text),
                    ("muted", p.muted),
                    ("accent_text", p.accent_text),
                    ("lamp_text", p.lamp_text),
                    ("danger", p.danger),
                ] {
                    let contrast = ink.contrast(ground);
                    assert!(
                        contrast >= READABLE,
                        "{scheme:?} {name} on {ground}: {contrast:.2}"
                    );
                }
            }
            assert!(p.on_accent.contrast(p.accent) >= READABLE);
            assert!(p.on_lamp.contrast(p.lamp) >= READABLE);
        }
    }

    #[test]
    fn css_has_every_token_for_both_schemes() {
        let css = css();
        for (name, color) in Palette::DARK.named() {
            assert!(css.contains(&format!("--{name}: {color};")), "{name}");
        }
        assert_eq!(css.matches("--background: #f5f1e9;").count(), 2);
        assert!(css.contains("--space-xl: 24px;"));
        assert_eq!(css.matches('{').count(), css.matches('}').count());
    }
}
