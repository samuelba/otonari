//! Otonari in the browser. It shows what the server's engine knows and sends it what is pressed.

#![allow(clippy::needless_pass_by_value)] // components own what they are given
#![allow(clippy::large_types_passed_by_value)] // `App` is a handful of signals, made to be copied

mod api;
mod app;
mod banner;
mod events;
mod icon;
mod prefs;
mod view;
mod widget;

fn main() {
    leptos::mount::mount_to_body(view::Root);
}

#[cfg(test)]
mod tests {
    const STYLE: &str = include_str!("../style/main.css");

    /// Run with `OTONARI_WRITE=1` after the design has changed.
    #[test]
    fn the_style_has_the_current_tokens() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/style/tokens.css");
        let tokens = format!(
            "/* Written by a test from otonari-design. */\n{}",
            otonari_design::css()
        );
        if std::env::var_os("OTONARI_WRITE").is_some() {
            std::fs::write(path, &tokens).unwrap();
        }
        let is_current = std::fs::read_to_string(path).is_ok_and(|old| old == tokens);
        assert!(is_current, "run this test with OTONARI_WRITE=1");
    }

    #[test]
    fn the_layout_changes_where_the_design_says() {
        use otonari_design::breakpoint::{DESKTOP, TABLET};
        let widths: Vec<_> = STYLE.split("@media (width").skip(1).collect();
        assert!(!widths.is_empty());
        for rule in widths {
            let is_known = [TABLET, DESKTOP].iter().any(|width| {
                rule.starts_with(&format!(" >= {width}px)"))
                    || rule.starts_with(&format!(" < {width}px)"))
            });
            assert!(is_known, "{}", &rule[..20]);
        }
    }
}
