//! Embedded application assets: official app mark, Simple Icons SVGs, and
//! bundled B612 and JetBrains Mono TrueType fonts.
//!
//! The icons in `assets/icons/` are from Simple Icons 16 (see NOTICE), but
//! not `go.svg`: the rules for the Go logo do not allow it here, so that one
//! is the plain letters "GO", drawn for und.

use std::borrow::Cow;

use anyhow::Result;
use gpui::{App, AssetSource, SharedString};

pub const APP_ICON: &str = "app-icon.svg";
pub const UND_MARK: &str = "und-mark.svg";
/// "und" drawn in the same cut letters as the mark. 840 by 454.
pub const UND_WORDMARK: &str = "und-wordmark.svg";

pub const ICON_REACT: &str = "icons/react.svg";
pub const ICON_TYPESCRIPT: &str = "icons/typescript.svg";
pub const ICON_JAVASCRIPT: &str = "icons/javascript.svg";
pub const ICON_GO: &str = "icons/go.svg";
pub const ICON_HTML5: &str = "icons/html5.svg";
pub const ICON_CSS: &str = "icons/css.svg";
pub const ICON_RUST: &str = "icons/rust.svg";
pub const ICON_PYTHON: &str = "icons/python.svg";
pub const ICON_GNUBASH: &str = "icons/gnubash.svg";
pub const ICON_VITE: &str = "icons/vite.svg";

pub const AGENT_LOGO_CLAUDE: &str = "agents/claude.png";
pub const AGENT_LOGO_CODEX: &str = "agents/codex.png";
pub const AGENT_LOGO_ANTIGRAVITY: &str = "agents/antigravity.png";

pub const AGENT_LOGO_CLAUDE_BYTES: &[u8] = include_bytes!("../assets/agents/claude.png");
pub const AGENT_LOGO_CODEX_BYTES: &[u8] = include_bytes!("../assets/agents/codex.png");
pub const AGENT_LOGO_ANTIGRAVITY_BYTES: &[u8] = include_bytes!("../assets/agents/antigravity.png");

pub const FONT_UI_FAMILY: &str = "B612";
pub const FONT_MONO_FAMILY: &str = "JetBrains Mono";

const EMBEDDED_FILES: &[(&str, &[u8])] = &[
    (APP_ICON, include_bytes!("../assets/app-icon.svg")),
    (UND_MARK, include_bytes!("../assets/und-mark.svg")),
    (UND_WORDMARK, include_bytes!("../assets/und-wordmark.svg")),
    (ICON_REACT, include_bytes!("../assets/icons/react.svg")),
    (
        ICON_TYPESCRIPT,
        include_bytes!("../assets/icons/typescript.svg"),
    ),
    (
        ICON_JAVASCRIPT,
        include_bytes!("../assets/icons/javascript.svg"),
    ),
    (ICON_GO, include_bytes!("../assets/icons/go.svg")),
    (ICON_HTML5, include_bytes!("../assets/icons/html5.svg")),
    (ICON_CSS, include_bytes!("../assets/icons/css.svg")),
    (ICON_RUST, include_bytes!("../assets/icons/rust.svg")),
    (ICON_PYTHON, include_bytes!("../assets/icons/python.svg")),
    (ICON_GNUBASH, include_bytes!("../assets/icons/gnubash.svg")),
    (ICON_VITE, include_bytes!("../assets/icons/vite.svg")),
];

const EMBEDDED_IMAGES: &[(&str, &[u8])] = &[
    (AGENT_LOGO_CLAUDE, AGENT_LOGO_CLAUDE_BYTES),
    (AGENT_LOGO_CODEX, AGENT_LOGO_CODEX_BYTES),
    (AGENT_LOGO_ANTIGRAVITY, AGENT_LOGO_ANTIGRAVITY_BYTES),
];

const EMBEDDED_FONTS: &[(&str, &[u8])] = &[
    (
        "fonts/B612-Regular.ttf",
        include_bytes!("../assets/fonts/B612-Regular.ttf"),
    ),
    (
        "fonts/B612-Bold.ttf",
        include_bytes!("../assets/fonts/B612-Bold.ttf"),
    ),
    (
        "fonts/JetBrainsMono-Regular.ttf",
        include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf"),
    ),
    (
        "fonts/JetBrainsMono-Bold.ttf",
        include_bytes!("../assets/fonts/JetBrainsMono-Bold.ttf"),
    ),
];

/// Static embedded asset provider passed to `gpui::Application::new().with_assets(UndAssets)`.
pub struct UndAssets;

impl AssetSource for UndAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some((_, bytes)) = EMBEDDED_FILES.iter().find(|(p, _)| *p == path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        if let Some((_, bytes)) = EMBEDDED_IMAGES.iter().find(|(p, _)| *p == path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        if let Some((_, bytes)) = EMBEDDED_FONTS.iter().find(|(p, _)| *p == path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        Ok(None)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let prefix = if path.is_empty() || path.ends_with('/') {
            path.to_string()
        } else {
            format!("{path}/")
        };
        let mut results = Vec::new();
        for (entry, _) in EMBEDDED_FILES
            .iter()
            .chain(EMBEDDED_IMAGES.iter())
            .chain(EMBEDDED_FONTS.iter())
        {
            if entry.starts_with(&prefix) {
                results.push(SharedString::from(*entry));
            }
        }
        Ok(results)
    }
}

/// Registers the bundled B612 and JetBrains Mono fonts (Regular and Bold of each) with GPUI's text system.
pub fn load_bundled_fonts(cx: &App) -> Result<()> {
    let font_buffers: Vec<Cow<'static, [u8]>> = EMBEDDED_FONTS
        .iter()
        .map(|(_, bytes)| Cow::Borrowed(*bytes))
        .collect();
    cx.text_system().add_fonts(font_buffers)
}

/// Maps a relative file path to the bundled icon of its language or tool, if there is one.
///
/// A `.jsx` file shows the React icon, as a `.tsx` file does.
pub fn icon_path_for_file(path: &str) -> Option<&'static str> {
    let lower = path.to_ascii_lowercase();
    let filename = lower.rsplit('/').next().unwrap_or(&lower);
    if filename.starts_with("vite.config.") {
        return Some(ICON_VITE);
    }
    match filename.rsplit_once('.').map(|(_, ext)| ext) {
        Some("tsx" | "jsx") => Some(ICON_REACT),
        Some("ts" | "mts" | "cts") => Some(ICON_TYPESCRIPT),
        Some("js" | "mjs" | "cjs") => Some(ICON_JAVASCRIPT),
        Some("go") => Some(ICON_GO),
        Some("html" | "htm") => Some(ICON_HTML5),
        Some("css" | "scss") => Some(ICON_CSS),
        Some("rs") => Some(ICON_RUST),
        Some("py" | "pyi" | "ipynb") => Some(ICON_PYTHON),
        Some("sh" | "bash" | "zsh") => Some(ICON_GNUBASH),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::territory::icon_for_card;
    use und_core::lang::{classify, FileClass, Lang};

    #[test]
    fn loads_all_embedded_svgs() {
        let assets = UndAssets;
        for (path, _) in EMBEDDED_FILES {
            let data = assets
                .load(path)
                .expect("asset load should succeed")
                .unwrap_or_else(|| panic!("missing embedded asset: {path}"));
            let text = std::str::from_utf8(&data).expect("svg should be valid utf-8");
            assert!(
                text.trim_start().starts_with("<svg"),
                "{path} did not start with <svg"
            );
        }
    }

    #[test]
    fn loads_all_embedded_agent_logos() {
        let assets = UndAssets;
        let logos = assets.list("agents").expect("list agents");
        assert_eq!(logos.len(), 3);
        for (path, _) in EMBEDDED_IMAGES {
            let data = assets
                .load(path)
                .expect("agent logo load should succeed")
                .unwrap_or_else(|| panic!("missing embedded agent logo: {path}"));
            assert_eq!(
                &data[0..8],
                b"\x89PNG\r\n\x1a\n",
                "{path} does not have a valid PNG signature"
            );
            let decoded = image::load_from_memory_with_format(&data, image::ImageFormat::Png)
                .unwrap_or_else(|err| panic!("failed decoding {path}: {err}"));
            assert_eq!(decoded.width(), 96, "{path} width");
            assert_eq!(decoded.height(), 96, "{path} height");
        }
    }

    #[test]
    fn loads_all_embedded_ttf_fonts() {
        let assets = UndAssets;
        for (path, _) in EMBEDDED_FONTS {
            let data = assets
                .load(path)
                .expect("font load should succeed")
                .unwrap_or_else(|| panic!("missing embedded font: {path}"));
            assert!(data.len() > 10_000, "{path} looks too small to be a TTF");
            // TrueType sfnt version header: 0x00010000
            assert_eq!(
                &data[0..4],
                &[0x00, 0x01, 0x00, 0x00],
                "{path} does not have a valid TrueType header"
            );
        }
    }

    /// Reads a big-endian number of `N` bytes at `at`.
    fn be<const N: usize>(data: &[u8], at: usize) -> usize {
        data[at..at + N]
            .iter()
            .fold(0usize, |acc, b| (acc << 8) | usize::from(*b))
    }

    /// Finds a table of a TrueType font by its four-letter tag, as (offset, length).
    fn font_table(data: &[u8], tag: &[u8; 4]) -> (usize, usize) {
        (0..be::<2>(data, 4))
            .map(|i| 12 + i * 16)
            .find(|at| &data[*at..*at + 4] == tag)
            .map(|at| (be::<4>(data, at + 8), be::<4>(data, at + 12)))
            .unwrap_or_else(|| panic!("font has no {} table", String::from_utf8_lossy(tag)))
    }

    /// The family name (name ID 1) of a TrueType font, read from its `name` table.
    fn font_family_name(data: &[u8]) -> String {
        let (table, _) = font_table(data, b"name");
        let storage = table + be::<2>(data, table + 4);
        (0..be::<2>(data, table + 2))
            .map(|i| table + 6 + i * 12)
            .filter(|rec| be::<2>(data, rec + 6) == 1)
            .find_map(|rec| {
                let at = storage + be::<2>(data, rec + 10);
                let raw = &data[at..at + be::<2>(data, rec + 8)];
                match be::<2>(data, rec) {
                    // Windows names are UTF-16, Mac names are plain ASCII for these fonts.
                    3 => Some(String::from_utf16_lossy(
                        &raw.chunks(2)
                            .map(|c| u16::from_be_bytes([c[0], c[1]]))
                            .collect::<Vec<_>>(),
                    )),
                    1 => Some(String::from_utf8_lossy(raw).into_owned()),
                    _ => None,
                }
            })
            .expect("font has no family name")
    }

    /// The weight (400 regular, 700 bold) a font declares in its `OS/2` table.
    fn font_weight_class(data: &[u8]) -> usize {
        let (table, _) = font_table(data, b"OS/2");
        be::<2>(data, table + 4)
    }

    #[test]
    fn bundle_has_both_families_in_regular_and_bold() {
        let assets = UndAssets;
        for (family, files) in [
            (
                FONT_UI_FAMILY,
                ["fonts/B612-Regular.ttf", "fonts/B612-Bold.ttf"],
            ),
            (
                FONT_MONO_FAMILY,
                [
                    "fonts/JetBrainsMono-Regular.ttf",
                    "fonts/JetBrainsMono-Bold.ttf",
                ],
            ),
        ] {
            for (path, weight) in files.into_iter().zip([400, 700]) {
                let data = assets
                    .load(path)
                    .expect("font load should succeed")
                    .unwrap_or_else(|| panic!("missing embedded font: {path}"));
                assert_eq!(font_family_name(&data), family, "family of {path}");
                assert_eq!(font_weight_class(&data), weight, "weight of {path}");
            }
        }
        assert_eq!(FONT_UI_FAMILY, "B612");
        assert_eq!(FONT_MONO_FAMILY, "JetBrains Mono");
        // Nothing else is bundled, so no weight has to be faked.
        assert_eq!(EMBEDDED_FONTS.len(), 4);
    }

    #[test]
    fn lists_icons_and_fonts_by_prefix() {
        let assets = UndAssets;
        let icons = assets.list("icons").expect("list icons");
        assert_eq!(icons.len(), 10);
        let fonts = assets.list("fonts").expect("list fonts");
        assert_eq!(fonts.len(), 4);
    }

    #[test]
    fn maps_file_extensions_to_simple_icons() {
        assert_eq!(
            icon_path_for_file("ui/src/RehearsePanel.tsx"),
            Some(ICON_REACT)
        );
        assert_eq!(icon_path_for_file("ui/src/api.ts"), Some(ICON_TYPESCRIPT));
        assert_eq!(icon_path_for_file("ui/index.html"), Some(ICON_HTML5));
        assert_eq!(icon_path_for_file("ui/src/styles.css"), Some(ICON_CSS));
        assert_eq!(
            icon_path_for_file("crates/core/src/lib.rs"),
            Some(ICON_RUST)
        );
        assert_eq!(icon_path_for_file("scripts/run.py"), Some(ICON_PYTHON));
        assert_eq!(icon_path_for_file("scripts/build.sh"), Some(ICON_GNUBASH));
        assert_eq!(icon_path_for_file("ui/vite.config.js"), Some(ICON_VITE));
        assert_eq!(icon_path_for_file("README.md"), None);
    }

    #[test]
    fn javascript_and_go_files_have_their_own_icon() {
        for path in ["web/app.js", "web/worker.mjs", "web/old/Legacy.CJS"] {
            assert_eq!(icon_path_for_file(path), Some(ICON_JAVASCRIPT), "{path}");
        }
        assert_eq!(icon_path_for_file("cmd/server/main.go"), Some(ICON_GO));
        // A `.jsx` file keeps the React icon, as a `.tsx` file has it.
        assert_eq!(icon_path_for_file("web/App.jsx"), Some(ICON_REACT));
        // A file of a tool keeps the icon of the tool.
        assert_eq!(icon_path_for_file("web/vite.config.mjs"), Some(ICON_VITE));
    }

    /// The language after `lang` in the list of `Lang`, starting from
    /// `None`. A new language does not compile until it is added here, and
    /// then the test below checks that `classify` recognizes it and that
    /// bundled-icon languages resolve to a valid SVG asset.
    fn next_language(lang: Option<Lang>) -> Option<Lang> {
        match lang {
            None => Some(Lang::TypeScript),
            Some(Lang::TypeScript) => Some(Lang::JavaScript),
            Some(Lang::JavaScript) => Some(Lang::Python),
            Some(Lang::Python) => Some(Lang::Rust),
            Some(Lang::Rust) => Some(Lang::Go),
            Some(Lang::Go) => Some(Lang::Notebook),
            Some(Lang::Notebook) => Some(Lang::Java),
            Some(Lang::Java) => Some(Lang::C),
            Some(Lang::C) => Some(Lang::Cpp),
            Some(Lang::Cpp) => Some(Lang::CSharp),
            Some(Lang::CSharp) => Some(Lang::Ruby),
            Some(Lang::Ruby) => Some(Lang::Php),
            Some(Lang::Php) => Some(Lang::Swift),
            Some(Lang::Swift) => Some(Lang::Kotlin),
            Some(Lang::Kotlin) => Some(Lang::Vue),
            Some(Lang::Vue) => Some(Lang::Svelte),
            Some(Lang::Svelte) => Some(Lang::Astro),
            Some(Lang::Astro) => Some(Lang::Sql),
            Some(Lang::Sql) => None,
        }
    }

    #[test]
    fn every_language_the_scan_knows_has_an_icon_file() {
        // Every file ending the scan reads as code of a language it knows.
        let endings = [
            "ts", "mts", "cts", "tsx", "js", "jsx", "mjs", "cjs", "py", "ipynb", "rs", "go",
            "java", "c", "h", "cpp", "hpp", "cs", "rb", "php", "swift", "kt", "vue", "svelte",
            "astro", "sql",
        ];
        let mut classified: Vec<Lang> = Vec::new();
        for ending in endings {
            let path = format!("src/sample.{ending}");
            let Some(FileClass::Code(lang, _)) = classify(&path) else {
                panic!("{path} is not code of a language the scan knows");
            };
            if let Some(icon) = icon_path_for_file(&path) {
                let file = UndAssets
                    .load(icon)
                    .expect("asset load should succeed")
                    .unwrap_or_else(|| panic!("the icon file {icon} is not bundled"));
                let text = std::str::from_utf8(&file).expect("svg should be valid utf-8");
                assert!(text.trim_start().starts_with("<svg"), "{icon}");
            } else {
                // Core languages with bundled Simple Icons must always resolve an icon.
                assert!(
                    !matches!(
                        lang,
                        Lang::TypeScript
                            | Lang::JavaScript
                            | Lang::Python
                            | Lang::Rust
                            | Lang::Go
                            | Lang::Notebook
                    ),
                    "{path} ({}) has no icon",
                    lang.as_str()
                );
            }
            classified.push(lang);
        }

        // No language is left out of the list of endings above.
        let mut lang = next_language(None);
        let mut count = 0;
        while let Some(known) = lang {
            assert!(
                classified.contains(&known),
                "no file ending of {} was checked",
                known.as_str()
            );
            if matches!(
                known,
                Lang::TypeScript
                    | Lang::JavaScript
                    | Lang::Python
                    | Lang::Rust
                    | Lang::Go
                    | Lang::Notebook
            ) {
                // The name of the language alone also gives an icon. The Flat
                // map uses it when the name of a file does not tell.
                assert!(
                    icon_for_card(known.as_str(), "").is_some(),
                    "{} has no icon by its name",
                    known.as_str()
                );
            }
            count += 1;
            lang = next_language(lang);
        }
        assert_eq!(count, 18);
    }
}
