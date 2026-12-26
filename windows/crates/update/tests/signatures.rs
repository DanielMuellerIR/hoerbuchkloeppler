use hbk_update::Config;
use serde_json::Value;

const FEED: &str = "https://updates.example.test/private/feed.json";
const PACKAGE: &[u8] = include_bytes!("signed-fixture.zip");

fn fixtures() -> Value {
    serde_json::from_str(include_str!("signed-fixtures.json")).unwrap()
}

fn config(fixture: &Value, key: &str) -> Config {
    Config::new(FEED, fixture[key].as_str().unwrap()).unwrap()
}

fn manifest(fixture: &Value, name: &str) -> Vec<u8> {
    serde_json::to_vec(&fixture[name]).unwrap()
}

#[test]
fn accepts_signed_newer_offer_and_package() {
    let fixture = fixtures();
    let config = config(&fixture, "key");
    let offer = config
        .verify_feed(&manifest(&fixture, "valid"), "0.0.1")
        .unwrap()
        .unwrap();
    assert_eq!(offer.version(), "0.0.2");
    assert_eq!(offer.notes(), "Synthetische Updateprobe");
    assert_eq!(offer.size(), PACKAGE.len() as u64);
    config.verify_package(&offer, PACKAGE).unwrap();
}

#[test]
fn ignores_same_version_and_downgrade() {
    let fixture = fixtures();
    let config = config(&fixture, "key");
    for current in ["0.0.2", "0.0.3"] {
        assert!(config
            .verify_feed(&manifest(&fixture, "valid"), current)
            .unwrap()
            .is_none());
    }
}

#[test]
fn rejects_modified_manifest_and_wrong_public_key() {
    let mut fixture = fixtures();
    assert!(config(&fixture, "wrong_key")
        .verify_feed(&manifest(&fixture, "valid"), "0.0.1")
        .is_err());
    let payload = fixture["valid"]["payload"]
        .as_str()
        .unwrap()
        .replace("Updateprobe", "Änderung");
    fixture["valid"]["payload"] = payload.into();
    assert!(config(&fixture, "key")
        .verify_feed(&manifest(&fixture, "valid"), "0.0.1")
        .is_err());
}

#[test]
fn rejects_signed_manifest_for_another_architecture_channel_or_origin() {
    let fixture = fixtures();
    let config = config(&fixture, "key");
    for name in ["wrong_arch", "wrong_channel", "wrong_origin"] {
        assert!(
            config
                .verify_feed(&manifest(&fixture, name), "0.0.1")
                .is_err(),
            "{name}"
        );
    }
}

#[test]
fn rejects_modified_truncated_oversize_or_incorrectly_signed_package() {
    let fixture = fixtures();
    let config = config(&fixture, "key");
    let offer = config
        .verify_feed(&manifest(&fixture, "valid"), "0.0.1")
        .unwrap()
        .unwrap();
    let mut corrupt = PACKAGE.to_vec();
    corrupt[0] ^= 1;
    assert!(config.verify_package(&offer, corrupt.as_slice()).is_err());
    assert!(config.verify_package(&offer, &PACKAGE[1..]).is_err());
    corrupt.push(0);
    assert!(config.verify_package(&offer, corrupt.as_slice()).is_err());
    let offer = config
        .verify_feed(&manifest(&fixture, "wrong_signature"), "0.0.1")
        .unwrap()
        .unwrap();
    assert!(config.verify_package(&offer, PACKAGE).is_err());
}
