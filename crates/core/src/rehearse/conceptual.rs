//! Concept-aware Rehearse questions grounded in `Explained` features,
//! conceptual stages, and transitive hub-impact dependencies.

use std::collections::{HashSet, VecDeque};

use super::{
    is_boilerplate_file, shuffle_choices_with_answer, Choice, Question, RehearseOptions, Rng,
    CHOICES,
};
use crate::explain::{Explained, Feature, FeatureStage};
use crate::lang::is_test_path;
use crate::model::NodeKind;
use crate::view::GraphIndex;
use crate::voice::Voice;

impl GraphIndex {
    /// Builds concept-aware questions grounded 100% in verified `GraphIndex`
    /// nodes/edges and `Explained` features/stages. Every question strictly has
    /// `CHOICES` (4) unique choices.
    pub(super) fn explained_questions(
        &self,
        explained: &Explained,
        count: usize,
        seed: u64,
        options: RehearseOptions,
    ) -> Vec<Question> {
        let mut rng = Rng::new(seed ^ 0x51A7_E501);
        let non_test_files: Vec<usize> = (0..self.nodes.len())
            .filter(|&node| {
                self.nodes[node].kind == NodeKind::File
                    && self.file_of[node] == Some(node)
                    && !is_test_path(&self.nodes[node].id)
                    && !is_boilerplate_file(self, node)
            })
            .collect();

        let mut features_order: Vec<usize> = (0..explained.features.len()).collect();
        rng.shuffle(&mut features_order);

        let feature_part_qs = self.feature_part_questions(
            explained,
            &features_order,
            &non_test_files,
            options,
            &mut rng,
        );
        let next_stage_qs = self.next_stage_questions(
            explained,
            &features_order,
            &non_test_files,
            options,
            &mut rng,
        );
        let hub_impact_qs =
            self.hub_impact_questions(explained, &non_test_files, options, &mut rng);

        // Round-robin across the 3 conceptual pools up to `count`.
        let mut out = Vec::with_capacity(count);
        let mut pools = [
            feature_part_qs.into_iter(),
            next_stage_qs.into_iter(),
            hub_impact_qs.into_iter(),
        ];
        while out.len() < count {
            let mut progressed = false;
            for pool in &mut pools {
                if out.len() >= count {
                    break;
                }
                if let Some(q) = pool.next() {
                    out.push(q);
                    progressed = true;
                }
            }
            if !progressed {
                break;
            }
        }
        out
    }

    fn lead_file_of(&self, feature: &Feature) -> Option<usize> {
        feature
            .body
            .functions
            .iter()
            .filter_map(|id| self.by_id.get(id).copied())
            .filter_map(|at| self.file_of[at])
            .find(|&f| !is_test_path(&self.nodes[f].id) && !is_boilerplate_file(self, f))
            .or_else(|| {
                feature
                    .files
                    .iter()
                    .filter_map(|path| self.by_id.get(path).copied())
                    .find(|&f| !is_test_path(&self.nodes[f].id) && !is_boilerplate_file(self, f))
            })
    }

    /// 1. "which part handles <feature.about>?"
    fn feature_part_questions(
        &self,
        explained: &Explained,
        features_order: &[usize],
        non_test_files: &[usize],
        options: RehearseOptions,
        rng: &mut Rng,
    ) -> Vec<Question> {
        let mut out: Vec<Question> = Vec::new();
        for &f_idx in features_order {
            let feature = &explained.features[f_idx];
            let about = feature.about.trim().trim_end_matches('.');
            if about.is_empty() {
                continue;
            }
            let Some(right_file) = self.lead_file_of(feature) else {
                continue;
            };
            let owned_files: HashSet<&str> = feature.files.iter().map(String::as_str).collect();
            let right_id = self.nodes[right_file].id.clone();
            let right_role =
                crate::plain::plain_role_for_file(&self.nodes[right_file]).to_ascii_lowercase();

            // Prefer distractors that are lead files of OTHER features, then other non-test files,
            // preferring distinct plain display roles before falling back to colliding roles.
            let mut candidates: Vec<usize> = explained
                .features
                .iter()
                .filter(|other| other.key != feature.key)
                .filter_map(|other| self.lead_file_of(other))
                .filter(|&f| f != right_file && !owned_files.contains(self.nodes[f].id.as_str()))
                .collect();
            let mut extra: Vec<usize> = non_test_files
                .iter()
                .copied()
                .filter(|&f| {
                    f != right_file
                        && !owned_files.contains(self.nodes[f].id.as_str())
                        && !candidates.contains(&f)
                })
                .collect();
            rng.shuffle(&mut candidates);
            rng.shuffle(&mut extra);
            candidates.extend(extra);

            let mut wrong_files: Vec<usize> = Vec::new();
            let mut fallback_files: Vec<usize> = Vec::new();
            let mut seen_ids: HashSet<String> = HashSet::from([right_id.clone()]);
            let mut seen_roles: HashSet<String> = HashSet::from([right_role]);
            for cand in candidates {
                if wrong_files.len() == CHOICES - 1 {
                    break;
                }
                let id = self.nodes[cand].id.clone();
                if !seen_ids.insert(id) {
                    continue;
                }
                let cand_role =
                    crate::plain::plain_role_for_file(&self.nodes[cand]).to_ascii_lowercase();
                if seen_roles.insert(cand_role) {
                    wrong_files.push(cand);
                } else {
                    fallback_files.push(cand);
                }
            }
            for cand in fallback_files {
                if wrong_files.len() == CHOICES - 1 {
                    break;
                }
                wrong_files.push(cand);
            }
            if wrong_files.len() < CHOICES - 1 {
                continue;
            }

            let wrong_choices: Vec<Choice> = wrong_files
                .into_iter()
                .map(|f| {
                    let path = self.nodes[f].id.clone();
                    Choice {
                        label: path.clone(),
                        id: path.clone(),
                        file: Some(path),
                    }
                })
                .collect();
            let Some((choices, answer)) = shuffle_choices_with_answer(
                rng,
                wrong_choices,
                Choice {
                    label: right_id.clone(),
                    id: right_id.clone(),
                    file: Some(right_id.clone()),
                },
            ) else {
                continue;
            };

            let prompt = match options.voice {
                Voice::Spoken => format!("which part handles this: {about}?"),
                Voice::Written => format!("Which part handles this: {about}?"),
            };
            let explanation = match options.voice {
                Voice::Spoken => format!(
                    "{right_id} handles {about} as part of {}",
                    feature.name.to_lowercase()
                ),
                Voice::Written => format!(
                    "{right_id} handles {about} as part of {}.",
                    feature.name.to_lowercase()
                ),
            };
            out.push(Question {
                kind: "feature_part",
                prompt,
                choices,
                answer,
                explanation,
                node: right_id,
                view: self.home_view_of(right_file),
            });
        }
        out
    }

    /// 2. "in <feature>, what happens right after <stage>?"
    fn next_stage_questions(
        &self,
        explained: &Explained,
        features_order: &[usize],
        non_test_files: &[usize],
        options: RehearseOptions,
        rng: &mut Rng,
    ) -> Vec<Question> {
        // Precompute `effective_stages()` once per feature instead of per inner iteration.
        let stages_by_feature: Vec<Vec<FeatureStage>> = explained
            .features
            .iter()
            .map(Feature::effective_stages)
            .collect();
        let all_stage_candidates: Vec<(String, usize, usize)> = stages_by_feature
            .iter()
            .flat_map(|stages| stages.iter())
            .filter_map(|st| {
                let lbl = st.title.trim().to_lowercase();
                if lbl.is_empty() {
                    return None;
                }
                let at = st
                    .functions
                    .first()
                    .and_then(|id| self.by_id.get(id).copied())?;
                let file = self.file_of[at]?;
                Some((lbl, at, file))
            })
            .collect();

        let mut out: Vec<Question> = Vec::new();
        for &f_idx in features_order {
            let feature = &explained.features[f_idx];
            let stages = &stages_by_feature[f_idx];
            if stages.len() < 2 {
                continue;
            }
            for pair in stages.windows(2) {
                let (prev_stage, next_stage) = (&pair[0], &pair[1]);
                let prev_node = prev_stage
                    .functions
                    .first()
                    .and_then(|id| self.by_id.get(id).copied());
                let next_node = next_stage
                    .functions
                    .first()
                    .and_then(|id| self.by_id.get(id).copied());
                let (Some(prev_at), Some(next_at)) = (prev_node, next_node) else {
                    continue;
                };
                let (Some(prev_file), Some(next_file)) =
                    (self.file_of[prev_at], self.file_of[next_at])
                else {
                    continue;
                };
                if options.distinct_files && prev_file == next_file {
                    continue;
                }
                let prev_title = prev_stage.title.trim().to_lowercase();
                let next_label = next_stage.title.trim().to_lowercase();
                if next_label.is_empty() {
                    continue;
                }

                // Collect distractors from shuffled stages across features, excluding both
                // `next_label` and `prev_title` so the prompt's stage is never offered.
                let mut distractors: Vec<Choice> = Vec::new();
                let mut used_files: HashSet<usize> = HashSet::from([prev_file, next_file]);
                let mut used_labels: HashSet<String> =
                    HashSet::from([next_label.clone(), prev_title.clone()]);

                let mut stage_pool = all_stage_candidates.clone();
                rng.shuffle(&mut stage_pool);
                for (lbl, at, file) in stage_pool {
                    if distractors.len() == CHOICES - 1 {
                        break;
                    }
                    if used_labels.contains(&lbl) {
                        continue;
                    }
                    if options.distinct_files && used_files.contains(&file) {
                        continue;
                    }
                    used_files.insert(file);
                    used_labels.insert(lbl.clone());
                    distractors.push(Choice {
                        label: lbl,
                        id: self.nodes[at].id.clone(),
                        file: Some(self.nodes[file].id.clone()),
                    });
                }
                // Fill remaining distractors from non-test files with distinct plain roles.
                let mut extra_files = non_test_files.to_vec();
                rng.shuffle(&mut extra_files);
                for f in extra_files {
                    if distractors.len() == CHOICES - 1 {
                        break;
                    }
                    if options.distinct_files && used_files.contains(&f) {
                        continue;
                    }
                    let lbl = crate::plain::plain_role_for_file(&self.nodes[f]).to_lowercase();
                    if lbl.is_empty() || used_labels.contains(&lbl) {
                        continue;
                    }
                    used_files.insert(f);
                    used_labels.insert(lbl.clone());
                    let path = self.nodes[f].id.clone();
                    distractors.push(Choice {
                        label: lbl,
                        id: path.clone(),
                        file: Some(path),
                    });
                }
                if distractors.len() < CHOICES - 1 {
                    continue;
                }

                let right_id = self.nodes[next_at].id.clone();
                let Some((choices, answer)) = shuffle_choices_with_answer(
                    rng,
                    distractors,
                    Choice {
                        label: next_label.clone(),
                        id: right_id,
                        file: Some(self.nodes[next_file].id.clone()),
                    },
                ) else {
                    continue;
                };

                let feat_name = feature.name.to_lowercase();
                let prompt = match options.voice {
                    Voice::Spoken => {
                        format!("in {feat_name}, what happens right after {prev_title}?")
                    }
                    Voice::Written => {
                        format!("In {feat_name}, what happens right after {prev_title}?")
                    }
                };
                let next_summary = next_stage.summary.trim().trim_end_matches('.');
                let explanation = match options.voice {
                    Voice::Spoken => format!(
                        "next comes {next_label} in {} — {next_summary}",
                        self.nodes[next_file].id
                    ),
                    Voice::Written => format!(
                        "Next comes {next_label} in {}: {next_summary}.",
                        self.nodes[next_file].id
                    ),
                };
                out.push(Question {
                    kind: "next_stage",
                    prompt,
                    choices,
                    answer,
                    explanation,
                    node: self.nodes[prev_at].id.clone(),
                    view: self.home_view_of(prev_file),
                });
                break; // at most 1 stage question per feature so rounds stay diverse
            }
        }
        out
    }

    /// 3. "if you change <hub>, which feature is affected?"
    fn hub_impact_questions(
        &self,
        explained: &Explained,
        non_test_files: &[usize],
        options: RehearseOptions,
        rng: &mut Rng,
    ) -> Vec<Question> {
        let mut out: Vec<Question> = Vec::new();
        if explained.features.len() < CHOICES {
            return out;
        }
        // Reuse `GraphIndex::file_links()` and compute transitive reverse
        // reachability from each hub so transitively dependent features are
        // never offered as "unaffected" wrong choices.
        let (file_used_by, _) = self.file_links();

        let mut candidate_hubs: Vec<usize> = non_test_files.to_vec();
        candidate_hubs.sort_by_key(|&f| (std::cmp::Reverse(self.users[f]), f));
        for hub_file in candidate_hubs.into_iter().take(12) {
            let mut dependents: HashSet<usize> = HashSet::from([hub_file]);
            let mut queue: VecDeque<usize> = VecDeque::from([hub_file]);
            while let Some(cur) = queue.pop_front() {
                if let Some(callers) = file_used_by.get(&cur) {
                    for &caller in callers {
                        if dependents.insert(caller) {
                            queue.push_back(caller);
                        }
                    }
                }
            }
            let feature_affected = |feature: &Feature| -> bool {
                feature
                    .files
                    .iter()
                    .any(|p| self.by_id.get(p).is_some_and(|f| dependents.contains(f)))
            };

            let mut affected: Vec<&Feature> = explained
                .features
                .iter()
                .filter(|f| feature_affected(f))
                .collect();
            let unaffected: Vec<&Feature> = explained
                .features
                .iter()
                .filter(|f| !feature_affected(f))
                .collect();
            if affected.is_empty() || unaffected.len() < CHOICES - 1 {
                continue;
            }
            rng.shuffle(&mut affected);
            let Some(right_feature) = affected.first().copied() else {
                continue;
            };
            // Pick a lead file for the right feature that differs from `hub_file` when distinct_files is on.
            let right_lead = right_feature
                .files
                .iter()
                .filter_map(|p| self.by_id.get(p).copied())
                .find(|&f| !options.distinct_files || f != hub_file)
                .or_else(|| self.lead_file_of(right_feature));
            let Some(right_file) = right_lead else {
                continue;
            };
            if options.distinct_files && right_file == hub_file {
                continue;
            }

            let mut wrong_choices: Vec<Choice> = Vec::new();
            let mut used_files: HashSet<usize> = HashSet::from([hub_file, right_file]);
            let mut used_labels: HashSet<String> =
                HashSet::from([right_feature.name.to_lowercase()]);
            let mut pool = unaffected;
            rng.shuffle(&mut pool);
            for other in pool {
                if wrong_choices.len() == CHOICES - 1 {
                    break;
                }
                let lbl = other.name.to_lowercase();
                if used_labels.contains(&lbl) {
                    continue;
                }
                let other_file = other
                    .files
                    .iter()
                    .filter_map(|p| self.by_id.get(p).copied())
                    .find(|&f| !options.distinct_files || !used_files.contains(&f));
                let Some(of) = other_file else {
                    continue;
                };
                used_files.insert(of);
                used_labels.insert(lbl.clone());
                let path = self.nodes[of].id.clone();
                wrong_choices.push(Choice {
                    label: lbl,
                    id: path.clone(),
                    file: Some(path),
                });
            }
            if wrong_choices.len() < CHOICES - 1 {
                continue;
            }

            let right_path = self.nodes[right_file].id.clone();
            let right_label = right_feature.name.to_lowercase();
            let Some((choices, answer)) = shuffle_choices_with_answer(
                rng,
                wrong_choices,
                Choice {
                    label: right_label.clone(),
                    id: right_path.clone(),
                    file: Some(right_path.clone()),
                },
            ) else {
                continue;
            };

            let hub_id = self.nodes[hub_file].id.clone();
            let hub_plain = crate::plain::plain_role_for_file(&self.nodes[hub_file]);
            let prompt = match options.voice {
                Voice::Spoken => {
                    format!("if you change `{hub_id}` ({hub_plain}), which feature is affected?")
                }
                Voice::Written => {
                    format!("If you change `{hub_id}` ({hub_plain}), which feature is affected?")
                }
            };
            let explanation = match options.voice {
                Voice::Spoken => {
                    format!("{right_label} relies on `{hub_id}` through `{right_path}`")
                }
                Voice::Written => {
                    format!("{right_label} relies on `{hub_id}` through `{right_path}`.")
                }
            };
            out.push(Question {
                kind: "hub_impact",
                prompt,
                choices,
                answer,
                explanation,
                node: hub_id,
                view: self.home_view_of(hub_file),
            });
        }
        out
    }
}
