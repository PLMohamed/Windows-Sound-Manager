//! Routing graph persistence.
//!
//! Only stable domain values are stored: route identity, application ID,
//! output device ID, gain, mute, enabled, and the keep-original-output
//! preference. Runtime lifecycle state is never persisted; restored routes
//! start as pending and are reconciled against the live device and session
//! catalog. A route whose device is disconnected stays in the file so it can
//! recover when the device returns.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use wsm_core::RoutingGraph;

use crate::StoreError;
use crate::atomic::write_atomic;

/// Schema version written by this build.
pub const ROUTING_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RoutingFile {
    schema_version: u32,
    #[serde(flatten)]
    graph: RoutingGraph,
}

/// A loaded routing graph together with a user-visible warning when the file
/// was corrupt or written by an unsupported future version.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadedRouting {
    pub graph: RoutingGraph,
    pub warning: Option<String>,
}

/// Reads and writes the routing graph as TOML.
///
/// Writes are atomic: the graph is serialized to a temporary file in the same
/// directory and then renamed over the target, so a crash cannot leave a
/// half-written graph behind.
#[derive(Debug, Clone)]
pub struct RoutingStore {
    path: PathBuf,
}

impl RoutingStore {
    #[must_use]
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// `%APPDATA%\WindowsSoundManager\routes.toml` on Windows, with an XDG
    /// fallback for development on other platforms.
    #[must_use]
    pub fn default_location() -> Self {
        Self::new(default_routing_dir().join("routes.toml"))
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Loads the routing graph.
    ///
    /// A missing file yields an empty graph. Malformed TOML, invalid route
    /// data, and unknown schema versions are reported as errors.
    pub fn load(&self) -> Result<RoutingGraph, StoreError> {
        if !self.path.exists() {
            return Ok(RoutingGraph::default());
        }

        let text = std::fs::read_to_string(&self.path).map_err(|source| StoreError::Read {
            path: self.path.clone(),
            source,
        })?;

        let file: RoutingFile = toml::from_str(&text).map_err(|source| StoreError::Parse {
            path: self.path.clone(),
            source,
        })?;

        if file.schema_version != ROUTING_SCHEMA_VERSION {
            return Err(StoreError::UnsupportedSchema {
                path: self.path.clone(),
                found: file.schema_version,
                supported: ROUTING_SCHEMA_VERSION,
            });
        }

        Ok(file.graph)
    }

    /// Loads the routing graph or falls back to an empty graph with a warning.
    ///
    /// A corrupt or future-version file must never prevent the application
    /// from starting; the returned warning is surfaced in the UI and the file
    /// is left untouched until the next successful save.
    #[must_use]
    pub fn load_or_default(&self) -> LoadedRouting {
        match self.load() {
            Ok(graph) => LoadedRouting {
                graph,
                warning: None,
            },
            Err(error) => LoadedRouting {
                graph: RoutingGraph::default(),
                warning: Some(format!(
                    "Saved routes could not be loaded and were not applied: {error}"
                )),
            },
        }
    }

    /// Writes the routing graph atomically.
    pub fn save(&self, graph: &RoutingGraph) -> Result<(), StoreError> {
        let file = RoutingFile {
            schema_version: ROUTING_SCHEMA_VERSION,
            graph: graph.clone(),
        };
        let text = toml::to_string_pretty(&file)?;
        write_atomic(&self.path, text.as_bytes())
    }
}

fn default_routing_dir() -> PathBuf {
    if let Some(app_data) = std::env::var_os("APPDATA") {
        return PathBuf::from(app_data).join("WindowsSoundManager");
    }
    if let Some(config_home) = std::env::var_os("XDG_CONFIG_HOME") {
        return PathBuf::from(config_home).join("windows-sound-manager");
    }
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home).join(".config/windows-sound-manager");
    }
    PathBuf::from(".")
}

#[cfg(test)]
mod tests {
    use super::{ROUTING_SCHEMA_VERSION, RoutingStore};
    use crate::StoreError;
    use wsm_core::{
        ApplicationId, DeviceId, MuteState, RouteId, RouteLifecycle, RoutingGraph, Volume,
    };

    fn temporary_store() -> RoutingStore {
        use std::sync::atomic::{AtomicU64, Ordering};

        static COUNTER: AtomicU64 = AtomicU64::new(0);

        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let sequence = COUNTER.fetch_add(1, Ordering::Relaxed);
        let directory = format!("wsm-routing-{}-{unique}-{sequence}", std::process::id());
        RoutingStore::new(std::env::temp_dir().join(directory).join("routes.toml"))
    }

    fn sample_graph() -> RoutingGraph {
        let mut graph = RoutingGraph::new();
        let first = graph
            .add(ApplicationId::new(11), DeviceId::new(21))
            .unwrap();
        let second = graph
            .add(ApplicationId::new(11), DeviceId::new(22))
            .unwrap();
        graph.set_gain(first, Volume::new(0.4).unwrap()).unwrap();
        graph.set_muted(second, true).unwrap();
        graph.set_keep_original_output(second, true).unwrap();
        graph.set_enabled(first, false).unwrap();
        graph
    }

    #[test]
    fn missing_file_returns_empty_graph_without_warning() {
        let store = temporary_store();
        let loaded = store.load_or_default();
        assert!(loaded.graph.is_empty());
        assert!(loaded.warning.is_none());
    }

    #[test]
    fn round_trips_routes_and_ignores_runtime_lifecycle() {
        let store = temporary_store();
        let mut graph = sample_graph();
        let active = graph.routes()[0].id;
        graph.set_lifecycle(active, RouteLifecycle::Active).unwrap();

        store.save(&graph).unwrap();
        let loaded = store.load().unwrap();

        assert_eq!(loaded.routes(), graph.routes());
        assert_eq!(loaded.routes()[0].mute, MuteState::Unmuted);
        assert_eq!(loaded.routes()[1].mute, MuteState::Muted);
        assert!(loaded.routes()[1].keep_original_output);
        assert!(!loaded.routes()[0].enabled);
        assert_eq!(
            loaded.lifecycle(active),
            Some(&RouteLifecycle::Pending),
            "saved routes are restored pending, never as active"
        );

        // Route IDs continue after the restored highest ID.
        let mut loaded = loaded;
        assert_eq!(
            loaded
                .add(ApplicationId::new(99), DeviceId::new(1))
                .unwrap(),
            RouteId::new(3)
        );

        let _ = std::fs::remove_dir_all(store.path().parent().unwrap());
    }

    #[test]
    fn keeps_unavailable_routes_in_the_file() {
        let store = temporary_store();
        let mut graph = RoutingGraph::new();
        let route = graph
            .add(ApplicationId::new(4), DeviceId::new(404))
            .unwrap();
        graph
            .set_lifecycle(
                route,
                RouteLifecycle::Unavailable("disconnected".to_owned()),
            )
            .ok();
        // Unavailable -> Pending is the normal restore path; an unavailable
        // route never disappears from the saved graph.
        store.save(&graph).unwrap();

        let loaded = store.load().unwrap();
        assert_eq!(loaded.routes(), graph.routes());
        assert_eq!(loaded.routes()[0].output, DeviceId::new(404));
    }

    #[test]
    fn rejects_unknown_future_schema_versions() {
        let store = temporary_store();
        std::fs::create_dir_all(store.path().parent().unwrap()).unwrap();
        std::fs::write(
            store.path(),
            format!(
                "schema_version = {}\nroutes = []\nnext_route_id = 0\n",
                ROUTING_SCHEMA_VERSION + 1
            ),
        )
        .unwrap();

        assert!(matches!(
            store.load(),
            Err(StoreError::UnsupportedSchema { found, .. }) if found == ROUTING_SCHEMA_VERSION + 1
        ));

        let loaded = store.load_or_default();
        assert!(loaded.graph.is_empty());
        assert!(loaded.warning.is_some());
    }

    #[test]
    fn corrupt_file_falls_back_to_defaults_with_a_warning() {
        let store = temporary_store();
        std::fs::create_dir_all(store.path().parent().unwrap()).unwrap();
        std::fs::write(store.path(), "routes = [not valid toml").unwrap();

        let loaded = store.load_or_default();
        assert!(loaded.graph.is_empty());
        assert!(loaded.warning.is_some());

        // The corrupt file is left alone rather than silently overwritten.
        assert!(store.load().is_err());
        let _ = std::fs::remove_dir_all(store.path().parent().unwrap());
    }

    #[test]
    fn invalid_duplicate_routes_are_rejected_on_load() {
        let store = temporary_store();
        std::fs::create_dir_all(store.path().parent().unwrap()).unwrap();
        std::fs::write(
            store.path(),
            format!(
                "schema_version = {ROUTING_SCHEMA_VERSION}\n\
                 next_route_id = 2\n\
                 [[routes]]\n\
                 id = 1\napplication = 1\noutput = 2\ngain = 1.0\nmute = \"Unmuted\"\nenabled = true\n\
                 [[routes]]\n\
                 id = 2\napplication = 1\noutput = 2\ngain = 1.0\nmute = \"Unmuted\"\nenabled = true\n"
            ),
        )
        .unwrap();

        assert!(store.load().is_err());
        let _ = std::fs::remove_dir_all(store.path().parent().unwrap());
    }

    #[test]
    fn save_is_atomic_and_leaves_no_temporary_file() {
        let store = temporary_store();
        let graph = sample_graph();
        store.save(&graph).unwrap();

        let temporary = store.path().with_file_name("routes.toml.tmp");
        assert!(!temporary.exists());
        assert_eq!(store.load().unwrap().routes(), graph.routes());

        // Overwriting an existing file also succeeds.
        let mut updated = graph;
        let route = updated.routes()[0].id;
        updated.set_gain(route, Volume::new(0.9).unwrap()).unwrap();
        store.save(&updated).unwrap();
        assert_eq!(store.load().unwrap().routes(), updated.routes());

        let _ = std::fs::remove_dir_all(store.path().parent().unwrap());
    }
}
