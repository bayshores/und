//! Gate 3 & Gate 4 static QA style guards:
//! - No static segmented switches outside `animated_glass_switch`
//! - American English copy enforcement across `app-gpui`
//! - Sleek non-bold display headlines across flagship views

use super::scan::{
    app_sources, extract_string_literals, has_perf_allow, production_code, sanitize_line,
    scan_line_rule, LineRule,
};

/// Files allowed to paint `GlassSurfaceTone::SwitchTrack`:
/// - `views/glass.rs`: the single shared `animated_glass_switch` primitive.
/// - `views/toolbar.rs`: the gliding 4-tab top toolbar capsule.
const STATIC_SWITCH_RULE: LineRule = LineRule {
    allow_files: &["views/glass.rs", "views/toolbar.rs"],
    allow_prefixes: &[],
    patterns: &["GlassSurfaceTone::SwitchTrack", "glass_switch_track"],
    message:
        "segmented switches must use views::glass::animated_glass_switch (no static switch tracks)",
};

/// Stem + inflection table for British spellings forbidden in user-facing UI strings.
const BRITISH_STEMS: &[(&str, &[&str])] = &[
    ("colour", &["", "s", "ed", "ing", "ful"]),
    ("neighbour", &["", "s", "ed", "ing", "hood"]),
    ("flavour", &["", "s", "ed", "ing"]),
    ("behaviour", &["", "s", "al"]),
    ("organis", &["e", "es", "ed", "ing", "ation", "ations"]),
    ("centr", &["e", "es", "ed"]),
    ("grey", &["", "s", "ish"]),
    ("licenc", &["e", "es", "ed"]),
    ("minimis", &["e", "es", "ed", "ing"]),
    ("maximis", &["e", "es", "ed", "ing"]),
    ("customis", &["e", "es", "ed", "ing"]),
    ("optimis", &["e", "es", "ed", "ing"]),
    ("visualis", &["e", "es", "ed", "ing"]),
    ("normalis", &["e", "es", "ed", "ing"]),
    ("recognis", &["e", "es", "ed", "ing"]),
    ("categoris", &["e", "es", "ed", "ing"]),
];

const BRITISH_PHRASE_BLOCKLIST: &[&str] = &["tick off", "full stop"];

fn find_british_spelling(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    for phrase in BRITISH_PHRASE_BLOCKLIST {
        if lower.contains(phrase) {
            return Some((*phrase).to_string());
        }
    }
    for token in lower.split(|c: char| !c.is_ascii_alphabetic()) {
        for &(stem, suffixes) in BRITISH_STEMS {
            if let Some(rest) = token.strip_prefix(stem) {
                if suffixes.contains(&rest) {
                    return Some(token.to_string());
                }
            }
        }
    }
    None
}

fn scan_british_spellings(file: &str, source: &str) -> Vec<String> {
    let prod = production_code(source);
    let lines: Vec<&str> = prod.lines().collect();
    let mut violations = Vec::new();
    for (line_no, lit) in extract_string_literals(prod) {
        if lines
            .get(line_no.saturating_sub(1))
            .is_some_and(|l| l.contains("// american-english-allow:"))
        {
            continue;
        }
        if let Some(hit) = find_british_spelling(&lit) {
            violations.push(format!(
                "{file}:{line_no}: British spelling `{hit}` found in string literal (use American English)"
            ));
        }
    }
    violations
}

/// Scans flagship headline modules to ensure display headlines never regress to
/// chunky `FontWeight::BOLD`.
fn scan_display_headline_weights(file: &str, source: &str) -> Vec<String> {
    let prod = production_code(source);
    let mut violations = Vec::new();
    if file == "canvas/ways_in.rs"
        || file == "views/story_sheet.rs"
        || file == "views/visual_lightbox.rs"
        || file.starts_with("views/visual_lightbox/")
    {
        for (idx, line) in prod.lines().enumerate() {
            if has_perf_allow(line) {
                continue;
            }
            let clean = sanitize_line(line);
            if clean.contains("FontWeight::BOLD") {
                violations.push(format!(
                    "{file}:{}: display headline view must use FontWeight::NORMAL or MEDIUM, not chunky FontWeight::BOLD",
                    idx + 1
                ));
            }
        }
    } else if file == "canvas/parts_frame.rs"
        || file == "canvas/parts_labels.rs"
        || file == "canvas/parts_notes.rs"
    {
        let lines: Vec<&str> = prod.lines().collect();
        for (idx, line) in lines.iter().enumerate() {
            let clean = sanitize_line(line);
            if clean.contains("LINE_SIZE") || clean.contains("LONG_LINE_SIZE") {
                let window_end = (idx + 6).min(lines.len());
                for (offset, nearby) in lines[idx..window_end].iter().enumerate() {
                    if has_perf_allow(nearby) {
                        continue;
                    }
                    if sanitize_line(nearby).contains("FontWeight::BOLD") {
                        violations.push(format!(
                            "{file}:{}: display headline (LINE_SIZE/LONG_LINE_SIZE) must not use FontWeight::BOLD",
                            idx + offset + 1
                        ));
                    }
                }
            }
        }
    } else if file == "views/welcome.rs" || file == "views/welcome/story_view.rs" {
        let lines: Vec<&str> = prod.lines().collect();
        for (idx, line) in lines.iter().enumerate() {
            if line.contains("story-canvas-headline") {
                let window_end = (idx + 12).min(lines.len());
                for (offset, nearby) in lines[idx..window_end].iter().enumerate() {
                    if sanitize_line(nearby).contains("FontWeight::BOLD") {
                        violations.push(format!(
                            "{file}:{}: story-canvas-headline must not use FontWeight::BOLD",
                            idx + offset + 1
                        ));
                    }
                }
            }
        }
    }
    violations
}

#[test]
fn no_static_segmented_switches() {
    let violations: Vec<String> = app_sources()
        .iter()
        .flat_map(|(rel, text)| scan_line_rule(&STATIC_SWITCH_RULE, rel, text))
        .collect();
    assert!(
        violations.is_empty(),
        "static segmented switch tracks outside animated_glass_switch:\n{}",
        violations.join("\n")
    );
}

#[test]
fn american_english_copy_in_app_gpui() {
    let violations: Vec<String> = app_sources()
        .iter()
        .flat_map(|(rel, text)| scan_british_spellings(&format!("app-gpui/{rel}"), text))
        .collect();
    assert!(
        violations.is_empty(),
        "British spellings detected in app-gpui user-facing strings:\n{}",
        violations.join("\n")
    );
}

#[test]
fn no_chunky_bold_display_headlines() {
    let violations: Vec<String> = app_sources()
        .iter()
        .flat_map(|(rel, text)| scan_display_headline_weights(rel, text))
        .collect();
    assert!(
        violations.is_empty(),
        "chunky FontWeight::BOLD found on display headlines:\n{}",
        violations.join("\n")
    );
}

#[test]
fn gate3_and_gate4_guards_catch_regressions() {
    assert_eq!(
        scan_line_rule(
            &STATIC_SWITCH_RULE,
            "views/settings/example.rs",
            "div().child(glass_surface_layer(999.0, mode, GlassSurfaceTone::SwitchTrack))"
        )
        .len(),
        1
    );
    assert!(scan_line_rule(
        &STATIC_SWITCH_RULE,
        "views/glass.rs",
        "GlassSurfaceTone::SwitchTrack"
    )
    .is_empty());

    assert_eq!(
        scan_british_spellings("views/x.rs", r#"let s = "pick a colour for the centre";"#).len(),
        1
    );
    assert_eq!(
        scan_british_spellings(
            "views/x.rs",
            r#"let s = "tick off your neighbour's behaviour";"#
        )
        .len(),
        1
    );
    assert_eq!(
        scan_british_spellings("views/x.rs", r##"let s = r#"organise in grey"#;"##).len(),
        1
    );
    assert!(scan_british_spellings(
        "views/x.rs",
        r#"let s = "pick a color for the center and organize behavior in gray";"#
    )
    .is_empty());

    // Block comments are ignored and multi-byte UTF-8 literals stay intact.
    assert!(scan_british_spellings(
        "views/x.rs",
        r#"/* "colour" inside block comment */ let s = "analysis.ipynb · cell 1 — ready…";"#
    )
    .is_empty());
    let extracted = extract_string_literals(r#"let s = "ready… · ok";"#);
    assert_eq!(extracted, vec![(1, "ready… · ok".to_string())]);

    assert_eq!(
        scan_display_headline_weights(
            "views/story_sheet.rs",
            "div().font_weight(FontWeight::BOLD)"
        )
        .len(),
        1
    );
    assert_eq!(
        scan_display_headline_weights(
            "views/visual_lightbox/table.rs",
            "div().font_weight(FontWeight::BOLD)"
        )
        .len(),
        1
    );
    assert_eq!(
        scan_display_headline_weights(
            "canvas/parts_frame.rs",
            "DrawOp::Text {\n    size: LINE_SIZE,\n    weight: FontWeight::BOLD,\n}"
        )
        .len(),
        1
    );
}
