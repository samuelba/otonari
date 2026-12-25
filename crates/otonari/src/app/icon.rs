//! Line icons from Lucide (ISC), drawn in the current text or accent color.

use iced::widget::svg;

macro_rules! icons {
    ($($name:ident => $file:literal,)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Icon {
            $($name,)*
        }

        impl Icon {
            #[cfg(test)]
            const ALL: &[Icon] = &[$(Icon::$name,)*];

            const fn bytes(self) -> &'static [u8] {
                match self {
                    $(Icon::$name => include_bytes!(concat!("../../../../assets/icons/", $file, ".svg")),)*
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
    Up => "chevron-up",
    PlayNext => "list-start",
    PlayLast => "list-end",
    AddTo => "list-plus",
    Station => "radio",
    More => "ellipsis",
    Rename => "pencil",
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

impl Icon {
    pub fn handle(self) -> svg::Handle {
        svg::Handle::from_memory(self.bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_is_an_svg() {
        for icon in Icon::ALL {
            let text = std::str::from_utf8(icon.bytes()).unwrap();
            assert!(text.contains("<svg"), "{icon:?}");
        }
    }
}
