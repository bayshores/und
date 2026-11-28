//! Sorts files into architecture layers ("UI Layer", "Data Layer", ...) by
//! looking at folder names. No AI involved.
//!
//! The name patterns are ported from Understand-Anything's
//! `layer-detector.ts` (MIT).

use crate::lang::is_test_path;
use crate::model::NodeKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layer {
    /// Short id used in URLs, e.g. `ui`.
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    /// Folder names that put a file in this layer. A trailing `s` is also
    /// accepted (`component` matches `components`).
    patterns: &'static [&'static str],
}

/// Listed top to bottom in the order they are drawn: the parts closest to
/// the user first, the foundations last.
pub const LAYERS: &[Layer] = &[
    Layer {
        id: "ui",
        name: "UI Layer",
        description: "User interface components and views",
        patterns: &[
            "component",
            "view",
            "page",
            "screen",
            "layout",
            "widget",
            "ui",
        ],
    },
    Layer {
        id: "api",
        name: "API Layer",
        description: "HTTP endpoints, route handlers, and API controllers",
        patterns: &[
            "routes",
            "route",
            "controller",
            "handler",
            "endpoint",
            "api",
        ],
    },
    Layer {
        id: "middleware",
        name: "Middleware Layer",
        description: "Request/response middleware and interceptors",
        patterns: &["middleware", "interceptor", "guard", "filter", "pipe"],
    },
    Layer {
        id: "service",
        name: "Service Layer",
        description: "Business logic and application services",
        patterns: &["service", "usecase", "use-case", "business"],
    },
    Layer {
        id: "background",
        name: "Background Tasks",
        description: "Background workers, job processors, and scheduled tasks",
        patterns: &[
            "worker",
            "job",
            "queue",
            "cron",
            "consumer",
            "processor",
            "scheduler",
            "background",
        ],
    },
    Layer {
        id: "external",
        name: "External Services",
        description: "External service integrations, SDKs, and third-party adapters",
        patterns: &[
            "client",
            "integration",
            "external",
            "sdk",
            "vendor",
            "adapter",
        ],
    },
    Layer {
        id: "data",
        name: "Data Layer",
        description: "Data models, database access, and persistence",
        patterns: &[
            "model",
            "entity",
            "schema",
            "database",
            "db",
            "migration",
            "repository",
            "repo",
        ],
    },
    Layer {
        id: "core",
        name: "Core",
        description: "Core application files",
        patterns: &[],
    },
    Layer {
        id: "utility",
        name: "Utility Layer",
        description: "Shared utilities, helpers, and common libraries",
        patterns: &["util", "helper", "lib", "common", "shared"],
    },
    Layer {
        id: "config",
        name: "Configuration",
        description: "Application configuration and environment settings",
        patterns: &["config", "setting", "env"],
    },
    Layer {
        id: "test",
        name: "Tests",
        description: "Test files and test utilities",
        patterns: &[],
    },
    Layer {
        id: "docs",
        name: "Documentation",
        description: "Documents such as README files",
        patterns: &[],
    },
];

pub fn layer_by_id(id: &str) -> Option<&'static Layer> {
    LAYERS.iter().find(|layer| layer.id == id)
}

fn fixed(id: &str) -> &'static Layer {
    layer_by_id(id).expect("this layer id is in the LAYERS list")
}

/// The layer of one file.
pub fn layer_of(path: &str, kind: NodeKind) -> &'static Layer {
    if is_test_path(path) {
        return fixed("test");
    }
    match kind {
        NodeKind::Document => return fixed("docs"),
        NodeKind::Config => return fixed("config"),
        _ => {}
    }

    // Look at the folders from the deepest one upward, so that
    // `services/payments/models/card.ts` is Data, not Service.
    let lower = path.to_ascii_lowercase();
    let mut folders: Vec<&str> = lower.split('/').collect();
    folders.pop(); // the file name itself
    for folder in folders.iter().rev() {
        for layer in LAYERS {
            let matches = layer
                .patterns
                .iter()
                .any(|pattern| folder == pattern || folder.strip_suffix('s') == Some(pattern));
            if matches {
                return layer;
            }
        }
    }
    fixed("core")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_names_decide_the_layer() {
        let layer = |path| layer_of(path, NodeKind::File).id;
        assert_eq!(layer("src/components/Button.tsx"), "ui");
        assert_eq!(layer("src/api/users.ts"), "api");
        assert_eq!(layer("src/services/payments/models/card.ts"), "data");
        assert_eq!(layer("src/utils/date.ts"), "utility");
        assert_eq!(layer("src/main.ts"), "core");
        assert_eq!(layer("src/components/Button.test.tsx"), "test");
        assert_eq!(layer_of("README.md", NodeKind::Document).id, "docs");
        assert_eq!(layer_of("package.json", NodeKind::Config).id, "config");
    }
}
