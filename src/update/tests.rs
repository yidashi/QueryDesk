use super::*;
use std::io::Cursor;
const DATA: &[u8] = b"package";
fn fixture(tag: &str, kind: Package) -> Release {
    let name = format!(
        "QueryDesk-{}-{}",
        tag.trim_start_matches('v'),
        kind.suffix()
    );
    serde_json::from_value(serde_json::json!({
        "tag_name":tag,"prerelease":false,"draft":false,
        "assets":[{"name":name,"size":DATA.len(),"state":"uploaded",
        "digest":format!("sha256:{}",hex::encode(Sha256::digest(DATA)))}]
    }))
    .unwrap()
}
#[test]
fn only_newer_stable_versions_and_the_exact_package() {
    for kind in [
        Package::Setup,
        Package::Portable,
        Package::MacArm,
        Package::MacIntel,
    ] {
        let r = fixture("v0.20.10", kind);
        let offer = r.select("0.20.9", kind).unwrap().unwrap();
        assert!(
            offer
                .url()
                .ends_with(&format!("/v0.20.10/QueryDesk-0.20.10-{}", kind.suffix()))
        );
        assert!(r.select("0.20.10", kind).unwrap().is_none());
        assert!(r.select("0.21.0", kind).unwrap().is_none());
    }
    let mut r = fixture("v0.21.0", Package::MacIntel);
    assert!(r.select("0.20.0", Package::MacArm).is_err());
    r.draft = true;
    assert!(r.select("0.20.0", Package::MacIntel).is_err());
    r.draft = false;
    r.prerelease = true;
    assert!(r.select("0.20.0", Package::MacIntel).is_err());
    for tag in [
        "v1.0.0-beta.1",
        "v1.1.0/../../other",
        "x1.0.0",
        "v1.2.3+local",
    ] {
        assert!(
            fixture(tag, Package::Setup)
                .select("0.20.0", Package::Setup)
                .is_err()
        );
    }
}

#[test]
fn corrupt_truncated_oversize_or_cancelled_downloads_are_rejected() {
    let mut r = fixture("v1.0.0", Package::Portable);
    let asset = r.select("0.9.0", Package::Portable).unwrap().unwrap();
    let check = |data: &[u8], cancel: bool| {
        let mut buf = Vec::new();
        verified_copy(Cursor::new(data), &mut buf, &asset, |_| !cancel).map(|_| buf)
    };
    assert_eq!(check(DATA, false).unwrap(), DATA);
    for bytes in [&b"corrupt"[..], b"pkg", b"package+extra"] {
        assert!(check(bytes, false).is_err());
    }
    assert!(check(DATA, true).is_err());
    r.assets[0].digest = None;
    assert!(r.select("0.9.0", Package::Portable).is_err());
}

#[test]
#[ignore = "Reads public GitHub releases without installing anything"]
fn live_release() {
    let release = latest().unwrap();
    let package = release.select("0.0.0", Package::Portable).unwrap().unwrap();
    let mut file = tempfile::tempfile().unwrap();
    package.fetch(&mut file, |_| true).unwrap();
    assert_eq!(file.metadata().unwrap().len(), package.size);
    println!("Verified {}", package.name);
}
