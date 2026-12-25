//! Line icons from Lucide (ISC), drawn in the color of the text around them.

use leptos::prelude::*;

macro_rules! icons {
    ($($name:ident => $file:literal,)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Icon {
            $($name,)*
        }

        impl Icon {
            const fn svg(self) -> &'static str {
                match self {
                    $(Icon::$name => include_str!(concat!("../../../assets/icons/", $file, ".svg")),)*
                }
            }
        }
    };
}

icons! {
    Home => "house",
    Search => "search",
    Library => "library",
    Rooms => "sofa",
    Queue => "list-music",
    Settings => "settings",
    Play => "play",
    PlayFilled => "play-filled",
    PauseFilled => "pause-filled",
    Next => "skip-forward",
    Previous => "skip-back",
    Shuffle => "shuffle",
    Repeat => "repeat",
    RepeatOne => "repeat-1",
    Heart => "heart",
    HeartFilled => "heart-filled",
    Volume => "volume-2",
    Quiet => "volume-1",
    Muted => "volume-x",
    Speaker => "speaker",
    Computer => "laptop",
    Phone => "smartphone",
    Back => "chevron-left",
    Down => "chevron-down",
    PlayNext => "list-start",
    PlayLast => "list-end",
    AddTo => "list-plus",
    Station => "radio",
    Rename => "pencil",
    More => "ellipsis",
    Grip => "grip-vertical",
    Remove => "x",
    Earlier => "clock",
    Delete => "trash-2",
    Plus => "plus",
    Done => "check",
    Person => "user",
    Music => "music",
    Warning => "triangle-alert",
    Copy => "copy",
    LogIn => "log-in",
    LogOut => "log-out",
    External => "external-link",
}

/// Only decorates: whatever it is on has a name of its own.
#[component]
pub fn Glyph(#[prop(into)] icon: Signal<Icon>) -> impl IntoView {
    view! { <span class="glyph" aria-hidden="true" inner_html=move || icon.get().svg()></span> }
}
