//! Splits a project into the parts its top view shows: the programs it
//! holds (a web app, the server it talks to, a command-line tool...),
//! found from their manifests (see `manifest.rs`), and the tests,
//! documents, settings and scripts beside them. No AI involved.

use std::collections::BTreeMap;

use crate::lang::is_test_path;
use crate::manifest::{first_sentence, shorten, Family, Manifest};
use crate::model::NodeKind;

/// What kind of thing a part is. Listed in the order the parts are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PartKind {
    PhoneApp,
    DesktopApp,
    WebApp,
    Server,
    CommandLine,
    MachineLearning,
    Notebook,
    Library,
    /// Code with no manifest, one part per top folder.
    Code,
    /// Examples, demos, developer pages and speed tests.
    Extras,
    Scripts,
    Tests,
    Settings,
    Docs,
}

impl PartKind {
    /// The part's name when the project has one part of this kind.
    pub fn name(self) -> &'static str {
        match self {
            PartKind::PhoneApp => "Phone app",
            PartKind::DesktopApp => "Desktop app",
            PartKind::WebApp => "Web app",
            PartKind::Server => "Server",
            PartKind::CommandLine => "Command-line tool",
            PartKind::MachineLearning => "Machine learning",
            PartKind::Notebook => "Notebook",
            PartKind::Library => "Library",
            PartKind::Code => "Code",
            PartKind::Extras => "Extras",
            PartKind::Scripts => "Scripts",
            PartKind::Tests => "Tests",
            PartKind::Settings => "Settings",
            PartKind::Docs => "Docs",
        }
    }

    /// The start of the part's id in addresses. Tests, settings and docs
    /// keep the ids of the old layers, so saved links still open them.
    fn slug(self) -> &'static str {
        match self {
            PartKind::PhoneApp => "phone-app",
            PartKind::DesktopApp => "desktop-app",
            PartKind::WebApp => "web-app",
            PartKind::Server => "server",
            PartKind::CommandLine => "cli",
            PartKind::MachineLearning => "ml",
            PartKind::Notebook => "notebook",
            PartKind::Library => "library",
            PartKind::Code => "code",
            PartKind::Extras => "extras",
            PartKind::Scripts => "scripts",
            PartKind::Tests => TEST_PART,
            PartKind::Settings => "config",
            PartKind::Docs => "docs",
        }
    }

    /// `true` for a program or a library: code the project is made of,
    /// not tests, settings or documents about it.
    pub fn is_program(self) -> bool {
        self < PartKind::Extras
    }
}

/// The id of the part that holds the tests.
pub const TEST_PART: &str = "test";

/// One part of the project: a box of its top view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    /// Short id used in addresses, like `web-app` or `server-backend`.
    pub id: String,
    /// Plain words, like "Web app" or "Server (backend)".
    pub name: String,
    /// One or two plain sentences about what it is.
    pub description: String,
    pub kind: PartKind,
    /// The folder that holds most of its files, ending in `/`. Empty when
    /// its files are spread over the project.
    pub folder: String,
    /// The best-known library it is made with, like "React" or "FastAPI".
    pub made_with: Option<&'static str>,
    /// The manifest it was found from, like `backend/pyproject.toml`.
    pub manifest: Option<String>,
    /// `true` when an AI wrote its name and description (`und enrich`).
    pub named_by_ai: bool,
}

/// What `find_parts` needs to know about one file.
pub struct PartFile<'a> {
    pub path: &'a str,
    pub kind: NodeKind,
    /// The language of a code file, like `typescript` or `css`.
    pub language: Option<&'a str>,
}

/// Packages that tell what a program is, with the name people know them
/// by. The first kind that matches wins, so a web app that also runs a
/// small server is still a web app.
const TELLING_PACKAGES: &[(PartKind, &[(&str, &str)])] = &[
    (
        PartKind::PhoneApp,
        &[
            ("react-native", "React Native"),
            ("expo", "Expo"),
            ("@capacitor/core", "Capacitor"),
            ("@ionic/react", "Ionic"),
            ("@ionic/angular", "Ionic"),
            ("@ionic/vue", "Ionic"),
            ("@nativescript/core", "NativeScript"),
            ("kivy", "Kivy"),
        ],
    ),
    (
        PartKind::DesktopApp,
        &[
            ("electron", "Electron"),
            ("tauri", "Tauri"),
            ("pyqt5", "Qt"),
            ("pyqt6", "Qt"),
            ("pyside6", "Qt"),
            ("github.com/wailsapp/wails", "Wails"),
            ("gpui", "GPUI"),
            ("iced", "iced"),
            ("eframe", "egui"),
        ],
    ),
    (
        PartKind::WebApp,
        &[
            ("next", "Next.js"),
            ("nuxt", "Nuxt"),
            ("@remix-run/react", "Remix"),
            ("@sveltejs/kit", "SvelteKit"),
            ("astro", "Astro"),
            ("@angular/core", "Angular"),
            ("react", "React"),
            ("react-dom", "React"),
            ("vue", "Vue"),
            ("svelte", "Svelte"),
            ("solid-js", "Solid"),
            ("preact", "Preact"),
            ("lit", "Lit"),
            ("streamlit", "Streamlit"),
            ("gradio", "Gradio"),
            ("leptos", "Leptos"),
            ("yew", "Yew"),
            ("dioxus", "Dioxus"),
            ("vite", "Vite"),
        ],
    ),
    (
        PartKind::Server,
        &[
            ("fastapi", "FastAPI"),
            ("flask", "Flask"),
            ("django", "Django"),
            ("starlette", "Starlette"),
            ("litestar", "Litestar"),
            ("sanic", "Sanic"),
            ("tornado", "Tornado"),
            ("express", "Express"),
            ("fastify", "Fastify"),
            ("hono", "Hono"),
            ("koa", "Koa"),
            ("@nestjs/core", "NestJS"),
            ("@hapi/hapi", "hapi"),
            ("axum", "axum"),
            ("actix-web", "Actix Web"),
            ("rocket", "Rocket"),
            ("warp", "warp"),
            ("poem", "Poem"),
            ("tiny-http", "tiny_http"),
            ("github.com/gin-gonic/gin", "Gin"),
            ("github.com/labstack/echo", "Echo"),
            ("github.com/gofiber/fiber", "Fiber"),
            ("github.com/go-chi/chi", "chi"),
            ("github.com/gorilla/mux", "Gorilla"),
        ],
    ),
    (
        PartKind::MachineLearning,
        &[
            ("torch", "PyTorch"),
            ("tensorflow", "TensorFlow"),
            ("jax", "JAX"),
            ("keras", "Keras"),
            ("scikit-learn", "scikit-learn"),
            ("transformers", "Transformers"),
            ("ultralytics", "Ultralytics"),
            ("lightgbm", "LightGBM"),
            ("xgboost", "XGBoost"),
            ("onnxruntime", "ONNX Runtime"),
            ("candle-core", "Candle"),
            ("burn", "Burn"),
        ],
    ),
    (
        PartKind::CommandLine,
        &[
            ("clap", "clap"),
            ("click", "Click"),
            ("typer", "Typer"),
            ("commander", "Commander"),
            ("yargs", "yargs"),
            ("github.com/spf13/cobra", "Cobra"),
            ("github.com/urfave/cli", "urfave/cli"),
        ],
    ),
    (
        PartKind::Notebook,
        &[
            ("jupyter", "Jupyter"),
            ("jupyterlab", "Jupyter"),
            ("ipykernel", "Jupyter"),
            ("nbformat", "Jupyter"),
        ],
    ),
];

/// Folder names that tell what a program is when its packages do not.
const TELLING_FOLDERS: &[(PartKind, &[&str])] = &[
    (PartKind::Server, &["backend", "server", "api"]),
    (PartKind::WebApp, &["frontend", "web", "webapp", "client"]),
    (
        PartKind::MachineLearning,
        &["ml", "training", "model", "models"],
    ),
    (PartKind::Notebook, &["notebooks", "notebook", "eda"]),
    (PartKind::CommandLine, &["cli"]),
];

/// Folders of small helper programs, not part of any program.
const SCRIPT_FOLDERS: &[&str] = &["scripts", "script", "tools", "hack"];

/// Folders of code kept beside a program: (folder, name, what it is).
const EXTRA_FOLDERS: &[(&[&str], &str, &str)] = &[
    (
        &["examples", "example", "samples", "sample"],
        "Examples",
        "Examples of how to use the project.",
    ),
    (
        &["demo", "demos", "playground", "sandbox"],
        "Demos",
        "Small programs that show or try out parts of the project.",
    ),
    (
        &["dev", "devtools"],
        "Developer tools",
        "Pages and tools for the people who build the project, kept apart from what its users see.",
    ),
    (
        &["benches", "benchmarks", "bench"],
        "Speed tests",
        "Code that measures how fast the project is.",
    ),
    (
        &[
            "npm",
            "packaging",
            "installer",
            "homebrew",
            "debian",
            "snap",
            "flatpak",
        ],
        "Packaging",
        "Files that package the program so people can install it.",
    ),
];

/// Is this code file really settings for a tool, like `vite.config.ts`
/// or `.eslintrc.js`? Such files belong with the settings, not with the
/// program, and nothing in the program uses them.
pub fn is_settings_code(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    name.contains(".config.")
        || (name.starts_with('.') && name.contains("rc."))
        || matches!(
            name.as_str(),
            "setup.py" | "noxfile.py" | "gulpfile.js" | "gruntfile.js" | "vite-env.d.ts"
        )
}

/// Where a file goes, before parts get their names.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Place {
    /// The program of this manifest (its number in the list).
    Program(usize),
    /// A separate program subfolder inside a shared manifest (e.g. `server/`
    /// in a single-`package.json` full-stack app).
    SubProgram(usize, PartKind, String),
    /// Jupyter notebooks (`.ipynb`), grouped by their folder even without a manifest.
    Notebook(String),
    /// Structured dataset files (`.csv`, `.tsv`, `.parquet`, `.feather`).
    Datasets,
    /// Code with no manifest, by its top folder.
    Code(String),
    /// One of `EXTRA_FOLDERS`, by its number, and the folder found first.
    Extras(usize),
    Scripts,
    Tests,
    Settings,
    Docs,
}

/// The parts of a project, and for each file the number of its part.
pub fn find_parts(
    files: &[PartFile],
    manifests: &[Manifest],
    readmes: &BTreeMap<String, String>,
) -> (Vec<Part>, Vec<usize>) {
    let places: Vec<Place> = files.iter().map(|file| place_of(file, manifests)).collect();

    // Each place's files, so a part's folder can be worked out.
    let mut members: BTreeMap<&Place, Vec<&str>> = BTreeMap::new();
    for (file, place) in files.iter().zip(&places) {
        members.entry(place).or_default().push(file.path);
    }

    let mut parts: Vec<(Place, Part)> = members
        .iter()
        .map(|(&place, paths)| (place.clone(), make_part(place, paths, manifests, readmes)))
        .collect();
    parts.sort_by(|a, b| (a.1.kind, &a.1.folder).cmp(&(b.1.kind, &b.1.folder)));
    let sizes: BTreeMap<Place, usize> = members
        .iter()
        .map(|(&place, paths)| (place.clone(), paths.len()))
        .collect();
    tell_apart(&mut parts, &sizes, manifests);

    let number: BTreeMap<&Place, usize> = parts
        .iter()
        .enumerate()
        .map(|(number, (place, _))| (place, number))
        .collect();
    let part_of = places.iter().map(|place| number[place]).collect();
    (parts.into_iter().map(|(_, part)| part).collect(), part_of)
}

fn place_of(file: &PartFile, manifests: &[Manifest]) -> Place {
    if is_test_path(file.path) {
        return Place::Tests;
    }
    match file.kind {
        NodeKind::Document => return Place::Docs,
        NodeKind::Config => return Place::Settings,
        _ => {}
    }
    if file.language == Some("dataset") {
        return Place::Datasets;
    }
    if file.language == Some("notebook") || file.path.to_ascii_lowercase().ends_with(".ipynb") {
        let folder = file
            .path
            .rsplit_once('/')
            .map_or(String::new(), |(dir, _)| format!("{dir}/"));
        return Place::Notebook(folder);
    }
    if is_settings_code(file.path) {
        return Place::Settings;
    }
    let family = match file.language {
        Some("typescript" | "javascript" | "css" | "html" | "vue" | "svelte") => Some(Family::Js),
        Some("python") => Some(Family::Python),
        Some("rust") => Some(Family::Rust),
        Some("go") => Some(Family::Go),
        Some("shell") => return Place::Scripts,
        _ => None,
    };
    // The deepest manifest around the file, of its own language when it
    // has one: `ml/train.py` belongs to `ml/pyproject.toml`, not to the
    // `package.json` of the whole project. A file with none of its own
    // language belongs to a program folder around it, like the web page
    // inside a desktop app's Rust folder.
    let around = |same: bool| {
        manifests
            .iter()
            .enumerate()
            .filter(move |(_, manifest)| {
                if same {
                    family.is_none_or(|family| manifest.family == family)
                } else {
                    !manifest.folder.is_empty()
                }
            })
            .filter(|(_, manifest)| file.path.starts_with(&manifest.folder))
            .max_by_key(|(_, manifest)| manifest.folder.len())
    };
    let owner = around(true).or_else(|| around(false)).or_else(|| {
        matches!(file.language, Some("html" | "css")).then(|| {
            manifests
                .iter()
                .enumerate()
                .filter(|(_, manifest)| manifest.folder.is_empty())
                .max_by_key(|(_, manifest)| manifest.program)
        })?
    });
    let base = owner.map_or("", |(_, manifest)| manifest.folder.as_str());
    let first = file.path[base.len()..]
        .split_once('/')
        .map(|(folder, _)| folder);
    // The folder right below the program's own, or the program's folder
    // itself: `dev/` beside `src/`, or an `npm/` folder with its own
    // `package.json`.
    let own = base.trim_end_matches('/').rsplit('/').next();
    for folder in [first, own].into_iter().flatten() {
        let lower = folder.to_ascii_lowercase();
        if SCRIPT_FOLDERS.contains(&lower.as_str()) {
            return Place::Scripts;
        }
        if let Some(extra) = EXTRA_FOLDERS
            .iter()
            .position(|(names, _, _)| names.contains(&lower.as_str()))
        {
            return Place::Extras(extra);
        }
    }
    match owner {
        Some((number, manifest)) => {
            if program_kind(manifest).0 == PartKind::WebApp
                && server_framework(manifest).is_some()
                && first.is_some_and(|dir| {
                    matches!(dir.to_ascii_lowercase().as_str(), "server" | "backend")
                })
            {
                return Place::SubProgram(
                    number,
                    PartKind::Server,
                    format!("{}{}/", manifest.folder, first.expect("checked")),
                );
            }
            Place::Program(number)
        }
        None => Place::Code(first.map_or(String::new(), |folder| format!("{folder}/"))),
    }
}

/// Server framework named in `manifest`'s dependencies, if any.
fn server_framework(manifest: &Manifest) -> Option<&'static str> {
    let has = |package: &str| {
        manifest
            .deps
            .iter()
            .any(|dep| dep == package || dep.starts_with(&format!("{package}/")))
    };
    TELLING_PACKAGES
        .iter()
        .find(|(kind, _)| *kind == PartKind::Server)
        .and_then(|(_, packages)| packages.iter().find(|(package, _)| has(package)))
        .map(|(_, known_as)| *known_as)
}

/// The kind of program a manifest holds, and what it is made with.
fn program_kind(manifest: &Manifest) -> (PartKind, Option<&'static str>) {
    let has = |package: &str| {
        manifest
            .deps
            .iter()
            .any(|dep| dep == package || dep.starts_with(&format!("{package}/")))
    };
    for (kind, packages) in TELLING_PACKAGES {
        if *kind == PartKind::CommandLine && !manifest.program {
            continue;
        }
        if let Some((_, known_as)) = packages.iter().find(|(package, _)| has(package)) {
            return (*kind, Some(known_as));
        }
    }
    let folder = manifest
        .folder
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    for (kind, names) in TELLING_FOLDERS {
        if names.contains(&folder.as_str()) {
            return (*kind, None);
        }
    }
    if manifest.program {
        (PartKind::CommandLine, None)
    } else {
        (PartKind::Library, None)
    }
}

fn make_part(
    place: &Place,
    paths: &[&str],
    manifests: &[Manifest],
    readmes: &BTreeMap<String, String>,
) -> Part {
    let simple = |kind: PartKind, description: &str| Part {
        id: kind.slug().to_string(),
        name: kind.name().to_string(),
        description: description.to_string(),
        kind,
        folder: common_folder(paths),
        made_with: None,
        manifest: None,
        named_by_ai: false,
    };
    match place {
        Place::Tests => simple(
            PartKind::Tests,
            "Code that runs the project's code and checks the result.",
        ),
        Place::Settings => simple(
            PartKind::Settings,
            "Settings for the project and for the tools that build and check it.",
        ),
        Place::Docs => simple(PartKind::Docs, "Documents, such as README files."),
        Place::Datasets => Part {
            id: "datasets".to_string(),
            name: "Datasets".to_string(),
            description:
                "Structured data files (CSV, TSV, Parquet, Feather) read or written by the project."
                    .to_string(),
            kind: PartKind::Docs,
            folder: common_folder(paths),
            made_with: None,
            manifest: None,
            named_by_ai: false,
        },
        Place::Notebook(folder) => Part {
            id: if folder.is_empty() {
                PartKind::Notebook.slug().to_string()
            } else {
                format!("{}-{}", PartKind::Notebook.slug(), slug(folder))
                    .trim_end_matches('-')
                    .to_string()
            },
            name: PartKind::Notebook.name().to_string(),
            description: with_readme(
                program_description(PartKind::Notebook, Some("Jupyter")),
                folder,
                readmes,
            ),
            kind: PartKind::Notebook,
            folder: folder.clone(),
            made_with: Some("Jupyter"),
            manifest: None,
            named_by_ai: false,
        },
        Place::Scripts => simple(
            PartKind::Scripts,
            "Small programs that help set up, build, run or check the project.",
        ),
        Place::Extras(number) => {
            let (_, name, description) = EXTRA_FOLDERS[*number];
            Part {
                id: slug(name),
                name: name.to_string(),
                ..simple(PartKind::Extras, description)
            }
        }
        Place::Code(folder) => {
            let (name, description) = if folder.is_empty() {
                (
                    "Top-level code".to_string(),
                    "Code files in the project's own folder.".to_string(),
                )
            } else {
                (folder.clone(), format!("Code in {folder}."))
            };
            Part {
                id: format!("code-{}", slug(folder))
                    .trim_end_matches('-')
                    .to_string(),
                name,
                description: with_readme(description, folder, readmes),
                kind: PartKind::Code,
                folder: folder.clone(),
                made_with: None,
                manifest: None,
                named_by_ai: false,
            }
        }
        Place::Program(number) => {
            let manifest = &manifests[*number];
            let (kind, made_with) = program_kind(manifest);
            let folder = if manifest.folder.is_empty() {
                main_folder(paths)
            } else {
                manifest.folder.clone()
            };
            Part {
                id: kind.slug().to_string(),
                name: kind.name().to_string(),
                description: with_readme(
                    program_description(kind, made_with),
                    &manifest.folder,
                    readmes,
                ),
                kind,
                folder,
                made_with,
                manifest: Some(manifest.file.clone()),
                named_by_ai: false,
            }
        }
        Place::SubProgram(number, kind, folder) => {
            let manifest = &manifests[*number];
            let made_with = (*kind == PartKind::Server)
                .then(|| server_framework(manifest))
                .flatten();
            Part {
                id: kind.slug().to_string(),
                name: kind.name().to_string(),
                description: with_readme(program_description(*kind, made_with), folder, readmes),
                kind: *kind,
                folder: folder.clone(),
                made_with,
                manifest: Some(manifest.file.clone()),
                named_by_ai: false,
            }
        }
    }
}

fn program_description(kind: PartKind, made_with: Option<&str>) -> String {
    let with = |text: &str| match made_with {
        Some(name) => format!("{text}, made with {name}."),
        None => format!("{text}."),
    };
    match kind {
        PartKind::PhoneApp => with("The app people use on their phone"),
        PartKind::DesktopApp => with("The app people open on their computer"),
        PartKind::WebApp => with("The screens people use in a web browser"),
        PartKind::Server => with("Runs on a server and answers requests from apps"),
        PartKind::MachineLearning => with("Trains or runs a machine-learning model"),
        PartKind::Notebook => with("Interactive notebooks that analyze data and plot results"),
        PartKind::CommandLine => with("A program people run by typing a command in a terminal"),
        _ => "Code that other programs use. It does not run on its own.".to_string(),
    }
}

/// The names und gives parts, as `PartKind::name` and the extra folders
/// have them.
const UND_PART_NAMES: &[&str] = &[
    "Phone app",
    "Desktop app",
    "Web app",
    "Server",
    "Command-line tool",
    "Machine learning",
    "Notebook",
    "Library",
    "Code",
    "Extras",
    "Scripts",
    "Tests",
    "Settings",
    "Docs",
    "Datasets",
    "Top-level code",
];

/// A part's name as the desktop app shows it: "web app", "server
/// (admin)". Only the names und gives are lowercased. A part named after
/// its folder, or by an AI, keeps its name as it is.
pub fn spoken_part_name(name: &str) -> String {
    let extras = EXTRA_FOLDERS.iter().map(|(_, extra, _)| *extra);
    let given = UND_PART_NAMES.iter().copied().chain(extras).find(|given| {
        name == *given
            || name
                .strip_prefix(given)
                .is_some_and(|rest| rest.starts_with(" ("))
    });
    match given {
        Some(given) => format!("{}{}", given.to_lowercase(), &name[given.len()..]),
        None => name.to_string(),
    }
}

/// What a part is, as the desktop app says it after its name in the tour:
/// "there's the server, the code on a server that answers the apps, made
/// with FastAPI". Lowercase, without a period, and a noun for every
/// program, so it reads after "there's the ...". Other parts give the
/// first sentence of their description.
pub(crate) fn spoken_description(part: &Part) -> String {
    let default_desc = program_description(part.kind, part.made_with);
    // When a folder README, manifest description, or AI gave a specific
    // description (different from the generic fallback), surface it directly.
    if part.named_by_ai || !part.description.starts_with(&default_desc) {
        let sentence = first_sentence(&part.description).trim_end_matches('.');
        let spoken = lower_first_char(sentence);
        if !spoken.is_empty() {
            return match part.made_with {
                Some(name)
                    if !spoken
                        .to_ascii_lowercase()
                        .contains(&name.to_ascii_lowercase()) =>
                {
                    format!("{spoken}, made with {name}")
                }
                _ => spoken,
            };
        }
    }
    let with = |text: &str| match part.made_with {
        Some(name) => format!("{text}, made with {name}"),
        None => text.to_string(),
    };
    match part.kind {
        PartKind::PhoneApp => with("the app people use on their phone"),
        PartKind::DesktopApp => with("the app people open on their computer"),
        PartKind::WebApp => with("the screens people use in a web browser"),
        PartKind::Server => with("the code on a server that answers the apps"),
        PartKind::MachineLearning => with("code that trains or runs a machine-learning model"),
        PartKind::Notebook => with("interactive notebooks that analyze data and plot results"),
        PartKind::CommandLine => with("a program you run by typing a command in a terminal"),
        PartKind::Library => "code that other programs use".to_string(),
        _ => {
            let sentence = first_sentence(&part.description).trim_end_matches('.');
            lower_first_char(sentence)
        }
    }
}

fn lower_first_char(text: &str) -> String {
    let mut letters = text.chars();
    match letters.next() {
        Some(first) => first.to_lowercase().chain(letters).collect(),
        None => String::new(),
    }
}

/// Combines the folder's own README or manifest description with the generic
/// fallback. The README of the whole project (`folder == ""`) is about all of
/// it, so it is left out here. When a folder has its own description, it leads
/// so callers showing `first_sentence(&part.description)` display the real
/// project-specific description instead of generic boilerplate.
fn with_readme(description: String, folder: &str, readmes: &BTreeMap<String, String>) -> String {
    match readmes.get(folder).filter(|_| !folder.is_empty()) {
        Some(readme) => {
            let readme_line = shorten(first_sentence(readme), 200);
            if description.starts_with("Code in ")
                || description.starts_with("Code that other programs use.")
            {
                clean_join_sentences(&[&readme_line])
            } else {
                clean_join_sentences(&[&readme_line, &description])
            }
        }
        None => clean_join_sentences(&[&description]),
    }
}

/// Join sentence fragments cleanly without double punctuation or repeated
/// sentences.
pub(crate) fn clean_join_sentences(fragments: &[&str]) -> String {
    let mut kept: Vec<String> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for fragment in fragments {
        for raw in split_sentences(fragment) {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            let norm = normalize_sentence(trimmed);
            if norm.is_empty() {
                continue;
            }
            // Drop if identical to, or already contained in, an earlier sentence.
            if seen
                .iter()
                .any(|prev| prev == &norm || prev.contains(&norm))
            {
                continue;
            }
            // If this sentence completely expands an earlier shorter fragment, replace it.
            if let Some(pos) = seen.iter().position(|prev| norm.contains(prev.as_str())) {
                seen[pos] = norm;
                kept[pos] = ensure_period(trimmed);
            } else {
                seen.push(norm);
                kept.push(ensure_period(trimmed));
            }
        }
    }
    kept.join(" ")
}

fn split_sentences(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = text.trim();
    while !rest.is_empty() {
        let first = first_sentence(rest);
        out.push(first.trim());
        rest = rest[first.len()..].trim_start();
    }
    out
}

fn normalize_sentence(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn ensure_period(text: &str) -> String {
    let trimmed = text.trim_end();
    if trimmed.ends_with(['.', '!', '?', '…']) {
        trimmed.to_string()
    } else {
        format!("{trimmed}.")
    }
}

/// Parts that share a kind name get a short, distinct qualifier after it:
/// their clean package name (e.g. `@scope/core` -> `core`) or a concise
/// unique folder suffix (e.g. `crates/core`, `viewer`). Every colliding part
/// is qualified so two parts of the same kind never read as "the library
/// (plugin) to the library".
fn tell_apart(
    parts: &mut [(Place, Part)],
    _sizes: &BTreeMap<Place, usize>,
    manifests: &[Manifest],
) {
    let mut by_name: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (number, (_, part)) in parts.iter().enumerate() {
        by_name.entry(part.name.clone()).or_default().push(number);
    }
    for numbers in by_name.values().filter(|numbers| numbers.len() > 1) {
        let qualifiers = distinct_part_qualifiers(numbers, parts, manifests);
        for (&number, which) in numbers.iter().zip(qualifiers) {
            let (_, part) = &mut parts[number];
            part.name = format!("{} ({which})", part.name);
            part.id = format!("{}-{}", part.id, slug(&which));
        }
    }
}

/// Computes short, distinct qualifiers for a group of parts that share a base
/// `PartKind` name, preferring clean manifest package names and concise folder
/// suffixes over long nested workspace paths.
fn distinct_part_qualifiers(
    numbers: &[usize],
    parts: &[(Place, Part)],
    manifests: &[Manifest],
) -> Vec<String> {
    let raw_folders: Vec<String> = numbers
        .iter()
        .map(|&n| parts[n].1.folder.trim_end_matches('/').to_string())
        .collect();
    let pkg_names: Vec<Option<&str>> = numbers
        .iter()
        .map(|&n| match &parts[n].0 {
            Place::Program(m) => manifests[*m]
                .name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty()),
            _ => None,
        })
        .collect();

    // Pass 1: clean short package names when every part in the group has one
    // (or short trailing folder segment for deep paths).
    let short_candidates: Vec<String> = numbers
        .iter()
        .enumerate()
        .map(|(i, _)| {
            if let Some(pkg) = pkg_names[i] {
                return clean_package_short_name(pkg);
            }
            let folder = &raw_folders[i];
            if folder.is_empty() {
                "top folder".to_string()
            } else {
                let segs: Vec<&str> = folder.split('/').filter(|s| !s.is_empty()).collect();
                if segs.len() <= 2 {
                    folder.clone()
                } else {
                    segs.last().copied().unwrap_or(folder).to_string()
                }
            }
        })
        .collect();
    if all_unique_ci(&short_candidates) {
        return short_candidates;
    }

    // Pass 2: full manifest package names when available, falling back to
    // progressively deeper trailing folder suffixes.
    let max_depth = raw_folders
        .iter()
        .map(|f| f.split('/').filter(|s| !s.is_empty()).count())
        .max()
        .unwrap_or(0);
    for depth in 2..=max_depth.max(2) {
        let candidates: Vec<String> = numbers
            .iter()
            .enumerate()
            .map(|(i, _)| {
                let folder = &raw_folders[i];
                if folder.is_empty() {
                    pkg_names[i]
                        .map(str::to_string)
                        .unwrap_or_else(|| "top folder".to_string())
                } else {
                    let segs: Vec<&str> = folder.split('/').filter(|s| !s.is_empty()).collect();
                    let start = segs.len().saturating_sub(depth);
                    segs[start..].join("/")
                }
            })
            .collect();
        if all_unique_ci(&candidates) {
            return candidates;
        }
    }

    // Final fallback: raw folder or package name.
    numbers
        .iter()
        .enumerate()
        .map(|(i, _)| {
            if !raw_folders[i].is_empty() {
                raw_folders[i].clone()
            } else {
                pkg_names[i]
                    .map(str::to_string)
                    .unwrap_or_else(|| "top folder".to_string())
            }
        })
        .collect()
}

/// `@understand-anything/core` -> `core`; `github.com/org/repo/pkg` -> `pkg`.
fn clean_package_short_name(pkg: &str) -> String {
    let trimmed = pkg.trim();
    if let Some((_, short)) = trimmed.rsplit_once('/') {
        if !short.is_empty() {
            return short.to_string();
        }
    }
    trimmed.to_string()
}

fn all_unique_ci(items: &[String]) -> bool {
    let mut seen = std::collections::HashSet::with_capacity(items.len());
    items
        .iter()
        .all(|item| !item.is_empty() && seen.insert(item.to_ascii_lowercase()))
}

/// The folder all the paths share, ending in `/`; empty when none.
fn common_folder(paths: &[&str]) -> String {
    let Some(first) = paths.first() else {
        return String::new();
    };
    let mut common = first
        .rsplit_once('/')
        .map_or(String::new(), |(folder, _)| format!("{folder}/"));
    for path in paths {
        while !path.starts_with(&common) {
            let shorter = common.trim_end_matches('/');
            common = shorter
                .rsplit_once('/')
                .map_or(String::new(), |(folder, _)| format!("{folder}/"));
        }
    }
    common
}

/// The top folder that holds most of the paths, when it holds at least
/// three in five of them. Empty otherwise.
fn main_folder(paths: &[&str]) -> String {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for path in paths {
        if let Some((folder, _)) = path.split_once('/') {
            *counts.entry(folder).or_insert(0) += 1;
        }
    }
    counts
        .into_iter()
        .max_by_key(|&(_, count)| count)
        .filter(|&(_, count)| count * 5 >= paths.len() * 3)
        .map_or(String::new(), |(folder, _)| format!("{folder}/"))
}

/// Lowercase letters, digits and `-`: "crates/core" -> "crates-core".
fn slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(folder: &str, family: Family, deps: &[&str], program: bool) -> Manifest {
        Manifest {
            folder: folder.to_string(),
            file: format!("{folder}manifest"),
            family,
            name: None,
            deps: deps.iter().map(|dep| dep.to_string()).collect(),
            program,
        }
    }

    fn file(path: &str) -> PartFile<'_> {
        let extension = path.rsplit('.').next().unwrap_or("");
        let (kind, language) = match extension {
            "md" => (NodeKind::Document, None),
            "json" | "toml" => (NodeKind::Config, None),
            "ts" | "tsx" | "mjs" => (NodeKind::File, Some("typescript")),
            "py" => (NodeKind::File, Some("python")),
            "rs" => (NodeKind::File, Some("rust")),
            "sh" => (NodeKind::File, Some("shell")),
            "html" => (NodeKind::File, Some("html")),
            _ => (NodeKind::File, None),
        };
        PartFile {
            path,
            kind,
            language,
        }
    }

    /// The name of each file's part.
    fn sorted(paths: &[&str], manifests: &[Manifest]) -> Vec<(String, String)> {
        let files: Vec<PartFile> = paths.iter().map(|path| file(path)).collect();
        let (parts, part_of) = find_parts(&files, manifests, &BTreeMap::new());
        paths
            .iter()
            .zip(part_of)
            .map(|(path, part)| (path.to_string(), parts[part].name.clone()))
            .collect()
    }

    #[test]
    fn a_web_app_its_server_and_its_model_are_three_parts() {
        let manifests = [
            manifest("", Family::Js, &["react", "vite"], false),
            manifest("backend/", Family::Python, &["fastapi", "torch"], false),
            manifest("ml/", Family::Python, &["numpy", "torch"], false),
        ];
        let got = sorted(
            &[
                "src/main.tsx",
                "src/features/api/scans.ts",
                "index.html",
                "vite.config.ts",
                "backend/app/main.py",
                "backend/tests/test_scans.py",
                "ml/inference/run.py",
                "dev/scan-test/main.tsx",
                "scripts/dev.sh",
                "scripts/viewport.mjs",
                "README.md",
                "package.json",
            ],
            &manifests,
        );
        let part = |path: &str| got.iter().find(|(p, _)| p == path).unwrap().1.as_str();
        assert_eq!(part("src/main.tsx"), "Web app");
        assert_eq!(part("index.html"), "Web app");
        assert_eq!(part("src/features/api/scans.ts"), "Web app");
        assert_eq!(part("backend/app/main.py"), "Server");
        assert_eq!(part("ml/inference/run.py"), "Machine learning");
        assert_eq!(part("backend/tests/test_scans.py"), "Tests");
        assert_eq!(part("dev/scan-test/main.tsx"), "Developer tools");
        assert_eq!(part("scripts/dev.sh"), "Scripts");
        assert_eq!(part("scripts/viewport.mjs"), "Scripts");
        assert_eq!(part("vite.config.ts"), "Settings");
        assert_eq!(part("README.md"), "Docs");
        assert_eq!(part("package.json"), "Settings");
    }

    #[test]
    fn a_rust_program_is_a_command_line_tool_and_crates_are_told_apart() {
        let manifests = [
            manifest("crates/cli/", Family::Rust, &["clap"], true),
            manifest("crates/core/", Family::Rust, &["serde"], false),
            manifest("crates/store/", Family::Rust, &["rusqlite"], false),
        ];
        let got = sorted(
            &[
                "crates/cli/src/main.rs",
                "crates/core/src/lib.rs",
                "crates/store/src/lib.rs",
            ],
            &manifests,
        );
        assert_eq!(got[0].1, "Command-line tool");
        assert_eq!(got[1].1, "Library (crates/core)");
        assert_eq!(got[2].1, "Library (crates/store)");
    }

    #[test]
    fn code_without_a_manifest_is_split_by_top_folder() {
        let got = sorted(&["app/main.py", "lib/util.py", "run.py"], &[]);
        assert_eq!(got[0].1, "app/");
        assert_eq!(got[1].1, "lib/");
        assert_eq!(got[2].1, "Top-level code");
    }

    #[test]
    fn ids_are_stable_words() {
        let manifests = [manifest("backend/", Family::Python, &["fastapi"], false)];
        let files = [file("backend/app/main.py"), file("tests/test_a.py")];
        let (parts, _) = find_parts(&files, &manifests, &BTreeMap::new());
        let ids: Vec<&str> = parts.iter().map(|part| part.id.as_str()).collect();
        assert_eq!(ids, ["server", "test"]);
        assert_eq!(parts[0].folder, "backend/");
        assert_eq!(
            parts[0].description,
            "Runs on a server and answers requests from apps, made with FastAPI."
        );
    }

    #[test]
    fn glued_and_duplicate_part_descriptions_are_deduplicated() {
        assert_eq!(
            clean_join_sentences(&[
                "Runs on a server.",
                "Runs on a server.",
                "Handles scan uploads",
            ]),
            "Runs on a server. Handles scan uploads."
        );
        let mut readmes = BTreeMap::new();
        readmes.insert(
            "backend/".to_string(),
            "Runs on a server and answers requests from apps, made with FastAPI.".to_string(),
        );
        let manifests = [manifest("backend/", Family::Python, &["fastapi"], false)];
        let files = [file("backend/app/main.py")];
        let (parts, _) = find_parts(&files, &manifests, &readmes);
        assert_eq!(
            parts[0].description,
            "Runs on a server and answers requests from apps, made with FastAPI."
        );
    }

    #[test]
    fn the_app_lowercases_only_the_names_und_gives() {
        for kind in [
            PartKind::PhoneApp,
            PartKind::DesktopApp,
            PartKind::WebApp,
            PartKind::Server,
            PartKind::CommandLine,
            PartKind::MachineLearning,
            PartKind::Notebook,
            PartKind::Library,
            PartKind::Code,
            PartKind::Extras,
            PartKind::Scripts,
            PartKind::Tests,
            PartKind::Settings,
            PartKind::Docs,
        ] {
            assert_eq!(spoken_part_name(kind.name()), kind.name().to_lowercase());
        }
        for (_, name, _) in EXTRA_FOLDERS {
            assert_eq!(spoken_part_name(name), name.to_lowercase());
        }
        assert_eq!(spoken_part_name("Datasets"), "datasets");
        assert_eq!(spoken_part_name("Web app (admin)"), "web app (admin)");
        assert_eq!(spoken_part_name("Top-level code"), "top-level code");
        // A folder's name and a name an AI gave stay as they are.
        assert_eq!(spoken_part_name("Frontend/"), "Frontend/");
        assert_eq!(spoken_part_name("Scan server"), "Scan server");
        assert_eq!(spoken_part_name("Servers"), "Servers");
    }

    #[test]
    fn single_manifest_with_react_and_koa_splits_server_folder() {
        let manifests = [manifest("", Family::Js, &["react", "koa"], false)];
        let files = [
            file("app/stores/DocumentsStore.ts"),
            file("server/routes/api/documents.ts"),
            file("server/routes/api/documents.test.ts"),
        ];
        let (parts, part_of) = find_parts(&files, &manifests, &BTreeMap::new());
        assert_eq!(parts[part_of[0]].kind, PartKind::WebApp);
        assert_eq!(parts[part_of[1]].kind, PartKind::Server);
        assert_eq!(parts[part_of[1]].folder, "server/");
        assert_eq!(parts[part_of[1]].made_with, Some("Koa"));
        assert_eq!(parts[part_of[2]].kind, PartKind::Tests);
    }

    #[test]
    fn monorepo_libraries_all_get_clean_distinct_package_names() {
        let mut root_plugin = manifest("understand-anything-plugin/", Family::Js, &[], false);
        root_plugin.name = Some("understand-anything-plugin".to_string());
        let mut core_pkg = manifest(
            "understand-anything-plugin/packages/core/",
            Family::Js,
            &[],
            false,
        );
        core_pkg.name = Some("@understand-anything/core".to_string());
        let mut viewer_pkg = manifest(
            "understand-anything-plugin/packages/viewer/",
            Family::Js,
            &["commander"],
            true,
        );
        viewer_pkg.name = Some("@understand-anything/viewer".to_string());

        let manifests = [root_plugin, core_pkg, viewer_pkg];
        // Make `core` much larger than `plugin` to ensure BOTH still get distinct qualifiers.
        let got = sorted(
            &[
                "understand-anything-plugin/src/index.ts",
                "understand-anything-plugin/packages/core/src/a.ts",
                "understand-anything-plugin/packages/core/src/b.ts",
                "understand-anything-plugin/packages/core/src/c.ts",
                "understand-anything-plugin/packages/core/src/d.ts",
                "understand-anything-plugin/packages/viewer/src/cli.ts",
            ],
            &manifests,
        );
        assert_eq!(got[0].1, "Library (understand-anything-plugin)");
        assert_eq!(got[1].1, "Library (core)");
        assert_eq!(got[5].1, "Command-line tool");
    }
}
