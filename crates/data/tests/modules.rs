//! The module registry: its own rules, the snapshot fixture, and the promise of the
//! README's "Privacy and network" section, which lists the hosts of every module.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use sandchart_core::module::{Role, Scheme, Switch, valid_id};
use sandchart_data::modules::{REGISTRY, endpoints, module, of_source, providers};
use sandchart_data::{HostGate, ProviderError};
use serde_json::Value;
use url::Url;

const README: &str = include_str!("../../../README.md");
const TAURI_CONF: &str = include_str!("../../../app/src-tauri/tauri.conf.json");

fn snapshot() -> Value {
    serde_json::from_str(include_str!("fixtures/modules.json")).unwrap()
}

/// A gate that holds the hosts of every module.
fn gate() -> HostGate {
    HostGate::new(endpoints(REGISTRY.iter().copied()))
}

#[test]
fn ids_and_sources_are_well_formed_and_unique() {
    let mut ids = BTreeSet::new();
    let mut sources = BTreeSet::new();
    for m in REGISTRY {
        assert!(valid_id(m.id), "{}", m.id);
        assert!(ids.insert(m.id), "module id {} is used twice", m.id);
        assert!(m.rev >= 1, "{}", m.id);
        for source in m.sources {
            assert!(sources.insert(*source), "source {source} has two modules");
            assert_eq!(of_source(source).map(|m| m.id), Some(m.id));
        }
        assert_eq!(module(m.id).map(|found| found.id), Some(m.id));
    }
    assert_eq!(of_source("csv"), None);
    assert_eq!(module("nothing"), None);
}

#[test]
fn hosts_are_tls_only_and_listed_once() {
    for m in REGISTRY {
        let mut seen = BTreeSet::new();
        for h in m.hosts {
            assert!(
                matches!(h.scheme, Scheme::Https | Scheme::Wss),
                "{}: {} is not https or wss",
                m.id,
                h.name
            );
            assert!(h.port != 0 && !h.name.is_empty() && !h.purpose.is_empty());
            assert_eq!(h.name, h.name.to_ascii_lowercase());
            assert!(
                seen.insert((h.scheme.as_str(), h.name, h.port)),
                "{}: {} is listed twice",
                m.id,
                h.name
            );
            // Any host under a name is allowed for the update files only; see `UPDATES`.
            assert!(!h.name.contains('*') || m.id == "updates", "{}", h.name);
        }
        // A module that contacts hosts has at least one it uses without being asked twice.
        assert!(
            m.hosts.is_empty() || m.hosts.iter().any(|h| h.role == Role::Primary),
            "{}",
            m.id
        );
    }
}

/// The hosts of a module that is not opt-in are accepted with the install. So that this
/// stays the exception, every module added later is opt-in.
#[test]
fn only_binance_and_updates_are_not_opt_in() {
    let not_opt_in: Vec<&str> = REGISTRY
        .iter()
        .filter(|m| m.switch != Switch::OptIn)
        .map(|m| m.id)
        .collect();
    assert_eq!(not_opt_in, ["binance", "updates"]);
}

#[test]
fn the_registry_is_the_snapshot() {
    let snapshot = snapshot();
    assert_eq!(
        serde_json::to_value(REGISTRY).unwrap(),
        snapshot["modules"],
        "REGISTRY changed: update crates/data/tests/fixtures/modules.json, the mock's copy \
         and the README"
    );
    let by_rev: BTreeMap<String, BTreeMap<String, Vec<String>>> =
        serde_json::from_value(snapshot["hostsByRev"].clone()).unwrap();
    assert_eq!(by_rev.len(), REGISTRY.len());
    for m in REGISTRY {
        let revs = &by_rev[m.id];
        let numbers: Vec<String> = (1..=m.rev).map(|r| r.to_string()).collect();
        assert_eq!(
            revs.keys().cloned().collect::<BTreeSet<_>>(),
            numbers.iter().cloned().collect::<BTreeSet<_>>(),
            "{}: one entry per revision",
            m.id
        );
        let now: Vec<String> = m
            .hosts
            .iter()
            .map(|h| format!("{}://{}:{}", h.scheme.as_str(), h.name, h.port))
            .collect();
        assert_eq!(
            revs[&m.rev.to_string()],
            now,
            "{}: a host was added or changed without a new revision",
            m.id
        );
    }
}

/// Backticked words of the README section that are host names: dotted lower-case names
/// that are not file names.
fn readme_hosts() -> BTreeSet<String> {
    let start = README
        .find("## Privacy and network")
        .expect("the section exists");
    let section = &README[start + 3..];
    let section = &section[..section.find("\n## ").unwrap_or(section.len())];
    let is_host = |word: &str| {
        let name = word.strip_prefix("*.").unwrap_or(word);
        let labels: Vec<&str> = name.split('.').collect();
        labels.len() >= 2
            && labels.iter().all(|l| {
                !l.is_empty()
                    && l.chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
            })
            && !["json", "replay", "db", "md", "toml"].contains(labels.last().unwrap())
    };
    section
        .split('`')
        .skip(1)
        .step_by(2)
        .filter(|w| is_host(w))
        .map(str::to_owned)
        .collect()
}

#[test]
fn the_readme_lists_exactly_the_hosts_of_the_registry() {
    let listed = readme_hosts();
    let registry: BTreeSet<String> = REGISTRY
        .iter()
        .flat_map(|m| m.hosts.iter().map(|h| h.name.to_owned()))
        .collect();
    for name in &registry {
        assert!(
            listed.contains(name),
            "{name} is a module's host that the README's \"Privacy and network\" does not list"
        );
    }
    // The README may name an example of a host a module covers with a star, nothing else.
    let gate = gate();
    for name in listed.difference(&registry) {
        let url = Url::parse(&format!("https://{name}/")).unwrap();
        assert_eq!(
            gate.check(&url),
            Ok(()),
            "the README lists {name}, which no module contacts"
        );
    }
}

#[test]
fn the_update_endpoint_of_the_app_is_a_host_of_the_updates_module() {
    let conf: Value = serde_json::from_str(TAURI_CONF).unwrap();
    let endpoints_conf = conf["plugins"]["updater"]["endpoints"].as_array().unwrap();
    assert!(!endpoints_conf.is_empty());
    let updates = HostGate::new(endpoints([module("updates").unwrap()]));
    for endpoint in endpoints_conf {
        let url = Url::parse(endpoint.as_str().unwrap()).unwrap();
        assert_eq!(updates.check(&url), Ok(()), "{url}");
    }
    // Where GitHub serves release files from today, and a name it may move them to.
    for file_host in [
        "https://release-assets.githubusercontent.com/x",
        "https://objects.githubusercontent.com/x",
    ] {
        assert_eq!(updates.check(&Url::parse(file_host).unwrap()), Ok(()));
    }
    for other in [
        "https://githubusercontent.com.evil.com/x",
        "https://api.binance.com/x",
        "http://github.com/x",
    ] {
        assert!(
            matches!(
                updates.check(&Url::parse(other).unwrap()),
                Err(ProviderError::HostNotAllowed { .. })
            ),
            "{other}"
        );
    }
}

#[test]
fn a_module_builds_one_provider_per_source() {
    let gate = Arc::new(gate());
    for m in REGISTRY {
        let built: Vec<String> = providers(m.id, &gate)
            .iter()
            .map(|p| p.source().to_owned())
            .collect();
        assert_eq!(built, m.sources, "{}", m.id);
    }
    assert!(providers("nothing", &gate).is_empty());
}
