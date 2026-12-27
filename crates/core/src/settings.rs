//! The app's settings: every key with its kind and default, and the check of a value
//! (ADR 0012). No I/O: the store keeps the values, the engine reads and writes them.
//!
//! A value is JSON. Only values the user chose are stored; a key without a stored value
//! has its default from [`SETTINGS`].

use serde_json::Value;

/// What a setting's value may be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Bool,
    /// One of these strings.
    Enum(&'static [&'static str]),
    /// A whole number from `min` to `max`, both included.
    Int {
        min: i64,
        max: i64,
    },
    /// Any string of at most `max_len` characters.
    Text {
        max_len: u16,
    },
    /// Exactly `#RRGGBB` with upper-case hex digits.
    Color,
}

/// One setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettingDef {
    /// For example `appearance.theme`.
    pub key: &'static str,
    pub kind: Kind,
    /// The default as JSON text: `"\"dark\""`, `"true"`.
    pub default: &'static str,
}

/// Set once the old `localStorage` preferences were imported. Not shown in the settings.
pub const LEGACY_IMPORTED: &str = "meta.legacyImported";

/// The timeframe codes, as `Timeframe::code` gives them (a test keeps them equal).
pub const TIMEFRAMES: &[&str] = &[
    "1m", "3m", "5m", "15m", "30m", "1h", "2h", "4h", "6h", "8h", "12h", "1d", "3d", "1w", "1M",
];

/// Every setting of the app. Whether a module is on is not in this list: it is the key
/// [`module_enabled_key`], a bool whose default comes from the module's switch.
pub const SETTINGS: &[SettingDef] = &[
    SettingDef {
        key: "appearance.theme",
        kind: Kind::Enum(&["dark", "light"]),
        default: "\"dark\"",
    },
    SettingDef {
        key: "appearance.language",
        kind: Kind::Enum(&["auto", "en", "ru"]),
        default: "\"auto\"",
    },
    SettingDef {
        key: "appearance.candles",
        kind: Kind::Enum(&["mono", "classic", "safe"]),
        default: "\"mono\"",
    },
    SettingDef {
        key: "layout.watchlistVisible",
        kind: Kind::Bool,
        default: "true",
    },
    SettingDef {
        key: "chart.magnet",
        kind: Kind::Bool,
        default: "false",
    },
    SettingDef {
        key: "chart.type",
        kind: Kind::Enum(&["candles", "bars", "line", "area", "heikin"]),
        default: "\"candles\"",
    },
    SettingDef {
        key: "chart.heikinNoticeSeen",
        kind: Kind::Bool,
        default: "false",
    },
    SettingDef {
        key: "chart.volumeMode",
        kind: Kind::Enum(&["overlay", "pane", "hidden"]),
        default: "\"overlay\"",
    },
    SettingDef {
        key: "chart.logScale",
        kind: Kind::Bool,
        default: "false",
    },
    SettingDef {
        key: "chart.countdown",
        kind: Kind::Bool,
        default: "true",
    },
    SettingDef {
        key: "chart.restoreLast",
        kind: Kind::Bool,
        default: "true",
    },
    SettingDef {
        key: "chart.lastInstrument",
        kind: Kind::Text { max_len: 80 },
        default: "\"\"",
    },
    SettingDef {
        key: "chart.lastTimeframe",
        kind: Kind::Enum(TIMEFRAMES),
        default: "\"1h\"",
    },
    SettingDef {
        key: "chart.typeToSearch",
        kind: Kind::Bool,
        default: "true",
    },
    SettingDef {
        key: "chart.snapshotMark",
        kind: Kind::Bool,
        default: "true",
    },
    SettingDef {
        key: "chart.snapshotAlerts",
        kind: Kind::Bool,
        default: "false",
    },
    SettingDef {
        key: "chart.legendPrices",
        kind: Kind::Bool,
        default: "true",
    },
    SettingDef {
        key: "chart.legendIndicatorValues",
        kind: Kind::Bool,
        default: "true",
    },
    SettingDef {
        key: "replay.qtyMode",
        kind: Kind::Enum(&["qty", "quote"]),
        default: "\"qty\"",
    },
    SettingDef {
        key: "replay.resultsCollapsed",
        kind: Kind::Bool,
        default: "false",
    },
    SettingDef {
        key: "replay.closedTradesShown",
        kind: Kind::Bool,
        default: "true",
    },
    // The last tool picked in each group of the drawing toolbar; not shown in the settings.
    SettingDef {
        key: "toolbar.linesTool",
        kind: Kind::Enum(&[
            "trend", "ray", "extended", "hline", "hray", "vline", "channel",
        ]),
        default: "\"trend\"",
    },
    SettingDef {
        key: "toolbar.positionsTool",
        kind: Kind::Enum(&["long", "short"]),
        default: "\"long\"",
    },
    SettingDef {
        key: "toolbar.notesTool",
        kind: Kind::Enum(&["text", "arrow", "note", "brush"]),
        default: "\"text\"",
    },
    // A sound when an alert fires, in the app's window.
    SettingDef {
        key: "alerts.sound",
        kind: Kind::Bool,
        default: "true",
    },
    // Its volume in percent; the system volume applies on top.
    SettingDef {
        key: "alerts.volume",
        kind: Kind::Int { min: 0, max: 100 },
        default: "70",
    },
    // The hint on a linear sloped line shown on the log scale (ADR 0015); off once answered.
    SettingDef {
        key: "hints.logLine",
        kind: Kind::Bool,
        default: "true",
    },
    SettingDef {
        key: "updates.auto",
        kind: Kind::Bool,
        default: "true",
    },
    SettingDef {
        key: LEGACY_IMPORTED,
        kind: Kind::Bool,
        default: "false",
    },
];

impl SettingDef {
    /// The default as a JSON value.
    pub fn default_value(&self) -> Value {
        // A test parses every default of the table.
        serde_json::from_str(self.default).unwrap_or(Value::Null)
    }
}

impl Kind {
    /// `Ok` when `value` fits; the message names `key` and what is allowed.
    pub fn check(&self, key: &str, value: &Value) -> Result<(), String> {
        let fits = match self {
            Kind::Bool => value.is_boolean(),
            Kind::Enum(options) => value.as_str().is_some_and(|s| options.contains(&s)),
            Kind::Int { min, max } => value.as_i64().is_some_and(|n| (*min..=*max).contains(&n)),
            Kind::Text { max_len } => value
                .as_str()
                .is_some_and(|s| s.chars().count() <= usize::from(*max_len)),
            Kind::Color => value.as_str().is_some_and(is_color),
        };
        if fits {
            return Ok(());
        }
        let allowed = match self {
            Kind::Bool => "true or false".to_owned(),
            Kind::Enum(options) => {
                let quoted: Vec<String> = options.iter().map(|o| format!("{o:?}")).collect();
                format!("one of {}", quoted.join(", "))
            }
            Kind::Int { min, max } => format!("a whole number from {min} to {max}"),
            Kind::Text { max_len } => format!("text of at most {max_len} characters"),
            Kind::Color => "a color as #RRGGBB with upper-case letters".to_owned(),
        };
        Err(format!("the setting {key:?} must be {allowed}"))
    }
}

fn is_color(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 7
        && b[0] == b'#'
        && b[1..]
            .iter()
            .all(|c| c.is_ascii_digit() || (b'A'..=b'F').contains(c))
}

/// The setting named `key`, if it is in [`SETTINGS`].
pub fn def(key: &str) -> Option<&'static SettingDef> {
    SETTINGS.iter().find(|d| d.key == key)
}

/// The key that says whether module `id` is on.
pub fn module_enabled_key(id: &str) -> String {
    format!("module.{id}.enabled")
}

/// Ревизия списка адресов модуля, с которой согласился пользователь.
pub fn module_consent_key(id: &str) -> String {
    format!("module.{id}.consentRev")
}

/// Whether only the engine may write `key`: a module's state changes through the module
/// switch and the `meta.` keys are the engine's own.
pub fn is_reserved(key: &str) -> bool {
    key.starts_with("module.") || key.starts_with("meta.")
}

/// `Ok` when `value` fits the kind of `key`; the message names the key and what is allowed.
pub fn check(key: &str, value: &Value) -> Result<(), String> {
    match def(key) {
        Some(d) => d.kind.check(key, value),
        None => Err(format!("unknown setting {key:?}")),
    }
}

/// The settings that the old `localStorage` preferences of 0.7 stand for. `old` gives the
/// stored string of a `localStorage` key, if any. A value that says nothing else than the
/// default, or that is not one the old code wrote, gives no setting.
pub fn import_legacy(old: impl Fn(&str) -> Option<String>) -> Vec<(&'static str, Value)> {
    let mut out = Vec::new();
    let mut take = |old_key: &str, key: &'static str, map: &[(&str, Value)]| {
        let Some(stored) = old(old_key) else { return };
        if let Some((_, value)) = map.iter().find(|(s, _)| *s == stored) {
            out.push((key, value.clone()));
        }
    };
    take(
        "sandchart.theme",
        "appearance.theme",
        &[("light", "light".into())],
    );
    take(
        "sandchart.lang",
        "appearance.language",
        &[("en", "en".into()), ("ru", "ru".into())],
    );
    take(
        "sandchart.watchlist.visible",
        "layout.watchlistVisible",
        &[("0", false.into())],
    );
    take(
        "sandchart.drawings.magnet",
        "chart.magnet",
        &[("1", true.into()), ("0", false.into())],
    );
    take(
        "sandchart.replay.qtyMode",
        "replay.qtyMode",
        &[("quote", "quote".into())],
    );
    take(
        "sandchart.replay.resultsCollapsed",
        "replay.resultsCollapsed",
        &[("1", true.into())],
    );
    take(
        "sandchart.updates.auto",
        "updates.auto",
        &[("0", false.into())],
    );
    out
}

/// The `localStorage` keys [`import_legacy`] reads.
pub const LEGACY_KEYS: [&str; 7] = [
    "sandchart.theme",
    "sandchart.lang",
    "sandchart.watchlist.visible",
    "sandchart.drawings.magnet",
    "sandchart.replay.qtyMode",
    "sandchart.replay.resultsCollapsed",
    "sandchart.updates.auto",
];
