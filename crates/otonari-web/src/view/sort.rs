//! Rows that can be put in another order: with the mouse anywhere on them, with a finger on their
//! grip, because it scrolls everywhere else, and with the arrow keys.

use leptos::html;
use leptos::prelude::*;
use otonari_core::client::{aside, edge_speed, landing};
use wasm_bindgen::JsCast as _;
use web_sys::{Element, HtmlElement, KeyboardEvent, PointerEvent};

use crate::icon::{Glyph, Icon};

/// How far a pointer goes before a click turns into a drag.
const SLACK: f32 = 6.0;
/// In seconds. After a pause the list does not jump.
const LONGEST_FRAME: f32 = 0.05;

/// A pointer that is down on a row.
#[derive(Debug, Clone, Copy)]
struct Press {
    pointer: i32,
    row: usize,
    /// Where it went down on the screen.
    start: f32,
    /// How far below the top of the row that is.
    grab: f32,
    now: f32,
    is_lifted: bool,
}

/// The row that is in the air, and the one it would be put in front of.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Held {
    row: usize,
    before: usize,
    height: f32,
}

/// The order of one list. Copies are the same list.
#[derive(Clone, Copy)]
pub struct Sorter {
    pub list: NodeRef<html::Ol>,
    can_sort: Signal<bool>,
    /// Puts a row in front of another one.
    put: Callback<(usize, usize)>,
    press: StoredValue<Option<Press>>,
    held: RwSignal<Option<Held>>,
    /// How far the held row is from its place.
    offset: RwSignal<f32>,
    /// Whether the click that is about to come only ends a drag.
    has_dropped: StoredValue<bool>,
}

impl Sorter {
    pub fn new(can_sort: Signal<bool>, put: impl Fn(usize, usize) + Send + Sync + 'static) -> Self {
        Self {
            list: NodeRef::new(),
            can_sort,
            put: Callback::new(move |(from, before)| put(from, before)),
            press: StoredValue::new(None),
            held: RwSignal::new(None),
            offset: RwSignal::new(0.0),
            has_dropped: StoredValue::new(false),
        }
    }

    pub fn is_sorting(self) -> bool {
        self.held.with(Option::is_some)
    }

    pub fn is_held(self, row: usize) -> bool {
        self.held
            .with(|held| held.is_some_and(|held| held.row == row))
    }

    /// Where `row` is drawn while something is in the air.
    pub fn shift(self, row: usize) -> Option<String> {
        let held = self.held.get()?;
        let by = if held.row == row {
            self.offset.get()
        } else {
            f32::from(aside(row, held.row, held.before)) * held.height
        };
        (by != 0.0).then(|| format!("translateY({by}px)"))
    }

    fn rows(self) -> Vec<HtmlElement> {
        let Some(list) = self.list.get_untracked() else {
            return Vec::new();
        };
        let rows = list.children();
        let rows = (0..rows.length()).filter_map(|index| rows.item(index));
        rows.filter_map(|row| row.dyn_into().ok()).collect()
    }

    #[allow(clippy::cast_precision_loss)] // pixels
    pub fn down(self, row: usize, event: &PointerEvent) {
        let target = event.target().and_then(|it| it.dyn_into::<Element>().ok());
        let is_on = |part: &str| {
            let part = target.as_ref().map(|target| target.closest(part));
            matches!(part, Some(Ok(Some(_))))
        };
        let is_mouse = event.pointer_type() == "mouse" && !is_on(".extras");
        let can_start = event.button() == 0 && (is_mouse || is_on(".grip"));
        if !self.can_sort.get_untracked() || !can_start || self.held.get_untracked().is_some() {
            return;
        }
        let Some(element) = self.rows().into_iter().nth(row) else {
            return;
        };
        let y = event.client_y() as f32;
        self.press.set_value(Some(Press {
            pointer: event.pointer_id(),
            row,
            start: y,
            grab: y - top(&element),
            now: y,
            is_lifted: false,
        }));
    }

    #[allow(clippy::cast_precision_loss)] // pixels
    pub fn moved(self, event: &PointerEvent) {
        let press = self.press.get_value();
        let Some(mut press) = press.filter(|press| press.pointer == event.pointer_id()) else {
            return;
        };
        if event.buttons() == 0 {
            return self.let_go();
        }
        press.now = event.client_y() as f32;
        let lifts = !press.is_lifted && (press.now - press.start).abs() > SLACK;
        press.is_lifted |= lifts;
        self.press.set_value(Some(press));
        if lifts {
            if let Some(row) = self.rows().get(press.row) {
                let _ = row.set_pointer_capture(press.pointer);
            }
            self.scroll_at_edges(js_sys::Date::now());
        }
        self.follow();
    }

    pub fn up(self, event: &PointerEvent) {
        let press = self.press.get_value();
        if press.is_none_or(|press| press.pointer != event.pointer_id()) {
            return;
        }
        self.follow();
        let held = self.held.get_untracked();
        self.let_go();
        if let Some(held) = held {
            self.has_dropped.set_value(true);
            set_timeout(
                move || {
                    self.has_dropped.try_set_value(false);
                },
                std::time::Duration::ZERO,
            );
            if held.before != held.row {
                self.put.run((held.row, held.before));
            }
        }
    }

    /// Puts the held row back.
    pub fn let_go(self) {
        self.press.set_value(None);
        if self.held.with_untracked(Option::is_some) {
            self.held.set(None);
        }
    }

    /// Keeps the click that ends a drag from the button below.
    pub fn clicked(self, event: &web_sys::MouseEvent) {
        if self.has_dropped.get_value() {
            event.stop_propagation();
            event.prevent_default();
        }
    }

    /// Moves the held row to the pointer, and finds out where it would land.
    #[allow(clippy::cast_precision_loss)] // pixels
    fn follow(self) {
        let press = self.press.get_value().filter(|press| press.is_lifted);
        let Some((press, list)) = press.zip(self.list.get_untracked()) else {
            return;
        };
        let start = list.offset_top();
        let place = |row: &HtmlElement| {
            let top = (row.offset_top() - start) as f32;
            (top, row.offset_height() as f32)
        };
        let rows: Vec<_> = self.rows().iter().map(place).collect();
        let (Some(&(home, height)), Some(&(last, last_height))) =
            (rows.get(press.row), rows.last())
        else {
            return self.let_go();
        };
        let end = (last + last_height - height).max(0.0);
        let top = (press.now - press.grab - top(&list)).clamp(0.0, end);
        let held = Held {
            row: press.row,
            before: landing(rows, press.row, top),
            height,
        };
        self.offset.set(top - home);
        if self.held.get_untracked() != Some(held) {
            self.held.set(Some(held));
        }
    }

    /// Scrolls for as long as a row is held at an edge, also when the pointer rests.
    fn scroll_at_edges(self, before: f64) {
        request_animation_frame(move || {
            // The page may be gone by now.
            let press = self.press.try_get_value().flatten();
            let Some(press) = press.filter(|press| press.is_lifted) else {
                return;
            };
            let now = js_sys::Date::now();
            #[allow(clippy::cast_possible_truncation)] // less than a second
            let passed = ((now - before) / 1000.0) as f32;
            if let Some((scroller, top, bottom)) = self.scroller() {
                let speed = edge_speed(press.now, top, bottom);
                let by = speed * passed.clamp(0.0, LONGEST_FRAME);
                #[allow(clippy::cast_possible_truncation)] // a few pixels
                let by = if speed < 0.0 { by.floor() } else { by.ceil() } as i32;
                if by != 0 {
                    scroller.set_scroll_top(scroller.scroll_top() + by);
                }
            }
            self.follow();
            self.scroll_at_edges(now);
        });
    }

    /// What scrolls the list, and from where to where it is seen on the screen.
    #[allow(clippy::cast_possible_truncation)] // pixels
    fn scroller(self) -> Option<(Element, f32, f32)> {
        let style = |element: &Element, name: &str| {
            let style = window().get_computed_style(element).ok().flatten()?;
            style.get_property_value(name).ok()
        };
        let mut parent = self.list.get_untracked()?.parent_element();
        while let Some(element) = parent {
            let overflow = style(&element, "overflow-y");
            if matches!(overflow.as_deref(), Some("auto" | "scroll")) {
                let seen = element.get_bounding_client_rect();
                return Some((element, seen.top() as f32, seen.bottom() as f32));
            }
            parent = element.parent_element();
        }
        let page = document().scrolling_element()?;
        let height = window().inner_height().ok()?.as_f64()? as f32;
        // The player covers the end of the page.
        let covered = style(&page, "scroll-padding-bottom");
        let covered = covered.and_then(|covered| covered.trim_end_matches("px").parse().ok());
        Some((page, 0.0, height - covered.unwrap_or(0.0)))
    }

    fn key(self, row: usize, event: &KeyboardEvent) {
        let count = self.rows().len();
        let (before, after) = match event.key().as_str() {
            "ArrowUp" if row > 0 => (row - 1, row - 1),
            "ArrowDown" if row + 1 < count => (row + 2, row + 1),
            "ArrowUp" | "ArrowDown" => (row, row),
            _ => return,
        };
        event.prevent_default();
        if before == row {
            return;
        }
        self.put.run((row, before));
        // The row was drawn again, so the focus has to follow it.
        request_animation_frame(move || {
            let row = self.rows().into_iter().nth(after);
            let grip = row.and_then(|row| row.query_selector(".grip").ok().flatten());
            if let Some(grip) = grip.and_then(|grip| grip.dyn_into::<HtmlElement>().ok()) {
                let _ = grip.focus();
            }
        });
    }
}

#[allow(clippy::cast_possible_truncation)] // pixels
fn top(element: &Element) -> f32 {
    element.get_bounding_client_rect().top() as f32
}

/// Where a finger takes hold of `row`, and where the arrow keys move it.
#[component]
pub fn Grip(sorter: Sorter, row: usize, title: String) -> impl IntoView {
    let label = StoredValue::new(format!("Move {title}"));
    move || {
        sorter.can_sort.get().then(|| {
            view! {
                <button
                    type="button"
                    class="icon grip"
                    aria-label=label.get_value()
                    title="Drag, or press an arrow key"
                    on:keydown=move |event| sorter.key(row, &event)
                >
                    <Glyph icon=Icon::Grip/>
                </button>
            }
        })
    }
}
