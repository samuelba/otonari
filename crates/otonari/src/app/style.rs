//! Otonari's design tokens as iced colors and styles.

use iced::widget::{button, container, scrollable, slider, text_input, toggler};
use iced::{Background, Border, Color, Gradient, Shadow, Theme, Vector, gradient};
use otonari_design::{Palette, Rgb, Scheme, radius};

/// The colors of one scheme.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub scheme: Scheme,
    pub background: Color,
    pub surface: [Color; 3],
    pub border: Color,
    pub text: Color,
    pub muted: Color,
    pub accent: Color,
    pub on_accent: Color,
    pub accent_text: Color,
    pub lamp: Color,
    pub on_lamp: Color,
    pub lamp_text: Color,
    pub danger: Color,
}

fn color(Rgb(r, g, b): Rgb) -> Color {
    Color::from_rgb8(r, g, b)
}

/// `a` moved `amount` of the way towards `b`.
pub fn mix(a: Color, b: Color, amount: f32) -> Color {
    Color {
        r: a.r + (b.r - a.r) * amount,
        g: a.g + (b.g - a.g) * amount,
        b: a.b + (b.b - a.b) * amount,
        a: a.a + (b.a - a.a) * amount,
    }
}

const fn rounded(radius: f32) -> Border {
    Border {
        color: Color::TRANSPARENT,
        width: 0.0,
        radius: iced::border::Radius {
            top_left: radius,
            top_right: radius,
            bottom_right: radius,
            bottom_left: radius,
        },
    }
}

impl Look {
    pub fn of(scheme: Scheme) -> Self {
        let palette = Palette::of(scheme);
        Self {
            scheme,
            background: color(palette.background),
            surface: palette.surface.map(color),
            border: color(palette.border),
            text: color(palette.text),
            muted: color(palette.muted),
            accent: color(palette.accent),
            on_accent: color(palette.on_accent),
            accent_text: color(palette.accent_text),
            lamp: color(palette.lamp),
            on_lamp: color(palette.on_lamp),
            lamp_text: color(palette.lamp_text),
            danger: color(palette.danger),
        }
    }

    pub fn theme(self) -> Theme {
        Theme::custom(
            "Otonari",
            iced::theme::Palette {
                background: self.background,
                text: self.text,
                primary: self.accent,
                success: self.lamp,
                warning: self.lamp,
                danger: self.danger,
            },
        )
    }

    pub fn card(self) -> container::Style {
        container::Style {
            text_color: Some(self.text),
            background: Some(Background::Color(self.surface[0])),
            border: Border {
                color: self.border,
                width: 1.0,
                ..rounded(radius::CARD)
            },
            ..container::Style::default()
        }
    }

    /// A room, seen from outside at night. Lamplight falls out while it plays.
    pub fn window(self, lit: bool, chosen: bool) -> container::Style {
        let card = self.card();
        let edge = match (chosen, lit) {
            (true, _) => (self.accent_text, 2.0),
            (false, true) => (mix(self.surface[0], self.lamp, 0.55), 1.0),
            (false, false) => (self.border, 1.0),
        };
        let border = Border {
            color: edge.0,
            width: edge.1,
            ..card.border
        };
        if !lit {
            return container::Style { border, ..card };
        }
        let glow = gradient::Linear::new(iced::Degrees(160.0))
            .add_stop(0.0, mix(self.surface[0], self.lamp, 0.34))
            .add_stop(0.75, mix(self.surface[0], self.lamp, 0.06));
        container::Style {
            background: Some(Background::Gradient(Gradient::Linear(glow))),
            border,
            shadow: Shadow {
                color: self.lamp.scale_alpha(0.22),
                offset: Vector::ZERO,
                blur_radius: 22.0,
            },
            ..card
        }
    }

    /// Behind the big cover: its color, fading into the night.
    pub fn backdrop(self, tint: Option<Color>) -> container::Style {
        let tint = tint.unwrap_or(self.surface[2]);
        let top = mix(self.background, tint, 0.45);
        let fade = gradient::Linear::new(iced::Degrees(180.0))
            .add_stop(0.0, top)
            .add_stop(0.8, self.background);
        container::Style {
            text_color: Some(self.text),
            background: Some(Background::Gradient(Gradient::Linear(fade))),
            ..container::Style::default()
        }
    }

    pub fn floating(self) -> container::Style {
        container::Style {
            background: Some(Background::Color(self.surface[2])),
            border: rounded(radius::CONTROL),
            shadow: Shadow {
                color: Color::BLACK.scale_alpha(0.3),
                offset: Vector::new(0.0, 6.0),
                blur_radius: 20.0,
            },
            ..self.card()
        }
    }

    pub fn plain(self, background: Color) -> container::Style {
        container::Style {
            text_color: Some(self.text),
            background: Some(Background::Color(background)),
            ..container::Style::default()
        }
    }

    /// Bare until the pointer is on it.
    pub fn ghost(self, status: button::Status, chosen: bool, radius: f32) -> button::Style {
        let background = match (chosen, status) {
            (_, button::Status::Pressed) => Some(self.surface[2]),
            (true, _) | (_, button::Status::Hovered) => Some(self.surface[1]),
            _ => None,
        };
        button::Style {
            background: background.map(Background::Color),
            text_color: match status {
                button::Status::Disabled => self.muted.scale_alpha(0.5),
                _ => self.text,
            },
            border: rounded(radius),
            ..button::Style::default()
        }
    }

    pub fn filled(status: button::Status, color: Color, ink: Color) -> button::Style {
        let background = match status {
            button::Status::Hovered => mix(color, Color::WHITE, 0.12),
            button::Status::Pressed => mix(color, Color::BLACK, 0.12),
            button::Status::Disabled => color.scale_alpha(0.4),
            button::Status::Active => color,
        };
        button::Style {
            background: Some(Background::Color(background)),
            text_color: ink,
            border: rounded(radius::PILL),
            ..button::Style::default()
        }
    }

    pub fn outlined(self, status: button::Status, chosen: bool) -> button::Style {
        let ground = if chosen {
            self.accent
        } else {
            match status {
                button::Status::Hovered | button::Status::Pressed => self.surface[2],
                _ => self.surface[1],
            }
        };
        button::Style {
            background: Some(Background::Color(ground)),
            text_color: if chosen { self.on_accent } else { self.text },
            border: rounded(radius::PILL),
            ..button::Style::default()
        }
    }

    pub fn slider(self, status: slider::Status, color: Color) -> slider::Style {
        slider::Style {
            rail: slider::Rail {
                backgrounds: (Background::Color(color), Background::Color(self.surface[2])),
                width: 4.0,
                border: rounded(radius::PILL),
            },
            handle: slider::Handle {
                shape: slider::HandleShape::Circle {
                    radius: match status {
                        slider::Status::Active => 5.0,
                        _ => 7.0,
                    },
                },
                background: Background::Color(match status {
                    slider::Status::Active => color,
                    _ => self.text,
                }),
                border_width: 0.0,
                border_color: Color::TRANSPARENT,
            },
        }
    }

    pub fn input(self, status: text_input::Status) -> text_input::Style {
        let focused = matches!(status, text_input::Status::Focused { .. });
        text_input::Style {
            background: Background::Color(self.surface[1]),
            border: Border {
                color: if focused {
                    self.accent_text
                } else {
                    self.border
                },
                width: 1.0,
                ..rounded(radius::CONTROL)
            },
            icon: self.muted,
            placeholder: self.muted,
            value: self.text,
            selection: self.accent.scale_alpha(0.4),
        }
    }

    pub fn toggle(self, is_on: bool) -> toggler::Style {
        toggler::Style {
            background: Background::Color(if is_on { self.accent } else { self.surface[2] }),
            background_border_width: 0.0,
            background_border_color: Color::TRANSPARENT,
            foreground: Background::Color(if is_on { self.on_accent } else { self.muted }),
            foreground_border_width: 0.0,
            foreground_border_color: Color::TRANSPARENT,
            text_color: Some(self.text),
            border_radius: None,
            padding_ratio: 0.15,
        }
    }

    pub fn scroll(self, theme: &Theme, status: scrollable::Status) -> scrollable::Style {
        let default = scrollable::default(theme, status);
        let rail = scrollable::Rail {
            background: None,
            border: rounded(radius::PILL),
            scroller: scrollable::Scroller {
                background: Background::Color(match status {
                    scrollable::Status::Active { .. } => self.surface[2],
                    _ => mix(self.surface[2], self.muted, 0.4),
                }),
                border: rounded(radius::PILL),
            },
        };
        scrollable::Style {
            container: container::Style::default(),
            vertical_rail: rail,
            horizontal_rail: rail,
            ..default
        }
    }
}
