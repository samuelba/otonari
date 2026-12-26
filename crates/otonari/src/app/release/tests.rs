use otonari_design::Scheme;

use super::super::prefs::Prefs;
use super::super::preview::{demo, draw};
use super::*;

fn app() -> App {
    let mut app = demo(Scheme::Dark, iced::Size::new(1280.0, 820.0));
    app.renewal.can_install = true;
    app
}

fn release() -> Release {
    Release {
        version: "9.0.0".parse().unwrap(),
        page: "https://github.com/samuelba/otonari/releases/tag/v9.0.0".into(),
    }
}

fn answer(app: &mut App, is_asked: bool, found: Result<Option<Found>, String>) {
    let _ = app.update(Message::Renew(Step::Looked { is_asked, found }));
}

fn found(is_in_place: bool) -> Found {
    Found {
        release: release(),
        is_in_place,
    }
}

fn step(app: &mut App, step: Step) -> bool {
    app.update(Message::Renew(step)).units() > 0
}

#[test]
fn an_update_goes_from_the_notice_to_the_restart() {
    let mut app = app();
    assert_eq!(app.renewal.notice(), None);
    answer(&mut app, false, Ok(Some(found(false))));
    assert_eq!(app.renewal.notice(), Some(&release()));
    assert!(step(&mut app, Step::Install));
    assert_eq!(app.renewal.stage, Stage::Installing(release()));
    assert!(!step(&mut app, Step::Install), "only once");
    answer(&mut app, false, Ok(None));
    assert_eq!(app.renewal.stage, Stage::Installing(release()));
    let _ = step(&mut app, Step::Dismiss);
    let _ = step(&mut app, Step::Installed(Err("The disk is full".into())));
    assert!(app.renewal.notice().is_some(), "a failure is worth telling");
    assert!(step(&mut app, Step::Install), "it can be tried again");
    let _ = step(&mut app, Step::Installed(Ok(release().version)));
    assert_eq!(app.renewal.stage, Stage::Installed(release()));
    assert!(!app.renewal.restart.load(Ordering::Relaxed));
    assert!(step(&mut app, Step::Restart), "the window closes");
    assert!(app.renewal.restart.load(Ordering::Relaxed));
}

#[test]
fn a_skipped_release_stays_quiet_until_the_next() {
    let mut app = app();
    answer(&mut app, false, Ok(Some(found(false))));
    let _ = step(&mut app, Step::Dismiss);
    assert_eq!(app.prefs.skipped.as_deref(), Some("9.0.0"));
    answer(&mut app, false, Ok(Some(found(false))));
    assert_eq!(app.renewal.notice(), None);
    assert!(step(&mut app, Step::Install), "the settings still offer it");
    app.renewal.stage = Stage::Unknown;
    let mut next = release();
    next.version = "9.0.1".parse().unwrap();
    let next = Found {
        release: next,
        is_in_place: false,
    };
    answer(&mut app, false, Ok(Some(next)));
    assert!(app.renewal.notice().is_some());
}

#[test]
fn somebody_elses_update_only_needs_a_restart() {
    let mut app = app();
    app.prefs.skipped = Some("9.0.0".into());
    answer(&mut app, false, Ok(Some(found(true))));
    assert_eq!(app.renewal.stage, Stage::Installed(release()));
    assert!(app.renewal.notice().is_some());
}

#[test]
fn a_package_never_replaces_itself() {
    let mut app = app();
    app.renewal = Renewal::new(true, Arc::default());
    assert!(!app.renewal.can_install, "this is a test");
    answer(&mut app, false, Ok(Some(found(false))));
    assert!(!step(&mut app, Step::Install));
    let messages = draw(&mut app, "release-package", Some("Get it"));
    assert!(matches!(messages.as_slice(), [Message::Renew(Step::Read)]));
}

#[test]
fn only_who_asks_hears_of_trouble() {
    let mut app = app();
    let trouble = || Err("Cannot reach GitHub".to_owned());
    answer(&mut app, false, trouble());
    assert_eq!(app.renewal.stage, Stage::Unknown);
    assert!(app.renewal.is_due(SystemTime::now()), "it tries again");
    answer(&mut app, true, trouble());
    assert_eq!(
        app.renewal.stage,
        Stage::NotFound("Cannot reach GitHub".into())
    );
    assert_eq!(app.renewal.notice(), None);
}

#[test]
fn it_looks_once_a_day_unless_told_not_to() {
    let mut app = app();
    assert!(Prefs::default().daily_look);
    assert!(step(&mut app, Step::Due));
    answer(&mut app, false, Ok(None));
    assert!(!step(&mut app, Step::Due), "not again today");
    let now = SystemTime::now();
    assert!(app.renewal.is_due(now + DAY + HOUR));
    assert!(app.renewal.is_due(now - DAY), "the clock was set back");
    app.renewal.looked = None;
    let _ = step(&mut app, Step::Daily(false));
    assert!(!step(&mut app, Step::Due));
    assert!(step(&mut app, Step::Look), "somebody can still ask");
}

fn draw_notice(size: iced::Size, device: &str) {
    let failed = Stage::Failed(release(), "The disk is full".into());
    for (name, stage, button) in [
        ("out", Stage::Out(release()), Some("Update")),
        ("installing", Stage::Installing(release()), None),
        ("failed", failed, Some("Try again")),
        ("installed", Stage::Installed(release()), Some("Restart")),
    ] {
        let mut app = demo(Scheme::Dark, size);
        app.renewal.can_install = true;
        app.renewal.stage = stage;
        let messages = draw(&mut app, &format!("release-{name}-{device}"), button);
        assert_eq!(messages.len(), usize::from(button.is_some()), "{name}");
    }
}

#[test]
fn the_notice_draws_on_a_desktop() {
    draw_notice(iced::Size::new(1280.0, 820.0), "desktop");
}

#[test]
fn the_notice_draws_on_a_tablet() {
    draw_notice(iced::Size::new(900.0, 700.0), "tablet");
}

#[test]
fn the_notice_draws_on_a_phone() {
    draw_notice(iced::Size::new(360.0, 780.0), "phone");
}

#[test]
fn the_settings_tell_where_it_stands() {
    let mut app = demo(Scheme::Dark, iced::Size::new(900.0, 2800.0));
    app.page = super::super::Page::Settings;
    app.renewal.can_install = true;
    let messages = draw(&mut app, "release-settings", Some("Look now"));
    assert!(matches!(messages.as_slice(), [Message::Renew(Step::Look)]));
    app.renewal.is_dismissed = true;
    app.renewal.stage = Stage::Out(release());
    let messages = draw(&mut app, "release-settings-out", Some("Update"));
    assert!(matches!(
        messages.as_slice(),
        [Message::Renew(Step::Install)]
    ));
    let messages = draw(&mut app, "release-settings-out", Some("Look now"));
    assert!(matches!(messages.as_slice(), [Message::Renew(Step::Look)]));
    app.size.width = 360.0;
    app.size.height = 3600.0;
    draw(&mut app, "release-settings-phone", None);
}

#[tokio::test]
async fn an_old_notice_does_not_replace_something_newer() {
    let newer: Version = "9.1.0".parse().unwrap();
    let kept = install(release().version, Some(newer.clone())).await;
    assert_eq!(kept.unwrap(), newer);
    let mut app = app();
    app.renewal.stage = Stage::Installing(release());
    let _ = step(&mut app, Step::Installed(Ok(newer.clone())));
    assert_eq!(app.renewal.notice().unwrap().version, newer);
}
