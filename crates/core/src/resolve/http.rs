//! Joins a web app's requests to the server code that answers them, by
//! their web addresses: `postJson("/scans")` in the app and
//! `@router.post("")` under `APIRouter(prefix="/scans")` on the server.
//! See `extract/http.rs` for how both are found.
//!
//! Nothing in the code proves that a request reaches that server, so these
//! links are always marked as likely, never as certain.

use super::ProjectFile;
use crate::model::FileFacts;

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

/// One request and the routes that fit it best.
pub(crate) struct Fit {
    /// The file the request is in: its place in the list given to
    /// `fit_requests`.
    pub file: usize,
    /// The request's place in that file's `requests`.
    pub request: usize,
    /// The routes that fit best, as (file, place in that file's
    /// `routes`), at most one per answering definition. Empty when no
    /// route fits. More than two is too wide a guess to link.
    pub routes: Vec<RouteRef>,
}

/// A route: (file, its place in that file's `routes`).
pub(crate) type RouteRef = (usize, usize);

/// The most routes a request may fit and still be linked: the same
/// address in two servers can be either.
pub(crate) const MOST_ROUTES: usize = 2;

/// Fits every request of `files` to the routes of `files` by method and
/// address. Each entry is `(path, facts)`. Routes in test files are
/// ignored so tests are never linked as the server.
pub(crate) fn fit_requests(files: &[(&str, Option<&FileFacts>)]) -> Vec<Fit> {
    let mut answers: Vec<(Option<&str>, Vec<&str>, RouteRef)> = Vec::new();
    for (file, (path, facts)) in files.iter().enumerate() {
        let Some(facts) = facts else {
            continue;
        };
        if crate::lang::is_test_path(path) {
            continue;
        }
        for (place, route) in facts.routes.iter().enumerate() {
            answers.push((route.method.as_deref(), parts(&route.path), (file, place)));
        }
    }
    let mut fits = Vec::new();
    for (file, (_, facts)) in files.iter().enumerate() {
        let Some(facts) = facts else {
            continue;
        };
        for (place, request) in facts.requests.iter().enumerate() {
            let wanted = parts(&request.path);
            let mut best: Vec<RouteRef> = Vec::new();
            let mut best_fit = 0;
            for (method, answer, route) in &answers {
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
                // Two routes answered by the same definition count once.
                let answered_by = |&(f, r): &RouteRef| (f, route_def(files, f, r));
                let target = answered_by(route);
                if score == best_fit && !best.iter().any(|other| answered_by(other) == target) {
                    best.push(*route);
                }
            }
            fits.push(Fit {
                file,
                request: place,
                routes: best,
            });
        }
    }
    fits
}

/// The definition that answers route `route` of file `file`.
fn route_def(files: &[(&str, Option<&FileFacts>)], file: usize, route: usize) -> Option<usize> {
    files[file].1.and_then(|facts| facts.routes[route].in_def)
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
    let facts: Vec<(&str, Option<&FileFacts>)> = files
        .iter()
        .map(|file| (file.path.as_str(), file.facts.as_ref()))
        .collect();
    for fit in fit_requests(&facts) {
        if fit.routes.len() > MOST_ROUTES {
            continue;
        }
        let request = &facts[fit.file]
            .1
            .expect("a fit is made from facts")
            .requests[fit.request];
        let from = id(fit.file, request.in_def);
        for (file, route) in fit.routes {
            let target = id(file, route_def(&facts, file, route));
            if target != from {
                link(from, target, request.line);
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
