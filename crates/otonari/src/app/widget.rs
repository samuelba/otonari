//! The controls everything is built from.

use std::time::Duration;

use std::borrow::Cow;

use iced::font::Weight;
use iced::mouse::Interaction;
use iced::widget::text::{IntoFragment, Wrapping};
use iced::widget::{
    Column, Row, button, canvas, column, container, image, mouse_area, row, scrollable, slider,
    space, stack, svg, text, toggler, tooltip,
};
use iced::{Alignment, Color, ContentFit, Element, Font, Length};
use otonari_design::{radius, space as gap};

use super::icon::Icon;
use super::playing::{Bars, Ring};
use super::style::Look;

pub const CONTROL: f32 = 36.0;
const GLYPH: f32 = 18.0;
const PLAY_GLYPH: f32 = 20.0;
/// How far the ring of a room reaches beyond its play button.
const AROUND: f32 = 4.0;
const MARK: f32 = 14.0;

pub const REGULAR: Font = Font::with_name("Noto Sans");
pub const SEMIBOLD: Font = Font {
    weight: Weight::Semibold,
    ..REGULAR
};
pub const BOLD: Font = Font {
    weight: Weight::Bold,
    ..REGULAR
};
/// A weight that no installed font has shows as empty boxes, so all of them come with Otonari.
pub const FONTS: [&[u8]; 3] = [
    include_bytes!("../../../../assets/fonts/NotoSans-Regular.ttf"),
    include_bytes!("../../../../assets/fonts/NotoSans-SemiBold.ttf"),
    include_bytes!("../../../../assets/fonts/NotoSans-Bold.ttf"),
];

/// The settings of a window that uses them.
pub fn settings() -> iced::Settings {
    iced::Settings {
        default_font: REGULAR,
        fonts: FONTS.map(Cow::Borrowed).to_vec(),
        antialiasing: true,
        ..iced::Settings::default()
    }
}

pub fn glyph<'a, M: 'a>(icon: Icon, size: f32, color: Color) -> Element<'a, M> {
    svg(icon.handle())
        .width(size)
        .height(size)
        .style(move |_, _| svg::Style { color: Some(color) })
        .into()
}

pub fn switch<'a, M: 'a>(
    label: &'a str,
    is_on: bool,
    look: Look,
    turn: impl Fn(bool) -> M + 'a,
) -> Element<'a, M> {
    toggler(is_on)
        .label(label)
        .text_size(14)
        .size(20)
        .spacing(gap::S)
        .on_toggle(turn)
        .style(move |_, status| {
            let is_on = matches!(
                status,
                toggler::Status::Active { is_toggled: true }
                    | toggler::Status::Hovered { is_toggled: true }
            );
            look.toggle(is_on)
        })
        .into()
}

/// One line of text. What does not fit is cut off.
pub fn line<'a, M: 'a>(words: impl IntoFragment<'a>, size: f32, color: Color) -> Element<'a, M> {
    styled_line(words, size, color, REGULAR)
}

pub fn styled_line<'a, M: 'a>(
    words: impl IntoFragment<'a>,
    size: f32,
    color: Color,
    font: Font,
) -> Element<'a, M> {
    container(
        text(words)
            .size(size)
            .color(color)
            .font(font)
            .wrapping(Wrapping::None),
    )
    .clip(true)
    .into()
}

/// `words` with an ellipsis when they are longer than `width` can show at `size`.
pub fn shorten(words: &str, width: f32, size: f32) -> String {
    let wide = |letter: char| {
        if ('\u{2E80}'..='\u{FFEF}').contains(&letter) {
            1.0
        } else if "iljtfr.,'’!| ".contains(letter) {
            0.32
        } else if letter.is_uppercase() || "mwMW@".contains(letter) {
            0.72
        } else {
            0.56
        }
    };
    // The widths are averages, so some room is kept.
    let mut left = width * 0.93 / size;
    for (index, letter) in words.char_indices() {
        left -= wide(letter);
        if left < 0.0 {
            return format!("{}…", words[..index].trim_end());
        }
    }
    words.to_owned()
}

pub fn title<'a, M: 'a>(words: impl IntoFragment<'a>, look: Look) -> Element<'a, M> {
    text(words).size(28).font(BOLD).color(look.text).into()
}

pub fn heading<'a, M: 'a>(words: impl IntoFragment<'a>, look: Look) -> Element<'a, M> {
    text(words).size(18).font(SEMIBOLD).color(look.text).into()
}

pub fn note<'a, M: 'a>(words: impl IntoFragment<'a>, look: Look) -> Element<'a, M> {
    text(words).size(13).color(look.muted).into()
}

pub fn hint<'a, M: 'a>(
    content: impl Into<Element<'a, M>>,
    label: impl IntoFragment<'a>,
    look: Look,
) -> Element<'a, M> {
    let label = container(text(label).size(12))
        .padding([gap::XS, gap::S])
        .style(move |_| look.floating());
    tooltip(content, label, tooltip::Position::Top)
        .gap(gap::S)
        .delay(Duration::from_millis(400))
        .into()
}

pub fn icon_button<'a, M: Clone + 'a>(
    icon: Icon,
    label: impl IntoFragment<'a>,
    look: Look,
    color: Color,
    on_press: Option<M>,
) -> Element<'a, M> {
    let color = if on_press.is_some() {
        color
    } else {
        look.muted.scale_alpha(0.4)
    };
    let ghost = move |status| look.ghost(status, false, radius::PILL);
    round(icon, label, look, color, on_press, ghost)
}

/// An icon that is filled while what it stands for is on.
pub fn icon_switch<'a, M: Clone + 'a>(
    icon: Icon,
    label: impl IntoFragment<'a>,
    is_on: bool,
    look: Look,
    on_press: M,
) -> Element<'a, M> {
    if !is_on {
        return icon_button(icon, label, look, look.muted, Some(on_press));
    }
    let filled = move |status| Look::filled(status, look.accent, look.on_accent);
    round(icon, label, look, look.on_accent, Some(on_press), filled)
}

fn round<'a, M: Clone + 'a>(
    icon: Icon,
    label: impl IntoFragment<'a>,
    look: Look,
    color: Color,
    on_press: Option<M>,
    style: impl Fn(button::Status) -> button::Style + 'a,
) -> Element<'a, M> {
    let control = button(container(glyph(icon, GLYPH, color)).center(Length::Fill))
        .width(CONTROL)
        .height(CONTROL)
        .padding(0)
        .on_press_maybe(on_press)
        .style(move |_, status| style(status));
    hint(control, label, look)
}

/// The round button that starts and stops the music. Lamplight, because it is about playing.
pub fn play_button<'a, M: Clone + 'a>(
    playing: bool,
    side: f32,
    look: Look,
    on_press: Option<M>,
) -> Element<'a, M> {
    let icon = if playing {
        Icon::PauseFilled
    } else {
        Icon::PlayFilled
    };
    // Whole, even sizes keep the gap between the pause bars sharp.
    let size = ((side / 4.0).round() * 2.0).max(PLAY_GLYPH);
    let glyph = glyph(icon, size, look.on_lamp);
    let control = button(container(glyph).center(Length::Fill))
        .width(side)
        .height(side)
        .padding(0)
        .on_press_maybe(on_press)
        .style(move |_, status| Look::filled(status, look.lamp, look.on_lamp));
    hint(control, if playing { "Pause" } else { "Play" }, look)
}

/// The [`play_button`] of a room, inside a ring that shows how much of the track is over. As
/// large without a `share`, so that nothing jumps.
pub fn room_play_button<'a, M: Clone + 'a>(
    playing: bool,
    share: Option<f32>,
    side: f32,
    look: Look,
    on_press: Option<M>,
) -> Element<'a, M> {
    let whole = side + 2.0 * AROUND;
    let color = look.lamp_text;
    let ring = canvas(Ring { share, color }).width(whole).height(whole);
    let button = play_button(playing, side, look, on_press.clone());
    let both = stack![ring, container(button).center(whole)];
    let Some(press) = on_press else {
        return both.into();
    };
    // Otherwise the ring belongs to whatever is behind it.
    mouse_area(both)
        .interaction(Interaction::Pointer)
        .on_press(press)
        .into()
}

fn labelled<'a, M: 'a>(
    icon: Option<Icon>,
    label: impl IntoFragment<'a>,
    ink: Color,
) -> Element<'a, M> {
    let label = text(label).size(14).font(SEMIBOLD).wrapping(Wrapping::None);
    row![icon.map(|icon| glyph(icon, 16.0, ink)), label]
        .spacing(gap::S)
        .align_y(Alignment::Center)
        .height(Length::Fill)
        .into()
}

pub fn primary<'a, M: Clone + 'a>(
    icon: Option<Icon>,
    label: impl IntoFragment<'a>,
    look: Look,
    on_press: Option<M>,
) -> Element<'a, M> {
    button(labelled(icon, label, look.on_accent))
        .height(CONTROL)
        .padding([0.0, gap::L])
        .on_press_maybe(on_press)
        .style(move |_, status| Look::filled(status, look.accent, look.on_accent))
        .into()
}

pub fn secondary<'a, M: Clone + 'a>(
    icon: Option<Icon>,
    label: impl IntoFragment<'a>,
    look: Look,
    on_press: Option<M>,
) -> Element<'a, M> {
    button(labelled(icon, label, look.text))
        .height(CONTROL)
        .padding([0.0, gap::L])
        .on_press_maybe(on_press)
        .style(move |_, status| look.outlined(status, false))
        .into()
}

/// One of several choices.
pub fn pill<'a, M: Clone + 'a>(
    label: impl IntoFragment<'a>,
    chosen: bool,
    look: Look,
    on_press: M,
) -> Element<'a, M> {
    button(text(label).size(13).wrapping(Wrapping::None))
        .padding([6.0, gap::M])
        .on_press(on_press)
        .style(move |_, status| look.outlined(status, chosen))
        .into()
}

/// The mark of a room: a dark window with four panes, or bars while it plays.
pub fn window_mark<'a, M: 'a>(lit: bool, is_still: bool, look: Look) -> Element<'a, M> {
    if lit {
        let color = look.lamp_text;
        let bars = Bars { color, is_still };
        return canvas(bars).width(MARK).height(MARK).into();
    }
    let pane = move || {
        container(space().width(6).height(6)).style(move |_| {
            let mut style = look.plain(look.surface[2]);
            style.border.radius = 1.5.into();
            style
        })
    };
    let half = move || row![pane(), pane()].spacing(2);
    column![half(), half()].spacing(2).into()
}

pub fn level<'a, M: Clone + 'a>(
    value: f32,
    look: Look,
    color: Color,
    on_change: impl Fn(f32) -> M + 'a,
    on_release: M,
) -> Element<'a, M> {
    slider(0.0..=100.0, value, on_change)
        .step(1.0_f32)
        .on_release(on_release)
        .width(Length::Fill)
        .style(move |_, status| look.slider(status, color))
        .into()
}

/// A cover, or a placeholder of the same size.
pub fn cover<'a, M: 'a>(
    picture: Option<image::Handle>,
    side: f32,
    round: bool,
    look: Look,
) -> Element<'a, M> {
    let radius = if round {
        side / 2.0
    } else {
        (side / 12.0).clamp(4.0, radius::CARD)
    };
    match picture {
        Some(picture) => image(picture)
            .width(side)
            .height(side)
            .content_fit(ContentFit::Cover)
            .border_radius(radius)
            .into(),
        None => container(glyph(Icon::Music, side * 0.36, look.muted.scale_alpha(0.6)))
            .center(side)
            .style(move |_| {
                let mut style = look.plain(look.surface[1]);
                style.border.radius = radius.into();
                style
            })
            .into(),
    }
}

pub fn thin() -> scrollable::Direction {
    let bar = scrollable::Scrollbar::new();
    scrollable::Direction::Vertical(bar.width(5).scroller_width(5).margin(3))
}

pub fn scroll<'a, M: 'a>(content: impl Into<Element<'a, M>>, look: Look) -> Element<'a, M> {
    scrolling(content, look).into()
}

/// Like [`scroll`], for a list that is moved by its name.
pub fn scroll_named<'a, M: 'a>(
    name: &'static str,
    content: impl Into<Element<'a, M>>,
    look: Look,
) -> Element<'a, M> {
    scrolling(content, look).id(name).into()
}

fn scrolling<'a, M: 'a>(
    content: impl Into<Element<'a, M>>,
    look: Look,
) -> scrollable::Scrollable<'a, M> {
    scrollable(content)
        .direction(thin())
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |theme, status| look.scroll(theme, status))
}

/// Lays `items` out in as many columns of at least `min` as fit into `width`.
pub fn tiles<'a, M: 'a>(
    items: impl IntoIterator<Item = Element<'a, M>>,
    width: f32,
    min: f32,
) -> Element<'a, M> {
    let columns = columns(width, min);
    let mut rows = Column::new().spacing(gap::L);
    let mut items = items.into_iter().peekable();
    while items.peek().is_some() {
        let mut line = Row::new().spacing(gap::L);
        for _ in 0..columns {
            line = line.push(match items.next() {
                Some(item) => container(item).width(Length::FillPortion(1)),
                None => container(space()).width(Length::FillPortion(1)),
            });
        }
        rows = rows.push(line);
    }
    rows.into()
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // a small positive number
pub fn columns(width: f32, min: f32) -> usize {
    (((width + gap::L) / (min + gap::L)).floor() as usize).max(1)
}

#[cfg(test)]
mod tests {
    use fontdb::{Database, Family, Query, Weight};

    use super::*;

    #[test]
    fn long_names_end_with_an_ellipsis() {
        assert_eq!(shorten("Short", 160.0, 14.0), "Short");
        let long = shorten("A very long title that never ends at all", 160.0, 14.0);
        assert!(long.ends_with('…') && long.len() < 30, "{long}");
        let title = "夜空の下で静かに眠る子どもたちの歌";
        assert!(shorten(title, 160.0, 14.0).chars().count() <= 12);
    }

    #[test]
    fn there_is_always_a_column() {
        assert_eq!(columns(100.0, 160.0), 1);
        assert_eq!(columns(700.0, 160.0), 4);
    }

    #[test]
    fn every_weight_comes_with_the_app() {
        let mut fonts = Database::new();
        for font in FONTS {
            fonts.load_font_data(font.to_vec());
        }
        for weight in [Weight::NORMAL, Weight::SEMIBOLD, Weight::BOLD] {
            let query = Query {
                families: &[Family::Name("Noto Sans")],
                weight,
                ..Query::default()
            };
            let face = fonts.query(&query).and_then(|id| fonts.face(id)).unwrap();
            assert_eq!(face.weight, weight);
        }
    }
}
