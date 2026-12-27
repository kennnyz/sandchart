//! The registry of the app's modules (ADR 0012).
//!
//! To add a module: describe it next to its code (`MODULE` in the provider's folder), add
//! it to [`REGISTRY`] and to [`providers`], add its strings to the UI, update the snapshot
//! `tests/fixtures/modules.json` and list its hosts in the README. The tests in
//! `tests/modules.rs` fail until all of that agrees.

use std::sync::Arc;

use sandchart_core::module::{Host, ModuleDef, Role, Scheme, Switch};

use crate::net::{Endpoint, HostGate};
use crate::{Binance, Lighter, Provider, binance, lighter};

/// The update check and download. The updater plugin has its own HTTP client; the app
/// gives it a redirect policy backed by the gate and checks its URLs before use. GitHub
/// serves release files from a host under `githubusercontent.com` and has changed which
/// one before; an installed copy that refused the new one could never update itself, and
/// the update's signature protects the file whatever host serves it.
pub const UPDATES: ModuleDef = ModuleDef {
    id: "updates",
    rev: 1,
    switch: Switch::Fixed,
    hosts: &[
        Host {
            scheme: Scheme::Https,
            name: "github.com",
            port: 443,
            role: Role::Primary,
            purpose: "update_check",
        },
        Host {
            scheme: Scheme::Https,
            name: "*.githubusercontent.com",
            port: 443,
            role: Role::OnDemand,
            purpose: "update_file",
        },
    ],
    sources: &[],
};

/// Every module of the app.
pub const REGISTRY: &[&ModuleDef] = &[&binance::MODULE, &lighter::MODULE, &UPDATES];

/// The module with this id.
pub fn module(id: &str) -> Option<&'static ModuleDef> {
    REGISTRY.iter().copied().find(|m| m.id == id)
}

/// The module that serves `source`, if any does (CSV is no module's).
pub fn of_source(source: &str) -> Option<&'static ModuleDef> {
    REGISTRY
        .iter()
        .copied()
        .find(|m| m.sources.contains(&source))
}

/// The endpoints `modules` may contact: what the gate holds while they are on.
pub fn endpoints<'a>(
    modules: impl IntoIterator<Item = &'a ModuleDef>,
) -> impl Iterator<Item = Endpoint> {
    modules
        .into_iter()
        .flat_map(|m| m.hosts.iter().map(Endpoint::from))
}

/// The providers of module `id`, behind `gate`: one per source of the module. Built when
/// the module is turned on and dropped when it is turned off.
pub fn providers(id: &str, gate: &Arc<HostGate>) -> Vec<Arc<dyn Provider>> {
    match id {
        "binance" => vec![Arc::new(Binance::behind(Arc::clone(gate)))],
        "lighter" => vec![Arc::new(Lighter::behind(Arc::clone(gate)))],
        _ => vec![],
    }
}
