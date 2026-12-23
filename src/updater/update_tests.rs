use super::*;
use serde_json::json;
use std::io::Cursor;

const SHA: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
const URL: &str = "https://github.com/TimAltmann/gitmanager/releases/download/v1.2.3/gitmanager-v1.2.3-windows-gnu.exe";

fn release() -> serde_json::Value {
    json!({
        "tag_name":"v1.2.3",
        "html_url":"https://github.com/TimAltmann/gitmanager/releases/tag/v1.2.3",
        "body":"Changes",
        "assets":[
            {"name":"wrong.exe"},
            {"name":"gitmanager-v1.2.3-windows-gnu.exe",
             "browser_download_url":URL,"size":3,"digest": format!("sha256:{SHA}")}
        ]
    })
}

fn parse(data: serde_json::Value) -> Option<UpdateInfo> {
    let release: GithubRelease = serde_json::from_value(data).unwrap();
    release
        .update("1.2.2", &semver::Version::new(1, 2, 2))
        .unwrap()
}

#[test]
fn selects_only_the_matching_gnu_binary() {
    let info = parse(release()).unwrap();
    let asset = info.asset.unwrap();
    assert_eq!(asset.url, URL);
    assert_eq!(asset.size, 3);
    assert_eq!(asset.sha256, SHA);
    assert_eq!(info.body.as_deref(), Some("Changes"));
}

#[test]
fn untrusted_or_missing_assets_leave_a_manual_release_link() {
    for (field, value) in [
        ("digest", json!(null)),
        ("digest", json!("sha256:123")),
        ("digest", json!(format!("sha256:{}", "z".repeat(64)))),
        ("size", json!(0)),
        ("name", json!("gitmanager-v1.2.2-windows-gnu.exe")),
        (
            "browser_download_url",
            json!(URL.replace("TimAltmann", "someone")),
        ),
        (
            "browser_download_url",
            json!(URL.replace("https:", "http:")),
        ),
    ] {
        let mut data = release();
        data["assets"][1][field] = value;
        let info = parse(data).unwrap();
        assert!(info.asset.is_none(), "{field}");
        assert!(info.url.ends_with("/tag/v1.2.3"));
    }
    let mut data = release();
    data.as_object_mut().unwrap().remove("assets");
    assert!(parse(data).unwrap().asset.is_none());
}

#[test]
fn ignores_old_equal_preview_and_draft_releases() {
    for (key, value) in [
        ("tag_name", json!("v1.2.2")),
        ("tag_name", json!("v1.2.1")),
        ("tag_name", json!("v1.2.3-rc.1")),
        ("draft", json!(true)),
        ("prerelease", json!(true)),
    ] {
        let mut data = release();
        data[key] = value;
        assert!(parse(data).is_none());
    }
}

#[test]
fn verifies_exact_download_and_progress() {
    let asset = parse(release()).unwrap().asset.unwrap();
    let mut out = vec![];
    let mut progress = vec![];
    asset
        .copy_verified(Cursor::new(b"abc"), &mut out, |n| {
            progress.push(n);
            true
        })
        .unwrap();
    assert_eq!(out, b"abc");
    assert_eq!(progress.last(), Some(&3));
}

#[test]
fn rejects_short_long_corrupt_cancelled_and_interrupted_downloads() {
    let asset = parse(release()).unwrap().asset.unwrap();
    for data in ["", "ab", "abcd", "xyz"] {
        let mut out = vec![];
        assert!(asset
            .copy_verified(data.as_bytes(), &mut out, |_| true)
            .is_err());
        assert!(out.len() <= 3);
    }
    assert!(asset
        .copy_verified(&b"abc"[..], Vec::new(), |_| false)
        .is_err());
    struct Broken;
    impl std::io::Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::ErrorKind::ConnectionReset.into())
        }
    }
    let broken = Broken;
    assert!(asset.copy_verified(broken, Vec::new(), |_| true).is_err());
}

#[test]
fn legacy_release_without_readiness_protocol_is_manual_only() {
    let legacy = release().to_string().replace("1.2.3", "0.1.5");
    let r: GithubRelease = serde_json::from_str(&legacy).unwrap();
    let info = r
        .update("0.1.1", &semver::Version::new(0, 1, 1))
        .unwrap()
        .unwrap();
    assert!(info.asset.is_none());
    assert!(info.url.ends_with("/tag/v0.1.5"));
}
