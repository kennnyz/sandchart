//! What a module is (ADR 0012): a static description of the hosts it contacts and the
//! sources it provides. The registry of the app's modules is in `sandchart-data`; a
//! module's code is always compiled in, and a module that is off contacts nothing.

use serde::Serialize;

/// One module of the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModuleDef {
    /// Stable id, `[a-z][a-z0-9_]{1,31}`, never reused: `binance`, `updates`.
    pub id: &'static str,
    /// Raised when a host is added (name, port or scheme), never when one is removed.
    pub rev: u16,
    pub switch: Switch,
    pub hosts: &'static [Host],
    /// The [`InstrumentId::source`](crate::InstrumentId) values this module serves.
    pub sources: &'static [&'static str],
}

/// Whether the user can turn a module on and off, and what it is before they do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Switch {
    /// Always on.
    Fixed,
    /// On until turned off.
    DefaultOn,
    /// Off until turned on.
    OptIn,
}

/// A host a module contacts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Host {
    pub scheme: Scheme,
    /// The host name, for example `data-api.binance.vision`. A name that starts with
    /// `*.` stands for every host under the rest of it.
    pub name: &'static str,
    pub port: u16,
    pub role: Role,
    /// What it is contacted for; the UI shows the string `host.purpose.<purpose>`.
    pub purpose: &'static str,
}

/// `Http` and `Ws` exist for tests against local servers; a module of the registry uses
/// `Https` and `Wss` only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Scheme {
    Https,
    Wss,
    Http,
    Ws,
}

impl Scheme {
    /// The scheme as a URL writes it.
    pub fn as_str(self) -> &'static str {
        match self {
            Scheme::Https => "https",
            Scheme::Wss => "wss",
            Scheme::Http => "http",
            Scheme::Ws => "ws",
        }
    }

    /// The scheme of a URL, if it is one a module may use.
    pub fn parse(scheme: &str) -> Option<Scheme> {
        match scheme {
            "https" => Some(Scheme::Https),
            "wss" => Some(Scheme::Wss),
            "http" => Some(Scheme::Http),
            "ws" => Some(Scheme::Ws),
            _ => None,
        }
    }
}

/// When a host is contacted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Whenever the module is on.
    Primary,
    /// Only when the primary host does not work.
    Fallback,
    /// Only when the user asks for something.
    OnDemand,
}

impl ModuleDef {
    /// Whether the module is on, given the stored value of its
    /// [`module_enabled_key`](crate::settings::module_enabled_key), if any. A fixed module
    /// is on whatever is stored.
    pub fn enabled(&self, stored: Option<bool>) -> bool {
        match self.switch {
            Switch::Fixed => true,
            Switch::DefaultOn => stored.unwrap_or(true),
            Switch::OptIn => stored.unwrap_or(false),
        }
    }
}

/// Whether `id` is a well-formed module id.
pub fn valid_id(id: &str) -> bool {
    let mut chars = id.chars();
    (2..=32).contains(&id.len())
        && chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn module(switch: Switch) -> ModuleDef {
        ModuleDef {
            id: "test",
            rev: 1,
            switch,
            hosts: &[],
            sources: &[],
        }
    }

    #[test]
    fn the_switch_decides_what_no_stored_value_means() {
        assert!(module(Switch::Fixed).enabled(None));
        assert!(module(Switch::Fixed).enabled(Some(false)));
        assert!(module(Switch::DefaultOn).enabled(None));
        assert!(!module(Switch::DefaultOn).enabled(Some(false)));
        assert!(!module(Switch::OptIn).enabled(None));
        assert!(module(Switch::OptIn).enabled(Some(true)));
    }

    #[test]
    fn ids_are_lower_case_words() {
        for ok in ["binance", "updates", "ab", "okx_spot2"] {
            assert!(valid_id(ok), "{ok}");
        }
        for bad in [
            "",
            "a",
            "Binance",
            "2fa",
            "_x",
            "a-b",
            "a.b",
            &"a".repeat(33),
        ] {
            assert!(!valid_id(bad), "{bad}");
        }
    }
}
