//! What moves while music plays: the ring around a play button, and the bars of a room.

use std::f32::consts::TAU;
use std::time::{Duration, Instant};

use iced::widget::Action;
use iced::widget::canvas::{Event, Frame, Geometry, LineCap, Path, Program, Stroke, path};
use iced::{Color, Point, Radians, Rectangle, Renderer, Size, Theme, mouse, window};

const RING: f32 = 2.5;
/// Every frame draws the whole window, so there are only as many as the bars need.
const FRAME: Duration = Duration::from_millis(66);
/// How long each bar takes to go up and down, in seconds, and where in that it starts.
const BARS: [(f32, f32); 4] = [(0.9, 0.95), (1.2, 0.1), (0.8, 0.8), (1.0, 0.25)];
const LOWEST: f32 = 0.2;

/// How much of a track is over, from 0 to 1, clockwise from the top. Nothing when it is not known.
#[derive(Debug, Clone, Copy)]
pub struct Ring {
    pub share: Option<f32>,
    pub color: Color,
}

impl<M> Program<M> for Ring {
    type State = ();

    fn draw(
        &self,
        (): &(),
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        let Some(share) = self.share else {
            return Vec::new();
        };
        let mut frame = Frame::new(renderer, bounds.size());
        let center = frame.center();
        let radius = (bounds.width.min(bounds.height) - RING) / 2.0;
        let stroke = Stroke::default().with_width(RING);
        let whole = Path::circle(center, radius);
        frame.stroke(&whole, stroke.with_color(self.color.scale_alpha(0.25)));
        if share > 0.0 {
            let start = -TAU / 4.0;
            let over = Path::new(|path| {
                path.arc(path::Arc {
                    center,
                    radius,
                    start_angle: Radians(start),
                    end_angle: Radians(start + TAU * share),
                });
            });
            let stroke = stroke.with_color(self.color).with_line_cap(LineCap::Round);
            frame.stroke(&over, stroke);
        }
        vec![frame.into_geometry()]
    }
}

/// Bars that go up and down. They do not follow the sound, which plays elsewhere.
#[derive(Debug, Clone, Copy)]
pub struct Bars {
    pub color: Color,
    pub is_still: bool,
}

#[derive(Debug, Default)]
pub struct Clock {
    since: Option<Instant>,
    elapsed: Duration,
}

impl<M> Program<M> for Bars {
    type State = Clock;

    fn update(
        &self,
        clock: &mut Clock,
        event: &Event,
        _: Rectangle,
        _: mouse::Cursor,
    ) -> Option<Action<M>> {
        if self.is_still {
            *clock = Clock::default();
            return None;
        }
        let Event::Window(window::Event::RedrawRequested(now)) = event else {
            return None;
        };
        clock.elapsed = now.duration_since(*clock.since.get_or_insert(*now));
        Some(Action::request_redraw_at(*now + FRAME))
    }

    fn draw(
        &self,
        clock: &Clock,
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        // As wide as the gaps between them.
        let width = bounds.width / 7.0;
        let mut left = 0.0;
        for height in heights(clock.elapsed) {
            let height = height * bounds.height;
            let corner = Point::new(left, bounds.height - height);
            let bar = Path::rounded_rectangle(corner, Size::new(width, height), 1.0.into());
            frame.fill(&bar, self.color);
            left += 2.0 * width;
        }
        vec![frame.into_geometry()]
    }
}

/// The height of every bar after `elapsed`, from 0 to 1.
fn heights(elapsed: Duration) -> [f32; 4] {
    BARS.map(|(period, start)| {
        let turn = elapsed.as_secs_f32() / period + start;
        LOWEST + (1.0 - LOWEST) * (0.5 + 0.5 * (TAU * turn).sin())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn still_bars_ask_for_no_frames() {
        let mut clock = Clock::default();
        let mut frame = |is_still, now| {
            let color = Color::BLACK;
            let event = Event::Window(window::Event::RedrawRequested(now));
            let bounds = Rectangle::with_size(Size::new(14.0, 14.0));
            let bars = Bars { color, is_still };
            let cursor = mouse::Cursor::Unavailable;
            let next: Option<Action<()>> = bars.update(&mut clock, &event, bounds, cursor);
            (next.is_some(), clock.elapsed)
        };
        let start = Instant::now();
        assert_eq!(frame(false, start), (true, Duration::ZERO));
        assert_eq!(frame(false, start + FRAME), (true, FRAME));
        assert_eq!(frame(true, start + 2 * FRAME), (false, Duration::ZERO));
        assert_eq!(frame(false, start + 3 * FRAME), (true, Duration::ZERO));
    }

    #[test]
    fn bars_move_and_stay_within_their_place() {
        let frames: Vec<_> = (0..200).map(|frame| heights(FRAME * frame)).collect();
        for pair in frames.windows(2) {
            assert_ne!(pair[0], pair[1]);
        }
        for height in frames.into_iter().flatten() {
            assert!((LOWEST - 0.001..=1.001).contains(&height), "{height}");
        }
    }
}
