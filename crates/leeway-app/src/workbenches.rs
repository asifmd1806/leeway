//! The workbenches that ship with Leeway: Rust crates compiled into the app, each implementing
//! [`leeway_workbench::Workbench`]. None is installed until the person installs it in Settings or with
//! `leeway workbench install NAME`; installing one writes its skills and instructions into
//! `~/.leeway/workbenches/NAME/` (see [`leeway_workbench::catalog`]).

use leeway_workbench::{Catalog, Workbench};
use std::sync::{Arc, OnceLock};

pub use leeway_workbench::catalog::{List, Row};
pub use leeway_workbench::{Info, Installed};

/// Every workbench that ships with Leeway.
pub fn builtins() -> Vec<Arc<dyn Workbench>> {
    vec![Arc::new(leeway_workbench_dev::Dev), Arc::new(leeway_workbench_protein::Protein)]
}

/// The catalog of installed and shipped workbenches.
pub fn catalog() -> &'static Catalog {
    static CATALOG: OnceLock<Catalog> = OnceLock::new();
    CATALOG.get_or_init(|| Catalog::new(builtins()))
}

/// Settings' list: what is installed, then what ships with Leeway and is not installed.
pub fn list() -> List {
    catalog().list()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_builtin_offers_something() {
        for w in builtins() {
            let info = leeway_workbench::info_of(w.as_ref());
            assert!(!info.panels.is_empty() && !info.starters.is_empty() && !info.tools.is_empty(), "{}", info.name);
            assert!(!w.files().is_empty(), "{}", info.name);
        }
    }
}
