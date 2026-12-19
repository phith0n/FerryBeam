//! The official key against a manifest made the way the release workflow
//! makes it: `fixtures/latest-official.json` is the download site's
//! `latest.json` of version 1.1.0 in its signed form, signed with the real
//! signing key by OpenSSL and wrapped by jq as the workflow does.

use ferrybeam_api::update::{verify, Source, OFFICIAL_MANIFEST_URL};

const ENVELOPE: &[u8] = include_bytes!("fixtures/latest-official.json");

#[test]
fn official_key_verifies_a_manifest_from_the_release_script() {
    let source = Source::official();
    assert_eq!(source.manifest_url(), OFFICIAL_MANIFEST_URL);
    let manifest = verify(ENVELOPE, &source).expect("signed with the official key");

    let windows = manifest.release(&source, "windows").expect("windows");
    assert_eq!(windows.version, "1.1.0");
    assert_eq!(
        windows.package.url,
        "https://dl.ferrybeam.com/releases/1.1.0/FerryBeam-1.1.0-Setup.exe"
    );
    assert_eq!(
        windows.portable.expect("portable zip").url,
        "https://dl.ferrybeam.com/releases/1.1.0/FerryBeam-1.1.0-portable.zip"
    );
    for platform in ["macos", "android"] {
        let release = manifest.release(&source, platform).expect(platform);
        assert_eq!(release.version, "1.1.0");
        assert!(release.portable.is_none());
    }
    // Recorded, but without a package to download.
    for platform in ["ios", "web", "cli", "linux"] {
        assert!(manifest.release(&source, platform).is_none(), "{platform}");
    }
}

#[test]
fn a_changed_official_manifest_is_refused() {
    let text = String::from_utf8(ENVELOPE.to_vec()).unwrap();
    let changed = text.replacen("1.1.0", "9.9.9", 1);
    assert_ne!(text, changed);
    assert!(verify(changed.as_bytes(), &Source::official()).is_err());
}
