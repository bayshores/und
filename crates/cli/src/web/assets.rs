//! Embedded zero-build static assets (ES modules, CSS, fonts, SVG icons, logos).

include!(concat!(env!("OUT_DIR"), "/web_assets.rs"));
