//! Joins a web app's requests to the server code that answers them, by
//! their web addresses: `postJson("/scans")` in the app and
//! `@router.post("")` under `APIRouter(prefix="/scans")` on the server.
//! See `extract/http.rs` for how both are found.
//!
//! Nothing in the code proves that a request reaches that server, so these
//! links are always marked as likely, never as certain.

use super::ProjectFile;

/// The parts of an address: `/scans/*/video` -> `scans`, `*`, `video`.
fn parts(path: &str) -> Vec<&str> {
    path.split('/').filter(|part| !part.is_empty()).collect()
}

/// How well a request's address fits one a server answers: higher is
/// better, `None` when they do not fit. A `*` fits any part. One of the
/// two may have up to two more parts at its start, like `/api` that the
/// server adds when it puts all its addresses under one.
fn fit(request: &[&str], answer: &[&str]) -> Option<usize> {
    let (long, short) = if request.len() >= answer.len() {
        (request, answer)
    } else {
        (answer, request)
    };
    let extra = long.len() - short.len();
    if extra > 2 || short.is_empty() {
        return None;
    }
    let mut fixed = 0;
    for (a, b) in long[extra..].iter().zip(short) {
        if *a == "*" || *b == "*" {
            continue;
        }
        if a != b {
            return None;
        }
        fixed += 1;
    }
    if fixed == 0 {
        return None;
    }
    Some(fixed * 4 + if extra == 0 { 2 } else { 0 })
}

/// Calls `link(from, to, line)` for each request and the code that
/// answers it. `def_ids[file][def]` is the graph id of a definition.
pub(super) fn link_requests(
    files: &[ProjectFile],
    def_ids: &[Vec<String>],
    link: &mut dyn FnMut(&str, &str, u32),
) {
    let id = |file: usize, def: Option<usize>| match def {
        Some(def) => def_ids[file][def].as_str(),
        None => files[file].path.as_str(),
    };
    let mut answers: Vec<(Option<&str>, Vec<&str>, &str)> = Vec::new();
    for (file, project_file) in files.iter().enumerate() {
        let Some(facts) = &project_file.facts else {
            continue;
        };
        for route in &facts.routes {
            answers.push((
                route.method.as_deref(),
                parts(&route.path),
                id(file, route.in_def),
            ));
        }
    }
    if answers.is_empty() {
        return;
    }
    for (file, project_file) in files.iter().enumerate() {
        let Some(facts) = &project_file.facts else {
            continue;
        };
        for request in &facts.requests {
            let wanted = parts(&request.path);
            let mut best: Vec<&str> = Vec::new();
            let mut best_fit = 0;
            for (method, answer, target) in &answers {
                if let (Some(a), Some(b)) = (request.method.as_deref(), method) {
                    if a != *b {
                        continue;
                    }
                }
                let Some(score) = fit(&wanted, answer) else {
                    continue;
                };
                if score > best_fit {
                    best_fit = score;
                    best.clear();
                }
                if score == best_fit && !best.contains(target) {
                    best.push(target);
                }
            }
            // The same address in two servers can be either; more than
            // two is too wide a guess to draw.
            if best.len() > 2 {
                continue;
            }
            let from = id(file, request.in_def);
            for target in best {
                if target != from {
                    link(from, target, request.line);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_fit_part_by_part() {
        let fits = |a: &str, b: &str| fit(&parts(a), &parts(b));
        assert!(fits("/scans", "/scans").is_some());
        assert!(fits("/scans/*/video", "/scans/*/video").is_some());
        assert!(fits("/api/scans", "/scans").is_some());
        assert!(fits("/scans/*", "/scans/*/video").is_none());
        assert!(fits("/scans", "/scan-projects").is_none());
        assert!(fits("/*", "/*").is_none());
        // The same length fits better than one with a part more.
        assert!(fits("/scans", "/scans") > fits("/scans", "/api/scans"));
    }
}
