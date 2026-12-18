//! Offline structural Story builder and AI-explained `ProjectStory` builder.

use std::collections::BTreeSet;

use und_core::explain::{Explained, ProjectStory, StoryChapter};
use und_core::overview::Overview;
use und_core::parts::spoken_part_name;
use und_core::tour::{RELIED_STOP_TITLE, REQUEST_STOP_TITLE};
use und_core::view::GraphIndex;
use und_core::voice::Voice;

use super::graph::{
    collect_entry_key_files, collect_most_relied_files, collect_part_lead_files,
    key_files_from_paths, tell_same_names_apart,
};
use super::prose::{
    clean_story_bullet, concise_two_sentences, lowercase_sentence_start, sanitize_plain_text,
    split_clean_sentences, strip_inline_path_parens, strip_robotic_folder_filler,
    strip_trailing_parens, with_the,
};
use super::{OverviewLink, OverviewPartCard, StoryBeatKind, StoryKeyFile, StoryStop, StorySummary};

fn make_summary(project_name: &str, bullets: [String; 3]) -> StorySummary {
    let clipboard_text = format!(
        "{project_name} in 30 seconds\n- {}\n- {}\n- {}",
        bullets[0], bullets[1], bullets[2]
    );
    StorySummary {
        bullets,
        clipboard_text,
    }
}

fn final_summary_stop(index: usize, explanation: String, is_explained: bool) -> StoryStop {
    StoryStop {
        index,
        title: "explain it in 30 seconds".to_string(),
        short_subtitle: "something you can say out loud".to_string(),
        explanation,
        highlighted_files: Vec::new(),
        key_files: Vec::new(),
        feature_keys: Vec::new(),
        is_explained,
        beat_kind: StoryBeatKind::Summary,
    }
}

/// True when an auto-extracted README opening line is generic course-template
/// boilerplate rather than a description of what the project actually builds.
fn is_generic_template_readme(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("this is your group repo")
        || lower.contains("template notebooks")
        || lower.contains("this repository is private, and is only visible")
}

/// Finds the lead `.ipynb` notebook (preferring final/analysis notebooks with
/// the most sections) and its top non-generic section heading, if any.
fn lead_notebook_topic(index: &GraphIndex) -> Option<(usize, String, Option<String>)> {
    let nodes = index.nodes();
    let mut notebooks: Vec<(usize, usize)> = nodes
        .iter()
        .enumerate()
        .filter(|&(idx, n)| {
            let path = n.path.as_deref().unwrap_or(&n.id);
            n.is_notebook()
                && index.file_of(idx) == Some(idx)
                && !und_core::lang::is_test_path(path)
        })
        .map(|(idx, _)| {
            let sections = index
                .symbols_of_file(idx)
                .iter()
                .filter(|&&s| nodes[s].is_notebook_section())
                .count();
            (idx, sections)
        })
        .collect();
    if notebooks.is_empty() {
        return None;
    }
    notebooks.sort_by(|&(a, sa), &(b, sb)| {
        let a_final = nodes[a].name.to_ascii_lowercase().contains("final");
        let b_final = nodes[b].name.to_ascii_lowercase().contains("final");
        b_final
            .cmp(&a_final)
            .then_with(|| sb.cmp(&sa))
            .then_with(|| nodes[b].id.cmp(&nodes[a].id))
    });
    let (nb_idx, _) = notebooks[0];
    let nb_name = nodes[nb_idx].name.clone();
    let mut sections: Vec<(u32, &str)> = index
        .symbols_of_file(nb_idx)
        .iter()
        .copied()
        .filter(|&s| nodes[s].is_notebook_section())
        .map(|s| {
            (
                nodes[s].start_line.unwrap_or(u32::MAX),
                nodes[s].name.as_str(),
            )
        })
        .collect();
    sections.sort_by_key(|&(line, _)| line);
    let topic = sections
        .into_iter()
        .map(|(_, title)| title.trim())
        .find(|title| {
            let l = title.to_ascii_lowercase();
            title.len() >= 10
                && !matches!(
                    l.as_str(),
                    "setup"
                        | "imports"
                        | "introduction"
                        | "overview"
                        | "table of contents"
                        | "background"
                        | "ethics"
                )
        })
        .map(sanitize_plain_text);
    Some((nb_idx, nb_name, topic))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn build_six_stops(
    project_name: &str,
    index: &GraphIndex,
    overview: &Overview,
    tour: &und_core::tour::Tour,
    parts: &[OverviewPartCard],
    links: &[OverviewLink],
    entry_set: &BTreeSet<usize>,
    incoming: &[usize],
    // Two wordings of the link page once differed by it; they say the
    // same now.
    _elapsed_ms: u128,
) -> Vec<StoryStop> {
    let part_names_list: String = parts
        .iter()
        .map(|p| p.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");

    // Helper to look up a generated tour step by its page marker or position.
    let find_page = |page: &str| tour.steps.iter().find(|s| s.page.as_deref() == Some(page));

    // Stop 1: What this project is.
    let mut step1_text = find_page("about")
        .map(|s| strip_robotic_folder_filler(&sanitize_plain_text(&s.text), project_name, parts))
        .unwrap_or_else(|| {
            strip_robotic_folder_filler(
                &sanitize_plain_text(&index.summary_in(Voice::Spoken)),
                project_name,
                parts,
            )
        });
    let lead_nb = lead_notebook_topic(index);
    if let Some((_, _, Some(ref topic))) = lead_nb {
        if is_generic_template_readme(&step1_text) {
            let summary_tail = strip_robotic_folder_filler(
                &sanitize_plain_text(&index.summary_in(Voice::Spoken)),
                project_name,
                parts,
            );
            step1_text = format!(
                "{project_name} studies {}. {summary_tail}",
                topic.trim_end_matches('.')
            );
        }
    }
    let mut step1_files = collect_entry_key_files(index, overview, 2);
    if let Some((nb_idx, nb_name, _)) = lead_nb {
        let nb_id = index.nodes()[nb_idx].id.clone();
        if !step1_files.iter().any(|f| f.id == nb_id) {
            step1_files.insert(
                0,
                StoryKeyFile {
                    id: nb_id.clone(),
                    plain_role: sanitize_plain_text(&nb_name),
                    file_name: nb_name,
                    part_name: "notebook".to_string(),
                    icon_path: crate::assets::icon_path_for_file(&nb_id),
                },
            );
            step1_files.truncate(3);
        }
    }
    let stop1 = StoryStop {
        index: 0,
        title: "what this project is".to_string(),
        short_subtitle: "before you see the map".to_string(),
        explanation: concise_two_sentences(&step1_text),
        highlighted_files: Vec::new(),
        key_files: step1_files,
        feature_keys: Vec::new(),
        is_explained: false,
        beat_kind: StoryBeatKind::Overview,
    };

    // Stop 2: Its N parts.
    // The list of the parts' names under it says how many there are.
    let parts_heading = "what it's made of".to_string();
    let step2_text = find_page("parts")
        .map(|s| strip_robotic_folder_filler(&sanitize_plain_text(&s.text), project_name, parts))
        .unwrap_or_else(|| format!("{project_name} is organized into {part_names_list}"));
    let stop2 = StoryStop {
        index: 1,
        title: parts_heading,
        short_subtitle: if part_names_list.is_empty() {
            "how it's split up".to_string()
        } else {
            part_names_list.clone()
        },
        // The Map's panel says how many of these files it shows. Both
        // take the words for the numbers from `und_core`.
        explanation: format!(
            "{}. there are {}",
            concise_two_sentences(&step2_text),
            overview.files_line()
        )
        .trim_start()
        .to_string(),
        highlighted_files: Vec::new(),
        key_files: collect_part_lead_files(parts, 3),
        feature_keys: Vec::new(),
        is_explained: false,
        beat_kind: StoryBeatKind::Structural,
    };

    // Stop 3: Where each part starts.
    let step3_text = find_page("starts")
        .map(|s| strip_robotic_folder_filler(&sanitize_plain_text(&s.text), project_name, parts))
        .unwrap_or_else(|| {
            "a starting file is where the code begins when you launch that part".to_string()
        });
    let start_files = collect_entry_key_files(index, overview, 3);
    let start_file_ids: Vec<String> = parts
        .iter()
        .flat_map(|p| {
            p.preview_files
                .iter()
                .filter(|f| f.is_entry)
                .map(|f| f.file_id.clone())
        })
        .collect();
    let stop3 = StoryStop {
        index: 2,
        title: "where each part starts".to_string(),
        short_subtitle: "the first file to read".to_string(),
        explanation: concise_two_sentences(&step3_text),
        highlighted_files: start_file_ids,
        key_files: start_files,
        feature_keys: Vec::new(),
        is_explained: false,
        beat_kind: StoryBeatKind::Structural,
    };

    // Stop 4: How the main parts talk to each other.
    let primary_link = links.first();
    let (step4_title, step4_sub, step4_text, step4_files, step4_keys) =
        if let Some(link) = primary_link {
            let src_card = parts.iter().find(|p| p.id == link.src_part_id);
            let dst_card = parts.iter().find(|p| p.id == link.dst_part_id);
            let src_name = src_card.map(|p| p.name.as_str()).unwrap_or("app");
            let dst_name = dst_card.map(|p| p.name.as_str()).unwrap_or("core");

            let title = format!("how {} talks to {}", with_the(src_name), with_the(dst_name));
            let sub = link.label.clone();
            let flow_step = tour
                .steps
                .iter()
                .find(|s| s.page.is_none() && s.title.starts_with(REQUEST_STOP_TITLE));
            let explanation = flow_step
                .map(|s| concise_two_sentences(&sanitize_plain_text(&s.text)))
                .unwrap_or_else(|| match link.edge_count {
                    1 => format!(
                        "{} uses {} in 1 place",
                        with_the(src_name),
                        with_the(dst_name)
                    ),
                    count => format!(
                        "{} uses {} in {count} places",
                        with_the(src_name),
                        with_the(dst_name)
                    ),
                });

            let mut hi_files = Vec::new();
            let mut key_files = Vec::new();
            for card in [src_card, dst_card].into_iter().flatten() {
                for f in card.preview_files.iter().take(2) {
                    hi_files.push(f.file_id.clone());
                    if key_files.len() < 3 {
                        key_files.push(StoryKeyFile {
                            id: f.file_id.clone(),
                            plain_role: f.plain_role.clone(),
                            file_name: f.file_name.clone(),
                            part_name: card.name.clone(),
                            icon_path: f.icon_path,
                        });
                    }
                }
            }

            (title, sub, explanation, hi_files, key_files)
        } else {
            let title = "what happens when it runs".to_string();
            let sub = "the path most of the work takes".to_string();
            let text = tour
                .steps
                .iter()
                .find(|s| s.page.is_none())
                .map(|s| concise_two_sentences(&sanitize_plain_text(&s.text)))
                .unwrap_or_else(|| {
                    format!(
                    "{project_name} begins in its starting files and calls shared code from there"
                )
                });
            (
                title,
                sub,
                text,
                Vec::new(),
                collect_entry_key_files(index, overview, 3),
            )
        };

    let stop4 = StoryStop {
        index: 3,
        title: step4_title,
        short_subtitle: step4_sub,
        explanation: step4_text,
        highlighted_files: step4_files,
        key_files: step4_keys,
        feature_keys: Vec::new(),
        is_explained: false,
        beat_kind: StoryBeatKind::Structural,
    };

    // Stop 5: What most code relies on.
    let hub_files = collect_most_relied_files(index, entry_set, incoming, parts, 3);
    let hub_file_ids: Vec<String> = hub_files.iter().map(|f| f.id.clone()).collect();
    let relied_tour_step = tour
        .steps
        .iter()
        .find(|s| s.title.starts_with(RELIED_STOP_TITLE));
    let step5_text = relied_tour_step
        .map(|s| concise_two_sentences(&sanitize_plain_text(&s.text)))
        .unwrap_or_else(|| {
            if let Some(first) = hub_files.first() {
                format!(
                    "most of {project_name} uses {}. a change to it reaches every file that uses it",
                    first.plain_role
                )
            } else {
                format!(
                    "a few shared files hold the data and helpers the rest of {project_name} uses"
                )
            }
        });
    let stop5 = StoryStop {
        index: 4,
        title: "what most of the code uses".to_string(),
        short_subtitle: "a change here reaches far".to_string(),
        explanation: step5_text,
        highlighted_files: hub_file_ids,
        key_files: hub_files,
        feature_keys: Vec::new(),
        is_explained: false,
        beat_kind: StoryBeatKind::Structural,
    };

    // Stop 6: Explain it in 30 seconds.
    let stop6 = final_summary_stop(
        5,
        format!("this is {project_name} in plain words. copy it when someone asks what it does"),
        false,
    );

    let mut stops = vec![stop1, stop2, stop3, stop4, stop5, stop6];
    for stop in &mut stops {
        tell_same_names_apart(&mut stop.key_files);
    }
    stops
}

pub(super) fn build_30s_summary(
    project_name: &str,
    overview: &Overview,
    tour_explain: &str,
    parts: &[OverviewPartCard],
) -> StorySummary {
    let clean_explain = strip_inline_path_parens(&sanitize_plain_text(tour_explain));
    let sentences: Vec<String> = split_clean_sentences(&clean_explain);

    let bullet1 = sentences.first().cloned().unwrap_or_else(|| {
        format!(
            "{project_name} has {} in {}",
            match overview.files {
                1 => "1 file".to_string(),
                more => format!("{more} files"),
            },
            match parts.len() {
                0 | 1 => "1 part".to_string(),
                more => format!("{more} parts"),
            }
        )
    });

    let bullet2 = sentences.get(1).cloned().unwrap_or_else(|| {
        let names = parts
            .iter()
            .map(|p| p.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        if names.is_empty() {
            sanitize_plain_text(&overview.summary)
        } else {
            format!("its main parts are {names}")
        }
    });

    let bullet3 = sentences.get(2).cloned().unwrap_or_else(|| {
        if let Some(first_start) = overview.starts.first() {
            let file_name = first_start.id.rsplit('/').next().unwrap_or(&first_start.id);
            let part_clean =
                sanitize_plain_text(&strip_trailing_parens(&spoken_part_name(&first_start.part)));
            if let Some(folder) = part_clean.strip_suffix('/') {
                format!("the {folder} code starts in {file_name}")
            } else {
                format!("it starts in {file_name}, in {}", with_the(&part_clean))
            }
        } else {
            "every file and link here is read from the code".to_string()
        }
    });

    // Each line uses clean lowercase plain English, ends without a period,
    // and never emits robotic `"code in X/"` or `"X/ starts in X/file"` filler.
    let bullets =
        [bullet1, bullet2, bullet3].map(|bullet| clean_story_bullet(&bullet, project_name, parts));
    make_summary(project_name, bullets)
}

/// Builds dynamic full-canvas beats from a verified `ProjectStory` + `Explained`
/// map, merging any features the user already put in their own words into the
/// final 30-second pitch.
#[allow(clippy::too_many_arguments)]
pub(super) fn build_explained_story(
    project_name: &str,
    index: &GraphIndex,
    overview: &Overview,
    story: &ProjectStory,
    explained: &Explained,
    own_words: &[(String, String)],
    parts: &[OverviewPartCard],
) -> (Vec<StoryStop>, StorySummary, String) {
    let what_it_is = {
        let raw = if !story.what_it_is.trim().is_empty() {
            story.what_it_is.as_str()
        } else if !explained.summary.trim().is_empty() {
            explained.summary.as_str()
        } else {
            ""
        };
        let clean = lowercase_sentence_start(&sanitize_plain_text(raw));
        if clean.is_empty() {
            format!("{project_name} explained from its code")
        } else {
            clean
        }
    };

    let mut stops: Vec<StoryStop> = Vec::new();

    // Beat 1: Big picture.
    let beat1_keys = collect_entry_key_files(index, overview, 3);
    stops.push(StoryStop {
        index: 0,
        title: "what this project is".to_string(),
        short_subtitle: "the big picture".to_string(),
        explanation: what_it_is.clone(),
        highlighted_files: Vec::new(),
        key_files: beat1_keys,
        feature_keys: explained
            .features
            .iter()
            .filter(|f| !f.hidden && !f.gone)
            .take(1)
            .map(|f| f.key.clone())
            .collect(),
        is_explained: true,
        beat_kind: StoryBeatKind::Overview,
    });

    // Beats 2..N: Verified Story chapters.
    let chapters: Vec<StoryChapter> = if !story.chapters.is_empty() {
        story.chapters.clone()
    } else {
        explained.synthesize_story().chapters
    };

    for chapter in chapters.into_iter().take(5) {
        let idx = stops.len();
        let mut highlighted_files: Vec<String> = Vec::new();
        let mut push_file = |f: String| {
            if !highlighted_files.contains(&f) {
                highlighted_files.push(f);
            }
        };
        for file in &chapter.files {
            push_file(file.clone());
        }
        for key in &chapter.features {
            if let Some(feat) = explained.features.iter().find(|f| f.key == *key) {
                for func_id in &feat.body.functions {
                    if let Some(file_path) = func_id.split('#').next() {
                        push_file(file_path.to_string());
                    }
                }
                for stop in &feat.body.way {
                    if let Some(file_path) = stop.at.split('#').next() {
                        push_file(file_path.to_string());
                    }
                }
            }
        }
        let key_files = key_files_from_paths(index, &highlighted_files, parts, 3);
        let title = sanitize_plain_text(&chapter.title).to_lowercase();
        let explanation = lowercase_sentence_start(&sanitize_plain_text(&chapter.summary));
        let beat_kind = if !title.is_empty() && !chapter.features.is_empty() {
            StoryBeatKind::FeatureChapter
        } else {
            StoryBeatKind::Structural
        };
        stops.push(StoryStop {
            index: idx,
            title: if title.is_empty() {
                format!("part {idx}")
            } else {
                title
            },
            short_subtitle: chapter
                .visual_hint
                .as_deref()
                .map(sanitize_plain_text)
                .unwrap_or_default(),
            explanation,
            highlighted_files,
            key_files,
            feature_keys: chapter.features,
            is_explained: true,
            beat_kind,
        });
    }

    // Final beat: Explain it in 30 seconds (merging `pitch_30s` with user's own words).
    let mut pitch_lines: Vec<String> = Vec::new();
    for (feat_name, said) in own_words {
        let clean = clean_story_bullet(said, project_name, parts);
        if !clean.is_empty() {
            let line = if clean
                .to_ascii_lowercase()
                .contains(&feat_name.to_ascii_lowercase())
            {
                clean
            } else {
                format!("{} {}", feat_name.to_lowercase(), clean)
            };
            pitch_lines.push(line);
        }
    }
    for line in &story.pitch_30s {
        let clean = clean_story_bullet(line, project_name, parts);
        if !clean.is_empty() && !pitch_lines.contains(&clean) {
            pitch_lines.push(clean);
        }
    }
    if pitch_lines.is_empty() {
        pitch_lines.push(clean_story_bullet(&what_it_is, project_name, parts));
    }
    for feat in explained.features.iter().filter(|f| !f.hidden && !f.gone) {
        if pitch_lines.len() >= 3 {
            break;
        }
        let clean = clean_story_bullet(&feat.about, project_name, parts);
        if !clean.is_empty() && !pitch_lines.contains(&clean) {
            pitch_lines.push(clean);
        }
    }
    while pitch_lines.len() < 3 {
        pitch_lines.push("every piece here is verified directly from the code".to_string());
    }
    let summary = make_summary(
        project_name,
        [
            pitch_lines[0].clone(),
            pitch_lines[1].clone(),
            pitch_lines[2].clone(),
        ],
    );

    let final_idx = stops.len();
    let final_explanation = if own_words.is_empty() {
        format!("this is {project_name} in plain words. copy it when someone asks what it does")
    } else {
        format!("this blends your own words with {project_name}'s story. copy it or test yourself")
    };
    stops.push(final_summary_stop(final_idx, final_explanation, true));

    for stop in &mut stops {
        tell_same_names_apart(&mut stop.key_files);
    }

    (stops, summary, what_it_is)
}
