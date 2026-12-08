//! The settings table and `check` against `fixtures/settings.json`, which the browser
//! mock's copy runs too, so the two cannot drift apart.

use std::collections::BTreeMap;

use sandchart_core::settings::{
    Kind, LEGACY_IMPORTED, LEGACY_KEYS, SETTINGS, check, def, import_legacy, is_reserved,
    module_enabled_key,
};
use serde::Deserialize;
use serde_json::Value;

/// A kind as the fixture writes it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum KindJson {
    Bool,
    Enum(Vec<String>),
    Int {
        min: i64,
        max: i64,
    },
    #[serde(rename_all = "camelCase")]
    Text {
        max_len: u16,
    },
    Color,
}

impl KindJson {
    fn kind(&self) -> Kind {
        match self {
            KindJson::Bool => Kind::Bool,
            KindJson::Enum(options) => {
                let options: Vec<&'static str> = options
                    .iter()
                    .map(|o| &*Box::leak(o.clone().into_boxed_str()))
                    .collect();
                Kind::Enum(Box::leak(options.into_boxed_slice()))
            }
            KindJson::Int { min, max } => Kind::Int {
                min: *min,
                max: *max,
            },
            KindJson::Text { max_len } => Kind::Text { max_len: *max_len },
            KindJson::Color => Kind::Color,
        }
    }
}

#[derive(Deserialize)]
struct KeyRow {
    key: String,
    kind: KindJson,
    default: Value,
}

#[derive(Deserialize)]
struct Case {
    name: String,
    key: String,
    value: Value,
    /// The whole message; absent when the value is accepted.
    error: Option<String>,
}

#[derive(Deserialize)]
struct KindCase {
    name: String,
    kind: KindJson,
    value: Value,
    error: Option<String>,
}

#[derive(Deserialize)]
struct LegacyCase {
    name: String,
    old: BTreeMap<String, String>,
    settings: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Fixture {
    keys: Vec<KeyRow>,
    legacy_keys: Vec<String>,
    cases: Vec<Case>,
    kinds: Vec<KindCase>,
    legacy: Vec<LegacyCase>,
}

fn fixture() -> Fixture {
    serde_json::from_str(include_str!("fixtures/settings.json")).unwrap()
}

#[test]
fn the_table_is_the_fixtures_table() {
    let rows = fixture().keys;
    assert_eq!(rows.len(), SETTINGS.len());
    for (row, d) in rows.iter().zip(SETTINGS) {
        assert_eq!(row.key, d.key);
        assert_eq!(row.kind.kind(), d.kind, "{}", d.key);
        assert_eq!(row.default, d.default_value(), "{}", d.key);
    }
    assert_eq!(fixture().legacy_keys, LEGACY_KEYS);
}

#[test]
fn every_default_fits_its_kind_and_keys_are_unique() {
    for (i, d) in SETTINGS.iter().enumerate() {
        let parsed: Value = serde_json::from_str(d.default).expect(d.key);
        assert_eq!(check(d.key, &parsed), Ok(()), "{}", d.key);
        assert!(SETTINGS[..i].iter().all(|o| o.key != d.key), "{}", d.key);
    }
    assert!(def(LEGACY_IMPORTED).is_some());
}

#[test]
fn fixture_values_are_checked() {
    let cases = fixture().cases;
    assert!(cases.len() >= 20);
    for c in cases {
        assert_eq!(check(&c.key, &c.value).err(), c.error, "{}", c.name);
    }
}

#[test]
fn fixture_kinds_are_checked() {
    let cases = fixture().kinds;
    assert!(cases.len() >= 20);
    for c in cases {
        assert_eq!(
            c.kind.kind().check("x.y", &c.value).err(),
            c.error,
            "{}",
            c.name
        );
    }
}

#[test]
fn legacy_preferences_become_settings() {
    let cases = fixture().legacy;
    assert!(cases.len() >= 5);
    for c in cases {
        let got: BTreeMap<String, Value> = import_legacy(|k| c.old.get(k).cloned())
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .collect();
        assert_eq!(got, c.settings, "{}", c.name);
        for (key, value) in &got {
            assert_eq!(check(key, value), Ok(()), "{}: {key}", c.name);
        }
    }
}

#[test]
fn module_and_meta_keys_are_reserved() {
    assert_eq!(module_enabled_key("binance"), "module.binance.enabled");
    assert!(is_reserved("module.binance.enabled"));
    assert!(is_reserved(LEGACY_IMPORTED));
    assert!(!is_reserved("appearance.theme"));
    assert!(!is_reserved("modules"));
}

#[test]
fn timeframe_codes_are_the_timeframes() {
    let codes: Vec<&str> = sandchart_core::Timeframe::ALL
        .iter()
        .map(|tf| tf.code())
        .collect();
    assert_eq!(codes, sandchart_core::settings::TIMEFRAMES);
}
