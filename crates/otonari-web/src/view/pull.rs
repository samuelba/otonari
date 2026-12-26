//! Panels that a finger pulls down to close them.

use std::time::Duration;

use leptos::html;
use leptos::prelude::*;
use wasm_bindgen::JsCast as _;
use web_sys::{Element, PointerEvent};

/// How far a finger goes before it is clear where it wants to go. Browsers begin to scroll later.
const SLACK: f64 = 4.0;
/// How far a panel is pulled to close it: a part of its height, but never more pixels than that.
const PART: f64 = 0.25;
const FAR: f64 = 160.0;
/// In pixels per millisecond.
const QUICK: f64 = 0.5;
/// In milliseconds. A finger that rests for longer is not quick any more.
const REST: f64 = 80.0;
/// As long as the transitions of pulled panels in the style.
const SLIDE: Duration = Duration::from_millis(250);
/// Where panels also slide without a finger that pulls them.
const SLIDES: &str = "(pointer: coarse) and (prefers-reduced-motion: no-preference)";
/// How long the page may take to remove a panel that has left.
const GONE: Duration = Duration::from_millis(600);

/// A finger that is down on a panel.
#[derive(Debug, Clone, Copy)]
struct Press {
    pointer: i32,
    start: (f64, f64),
    y: f64,
    at: f64,
    speed: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Place {
    Home,
    Pulled(f64),
    Leaving,
}

/// Where one panel is. Copies are the same panel.
#[derive(Clone, Copy)]
pub struct Pull {
    panel: NodeRef<html::Div>,
    close: Callback<()>,
    press: StoredValue<Option<Press>>,
    place: RwSignal<Place>,
}

impl Pull {
    pub fn new(close: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            panel: NodeRef::new(),
            close: Callback::new(move |()| close()),
            press: StoredValue::new(None),
            place: RwSignal::new(Place::Home),
        }
    }

    fn is_pulled(self) -> bool {
        matches!(self.place.get(), Place::Pulled(_))
    }

    pub fn is_leaving(self) -> bool {
        self.place.get() == Place::Leaving
    }

    fn shift(self) -> Option<String> {
        match self.place.get() {
            Place::Home => None,
            Place::Pulled(by) => Some(format!("0 {by}px")),
            Place::Leaving => Some("0 100%".to_owned()),
        }
    }

    /// Puts the panel back where it belongs.
    pub fn reset(self) {
        self.press.set_value(None);
        if self.place.get_untracked() != Place::Home {
            self.place.set(Place::Home);
        }
    }

    fn down(self, event: &PointerEvent) {
        let is_finger = event.pointer_type() == "touch" && event.is_primary();
        if !is_finger || self.place.get_untracked() == Place::Leaving || !self.can_start(event) {
            return;
        }
        let y = f64::from(event.client_y());
        self.press.set_value(Some(Press {
            pointer: event.pointer_id(),
            start: (f64::from(event.client_x()), y),
            y,
            at: event.time_stamp(),
            speed: 0.0,
        }));
    }

    /// Only panels at the bottom of the window, not where a finger does something else, and not
    /// before everything under it is scrolled to its top.
    fn can_start(self, event: &PointerEvent) -> bool {
        let target = event.target().and_then(|it| it.dyn_into::<Element>().ok());
        let Some((panel, target)) = self.panel.get_untracked().zip(target) else {
            return false;
        };
        let is_taken = matches!(target.closest("input, .grip"), Ok(Some(_)));
        let mut parts = std::iter::successors(Some(target), |part| part.parent_element())
            .take_while(|part| panel.contains(Some(part)));
        self.is_at_bottom() && !is_taken && parts.all(|part| part.scroll_top() <= 0)
    }

    fn is_at_bottom(self) -> bool {
        let bottom = window().inner_height().ok().and_then(|it| it.as_f64());
        let panel = self.panel.get_untracked();
        panel
            .zip(bottom)
            .is_some_and(|(panel, bottom)| panel.get_bounding_client_rect().bottom() > bottom - 1.0)
    }

    fn moved(self, event: &PointerEvent) {
        let Some(press) = self.pressed_by(event) else {
            return;
        };
        let (x, y) = (f64::from(event.client_x()), f64::from(event.client_y()));
        let (dx, dy) = (x - press.start.0, y - press.start.1);
        if !matches!(self.place.get_untracked(), Place::Pulled(_)) {
            if dx.hypot(dy) < SLACK {
                return;
            }
            if dy <= dx.abs() {
                self.press.set_value(None);
                return;
            }
            // What is under the finger may be drawn again meanwhile.
            if let Some(panel) = self.panel.get_untracked() {
                let _ = panel.set_pointer_capture(press.pointer);
            }
        }
        let at = event.time_stamp();
        // Half of what it was, because the last move is often a tiny one.
        let speed = if at > press.at {
            f64::midpoint(press.speed, (y - press.y) / (at - press.at))
        } else {
            press.speed
        };
        self.press.set_value(Some(Press {
            y,
            at,
            speed,
            ..press
        }));
        self.place.set(Place::Pulled(dy.max(0.0)));
    }

    /// Keeps the browser from scrolling, or from loading the page again.
    fn hold(self, event: &web_sys::Event) {
        if event.cancelable() && matches!(self.place.get_untracked(), Place::Pulled(_)) {
            event.prevent_default();
        }
    }

    fn up(self, event: &PointerEvent) {
        let Some(press) = self.pressed_by(event) else {
            return;
        };
        self.press.set_value(None);
        let Place::Pulled(by) = self.place.get_untracked() else {
            return;
        };
        let height = self
            .panel
            .get_untracked()
            .map_or(0, |it| it.offset_height());
        let has_rested = event.time_stamp() - press.at > REST;
        let speed = if has_rested { 0.0 } else { press.speed };
        if closes(by, f64::from(height), speed) {
            self.leave();
        } else {
            self.place.set(Place::Home);
        }
    }

    fn cancelled(self, event: &PointerEvent) {
        if self.pressed_by(event).is_some() {
            self.reset();
        }
    }

    fn pressed_by(self, event: &PointerEvent) -> Option<Press> {
        let press = self.press.get_value();
        press.filter(|press| press.pointer == event.pointer_id())
    }

    /// For the buttons that close the panel.
    pub fn close(self) {
        let slides = window().match_media(SLIDES).ok().flatten();
        if slides.is_some_and(|it| it.matches()) && self.is_at_bottom() {
            self.leave();
        } else {
            self.close.run(());
        }
    }

    fn leave(self) {
        if self.place.get_untracked() == Place::Leaving {
            return;
        }
        self.place.set(Place::Leaving);
        // The panel may be gone by then, or open again.
        let is_leaving = move || self.place.try_get_untracked() == Some(Place::Leaving);
        set_timeout(
            move || {
                if is_leaving() {
                    self.close.run(());
                }
            },
            SLIDE,
        );
        set_timeout(
            move || {
                if is_leaving() {
                    self.reset();
                }
            },
            GONE,
        );
    }
}

#[component]
pub fn PullPanel(
    pull: Pull,
    #[prop(optional)] class: &'static str,
    children: Children,
) -> impl IntoView {
    view! {
        <div
            class=class
            node_ref=pull.panel
            class:pulled=move || pull.is_pulled()
            style:translate=move || pull.shift()
            on:pointerdown=move |event| pull.down(&event)
            on:pointermove=move |event| pull.moved(&event)
            on:pointerup=move |event| pull.up(&event)
            on:pointercancel=move |event| pull.cancelled(&event)
            on:touchmove=move |event| pull.hold(&event)
        >
            {children()}
        </div>
    }
}

/// Whether a panel closes that was pulled that far when the finger left it.
fn closes(by: f64, height: f64, speed: f64) -> bool {
    let is_far = by >= (height * PART).min(FAR);
    speed >= QUICK || (is_far && speed > -QUICK)
}

#[cfg(test)]
mod tests {
    use super::closes;

    #[test]
    fn a_long_pull_closes() {
        assert!(closes(160.0, 844.0, 0.0));
        assert!(!closes(159.0, 844.0, 0.0));
    }

    #[test]
    fn a_small_panel_closes_sooner() {
        assert!(closes(50.0, 200.0, 0.0));
        assert!(!closes(49.0, 200.0, 0.0));
    }

    #[test]
    fn a_quick_finger_decides() {
        assert!(closes(20.0, 844.0, 0.6));
        assert!(!closes(400.0, 844.0, -0.6));
    }
}
