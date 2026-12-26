use std::os::unix::process::ExitStatusExt as _;

use axum::Router;
use axum::http::StatusCode;
use axum::routing::get;

use super::*;

const TEST_KEY: &str = include_str!("../tests/release/minisign.pub");
const SCRIPT: &[u8] = include_bytes!("../tests/release/install.sh");
const LIST: &[u8] = include_bytes!("../tests/release/SHA256SUMS");
const SIGNATURE: &[u8] = include_bytes!("../tests/release/SHA256SUMS.minisig");
const SIGNED: Version = Version::new(1, 2, 3);

type Files = Vec<(&'static str, Vec<u8>)>;

fn release() -> Files {
    vec![
        ("install.sh", SCRIPT.to_vec()),
        ("SHA256SUMS", LIST.to_vec()),
        ("SHA256SUMS.minisig", SIGNATURE.to_vec()),
    ]
}

/// A GitHub on this computer that has `files` as version `tag`.
async fn github(tag: &str, files: Files) -> Source {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let latest =
        format!(r#"{{"tag_name": "{tag}", "html_url": "{REPOSITORY}/releases/tag/{tag}"}}"#);
    let mut app = Router::new().route("/latest", get(async || latest));
    for (name, content) in files {
        app = app.route(&format!("/{tag}/{name}"), get(async || content));
    }
    let app = app.route("/broken", get(async || StatusCode::FORBIDDEN));
    tokio::spawn(axum::serve(listener, app).into_future());
    Source {
        client: Client::new(),
        latest: format!("{address}/latest"),
        files: address,
        key: TEST_KEY,
    }
}

#[tokio::test]
async fn a_newer_release_is_found() {
    let source = github("v1.2.3", Vec::new()).await;
    let found = source.newer("1.2.2").await.unwrap().unwrap();
    assert_eq!(found.version, SIGNED);
    assert_eq!(found.page, format!("{REPOSITORY}/releases/tag/v1.2.3"));
    assert_eq!(source.newer("1.2.3").await.unwrap(), None);
    assert_eq!(source.newer("1.10.0").await.unwrap(), None);
}

#[tokio::test]
async fn trouble_with_github_is_told() {
    let mut source = github("v1.2.3", Vec::new()).await;
    source.latest = source.latest.replace("latest", "broken");
    let refused = source.newer("1.0.0").await.unwrap_err();
    assert_eq!(refused.to_string(), "GitHub refused (403)");
    source.latest = "http://127.0.0.1:9/".into();
    let gone = source.newer("1.0.0").await.unwrap_err();
    assert_eq!(gone.to_string(), "cannot reach GitHub");
    let odd = github("nightly", Vec::new()).await;
    let odd = odd.newer("1.0.0").await;
    assert!(matches!(odd, Err(UpdateError::Unexpected(_))));
}

#[test]
fn a_page_from_elsewhere_is_not_opened() {
    let latest = Latest {
        tag_name: "v9.0.0".into(),
        html_url: "https://example.com/v9.0.0".into(),
    };
    let refused = newer_than("1.0.0", latest);
    assert!(matches!(refused, Err(UpdateError::Unexpected(_))));
}

#[tokio::test]
async fn a_signed_release_is_installed() {
    let source = github("v1.2.3", release()).await;
    let folder = tempfile::tempdir().unwrap();
    let told = folder.path().join("told");
    let (script, mut command) = source.installer(&SIGNED).await.unwrap();
    command.env("TOLD", &told);
    run(&script, command).await.unwrap();
    let told = std::fs::read_to_string(told).unwrap();
    assert_eq!(told.trim(), format!("--force 1.2.3 {}", "a".repeat(64)));
}

#[tokio::test]
async fn a_failed_installer_says_why() {
    let source = github("v1.2.3", release()).await;
    let (script, mut command) = source.installer(&SIGNED).await.unwrap();
    command.env("REFUSE", "yes");
    let failed = run(&script, command).await.unwrap_err();
    assert_eq!(failed.to_string(), "the disk is full");
    let silent = reason("\n", ExitStatus::from_raw(256));
    assert!(silent.starts_with("the installer stopped"), "{silent}");
    let missing = run(b"", Command::new("/nowhere/sh")).await;
    assert!(matches!(missing, Err(UpdateError::Installer(_))));
}

#[tokio::test]
async fn nothing_unsigned_is_installed() {
    let with = |name: &str, content: &[u8]| {
        let mut files = release();
        for file in &mut files {
            if file.0 == name {
                file.1 = content.to_vec();
            }
        }
        files
    };
    let installer = async |tag: &str, files: Files, version: Version| {
        let source = github(tag, files).await;
        source.installer(&version).await.unwrap_err()
    };
    let changed = [LIST, b"more"].concat();
    let error = installer("v1.2.3", with("SHA256SUMS", &changed), SIGNED).await;
    assert!(matches!(error, UpdateError::Unsigned), "{error:?}");
    let error = installer("v1.2.3", with("SHA256SUMS.minisig", b""), SIGNED).await;
    assert!(matches!(error, UpdateError::Unsigned), "{error:?}");
    let error = installer("v1.2.3", with("install.sh", b"rm -rf /"), SIGNED).await;
    assert!(matches!(error, UpdateError::Damaged(_)), "{error:?}");
    let error = installer("v1.2.4", release(), Version::new(1, 2, 4)).await;
    assert!(matches!(error, UpdateError::OtherRelease(_)), "{error:?}");
    let error = installer("v1.2.3", with("SHA256SUMS", &vec![b'a'; MOST + 1]), SIGNED).await;
    assert!(matches!(error, UpdateError::TooLarge(_)), "{error:?}");
    let error = installer("v1.2.3", Vec::new(), SIGNED).await;
    assert!(matches!(error, UpdateError::Refused(404)), "{error:?}");

    let mut source = github("v1.2.3", release()).await;
    source.key = RELEASE_KEY;
    let error = source.installer(&SIGNED).await.unwrap_err();
    assert!(matches!(error, UpdateError::Unsigned), "{error:?}");
}

#[test]
fn github_is_where_this_comes_from() {
    let source = Source::github().unwrap();
    let path = REPOSITORY.strip_prefix("https://github.com/").unwrap();
    assert!(source.latest.contains(&format!("/repos/{path}/")));
    assert!(source.files.starts_with(REPOSITORY));
    assert!(Version::parse(CURRENT).is_ok());
}

#[test]
fn every_build_has_a_name() {
    let name = bundle(&SIGNED, "aarch64").unwrap();
    assert_eq!(name, "otonari-1.2.3-aarch64-linux.tar.gz");
    assert!(matches!(
        bundle(&SIGNED, "riscv64"),
        Err(UpdateError::NoBuild(_))
    ));
}

/// Checks the key that comes with Otonari against what is really published.
#[tokio::test]
#[ignore = "asks GitHub"]
async fn the_published_release_is_signed() {
    let source = Source::github().unwrap();
    let latest = source.newer("0.0.0").await.unwrap().unwrap();
    source.installer(&latest.version).await.unwrap();
}
