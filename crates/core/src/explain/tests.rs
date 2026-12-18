use std::collections::HashSet;

use serde_json::Value;

use super::check::NAME_LIMIT;
use super::facts::normalize_path;
use super::recipe::check_recipe;
use super::*;

fn names() -> HashSet<&'static str> {
    HashSet::from(["Store", "createScan"])
}

#[test]
fn the_answer_is_found_inside_chatter_with_braces() {
    let text = "Sure {here} it is: {\"note\": 1} and then\n\
                {\"summary\": \"a } and { in a string\", \"features\": []}\n\
                Hope that helps {:}";
    let object = find_answer(text, "features").unwrap();
    assert_eq!(object["summary"], "a } and { in a string");
    // An object nested inside another one is not the answer.
    let nested = "{\"data\": {\"features\": []}}";
    assert!(find_answer(nested, "features").is_err());
}

#[test]
fn the_answer_is_found_in_a_fence_and_in_the_wrappers_of_agents() {
    let inner = "Here:\n```json\n{\"features\": [1]}\n```\nDone.";
    assert_eq!(find_answer(inner, "features").unwrap()["features"][0], 1);
    let claude = serde_json::json!({"type": "result", "result": inner, "usage": {}}).to_string();
    assert_eq!(find_answer(&claude, "features").unwrap()["features"][0], 1);
    let gemini = serde_json::json!({"response": inner, "stats": {}}).to_string();
    assert_eq!(find_answer(&gemini, "features").unwrap()["features"][0], 1);
    let amp = format!(
        "{}\n{}\n{}\n",
        serde_json::json!({"type": "system", "subtype": "init"}),
        serde_json::json!({"type": "assistant", "message": {"content": "{\"features\": [0]}"}}),
        serde_json::json!({"type": "result", "result": inner}),
    );
    assert_eq!(find_answer(&amp, "features").unwrap()["features"][0], 1);
    let codex = format!(
        "{}\n{}\n{}\n",
        serde_json::json!({"type": "thread.started"}),
        serde_json::json!({"type": "item.completed", "item": {"type": "agent_message", "text": inner}}),
        serde_json::json!({"type": "turn.completed", "usage": {"input_tokens": 10}}),
    );
    assert_eq!(find_answer(&codex, "features").unwrap()["features"][0], 1);
}

#[test]
fn broken_and_missing_json_say_why() {
    let cut_off = "{\"summary\": \"x\", \"features\": [{\"name\": \"uploading";
    assert!(find_answer(cut_off, "features")
        .unwrap_err()
        .contains("cut off"));
    let invalid = "{\"features\": [1,, 2]}";
    assert!(find_answer(invalid, "features")
        .unwrap_err()
        .contains("not valid JSON"));
    assert_eq!(
        find_answer("I found no features.", "features").unwrap_err(),
        "it holds no JSON object"
    );
    let huge = "x".repeat(ANSWER_LIMIT + 1);
    assert!(find_answer(&huge, "features")
        .unwrap_err()
        .contains("bytes"));
    // Thousands of braces before the answer give up quickly.
    let braces = format!("{}{{\"features\": []}}", "{".repeat(100_000));
    assert!(find_answer(&braces, "features").is_err());
}

#[test]
fn escape_codes_and_invisible_signs_are_removed() {
    let raw =
        "\u{1b}[31mUploading\u{1b}[0m a \u{1b}]0;title\u{7}video\u{7}\u{202e} now\u{200b}\t\u{0}ok";
    assert_eq!(clean_text(raw, &names()), "uploading a video now ok");
    assert_eq!(clean_text("\u{9b}2Jgone", &names()), "gone");
}

#[test]
fn markdown_marks_and_the_last_period_go() {
    let names = names();
    assert_eq!(
        clean_text("**Uploads** a `video` to [the server](http://x).", &names),
        "uploads a video to the server"
    );
    assert_eq!(
        clean_text("# Looking at\n- past scans", &names),
        "looking at past scans"
    );
    // Two sentences keep their periods.
    assert_eq!(
        clean_text("It saves. It loads.", &names),
        "it saves. It loads."
    );
    assert_eq!(clean_text("It waits...", &names), "it waits...");
    // A code name keeps its capital letter; snake_case keeps its marks.
    assert_eq!(
        clean_text("Store keeps items.", &names),
        "Store keeps items"
    );
    assert_eq!(clean_text("FastAPI answers", &names), "FastAPI answers");
    assert_eq!(
        clean_text("create_scan makes one", &names),
        "create_scan makes one"
    );
    assert_eq!(clean_text("   ", &names), "");
}

#[test]
fn keys_are_made_from_names() {
    assert_eq!(key_from_name("Uploading a video!"), "uploading-a-video");
    assert_eq!(
        key_from_name("  looking   at -- past_scans "),
        "looking-at-past-scans"
    );
    assert_eq!(key_from_name("!!!"), "feature");
    assert_eq!(key_from_name("ändern der Größe"), "ändern-der-größe");
}

#[test]
fn names_are_short_and_not_code() {
    assert!(check_name("uploading a video").is_ok());
    assert!(check_name("").is_err());
    assert!(check_name("one two three four five six").is_err());
    assert!(check_name(&"x".repeat(NAME_LIMIT + 1)).is_err());
    for name in ["src/api.ts", "api.ts", "api#start"] {
        assert!(check_name(name).is_err(), "{name}");
    }
}

#[test]
fn addresses_are_normalized() {
    for raw in [
        "/scans/{scan_id}/video",
        "/scans/:id/video/",
        "http://localhost:8000/scans/${id}/video?x=1",
        "/scans/12/video",
        "*/scans/*/video",
    ] {
        assert_eq!(normalize_path(raw), "/scans/*/video", "{raw}");
    }
    assert_eq!(normalize_path("/"), "/");
    assert_eq!(normalize_path("*"), "/*");
}

#[test]
fn a_recipe_is_always_complete() {
    let a = vec!["f1".to_string(), "shared".to_string()];
    let b = vec!["f2".to_string(), "shared".to_string()];
    let features: Vec<(&str, &[String], usize)> = vec![("a", &a, 0), ("b", &b, 2)];
    let resolve = |id: &str| Some(id.to_string());

    // Missing: the default, with more requests first.
    let (recipe, dropped, default_used) = check_recipe(None, &features, &resolve);
    assert!(default_used && dropped.is_empty());
    assert_eq!(recipe.order, ["b", "a"]);
    assert_eq!(recipe.lead, "b");
    assert_eq!(recipe.home["shared"], "b");

    // Wrong values are dropped one by one; the rest is used.
    let raw = serde_json::json!({
        "arrangement": "spiral",
        "order": ["a", "nope", "a", 7],
        "lead": "nope",
        "home": {"shared": "a", "f1": "b", "ghost": "a"},
        "show": ["f1", "f1", "unknown"],
        "colors": {"a": "red"}
    });
    let (recipe, dropped, default_used) = check_recipe(Some(&raw), &features, &resolve);
    assert!(!default_used);
    assert_eq!(recipe.arrangement, Arrangement::Strips);
    assert_eq!(recipe.order, ["a", "b"]);
    assert_eq!(recipe.lead, "a");
    assert_eq!(recipe.home.len(), 1);
    assert_eq!(recipe.home["shared"], "a");
    assert_eq!(recipe.show, ["f1"]);
    assert_eq!(dropped.len(), 10, "{dropped:#?}");

    // Not an object at all: the default.
    let (recipe, dropped, default_used) =
        check_recipe(Some(&serde_json::json!("strips")), &features, &resolve);
    assert!(default_used);
    assert_eq!(dropped.len(), 1);
    assert_eq!(recipe.order, ["b", "a"]);
}

#[test]
fn ways_are_off_or_lines() {
    let a = vec!["f1".to_string()];
    let features: Vec<(&str, &[String], usize)> = vec![("a", &a, 0)];
    let resolve = |id: &str| Some(id.to_string());
    let check = |ways: Value| {
        let raw = serde_json::json!({ "ways": ways });
        let (recipe, dropped, _) = check_recipe(Some(&raw), &features, &resolve);
        (recipe.ways, dropped.len())
    };
    assert_eq!(check(serde_json::json!("lines")), (Ways::Lines, 0));
    assert_eq!(check(serde_json::json!("off")), (Ways::Off, 0));
    assert_eq!(check(serde_json::json!("everywhere")), (Ways::Off, 1));
    assert_eq!(check(serde_json::json!(true)), (Ways::Off, 1));
    assert_eq!(check(Value::Null), (Ways::Off, 0));
}

#[test]
fn story_what_it_is_truncation_stays_within_limit() {
    let index = crate::plain::test_index(&[("src/a.ts", "export function go() { return 1; }\n")]);
    let facts = Facts::for_index(&index);
    let long = "word ".repeat(STORY_WHAT_LIMIT);
    let raw = serde_json::json!({ "what_it_is": long });
    let mut report = ExplainReport::default();
    let story = super::story::check_story(Some(&raw), "", &facts, &HashSet::new(), &mut report)
        .expect("story kept");
    assert!(
        story.what_it_is.chars().count() <= STORY_WHAT_LIMIT,
        "story.what_it_is exceeded STORY_WHAT_LIMIT: {}",
        story.what_it_is.chars().count()
    );
    assert!(story.what_it_is.ends_with('…'));
}
