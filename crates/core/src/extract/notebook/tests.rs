use super::*;
use crate::model::DataAccess;

#[test]
fn extracts_sections_imports_dataset_refs_and_outputs() {
    let tiny_png_b64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
    let nb = serde_json::json!({
        "nbformat": 4,
        "nbformat_minor": 4,
        "metadata": {},
        "cells": [
            {
                "cell_type": "markdown",
                "source": ["# NBA Analysis\n", "\n", "Checks whether superstar moves raise win percentage."]
            },
            {
                "cell_type": "markdown",
                "source": ["## Data Loading\n", "Reads the processed CSV tables."]
            },
            {
                "cell_type": "code",
                "source": [
                    "%matplotlib inline\n",
                    "import pandas as pd\n",
                    "import plots as pl\n",
                    "df = pd.read_csv('data/clean.csv')\n"
                ],
                "outputs": []
            },
            {
                "cell_type": "markdown",
                "source": ["### Q1: Win Percentage Comparison\n"]
            },
            {
                "cell_type": "code",
                "source": [
                    "plt.title('Win % by move')\n",
                    "pl.plot_moves(df)\n"
                ],
                "outputs": [
                    {
                        "output_type": "display_data",
                        "data": {
                            "image/png": tiny_png_b64,
                            "text/plain": "<Figure size 640x480>"
                        }
                    },
                    {
                        "output_type": "display_data",
                        "data": {
                            "text/html": "<table class=\"dataframe\"><thead><tr><th>Team</th><th>Delta</th></tr></thead><tbody><tr><td>MIA</td><td>+0.15</td></tr></tbody></table>"
                        }
                    }
                ]
            }
        ]
    });

    let raw = nb.to_string();
    let extracted = extract_notebook(&raw).expect("extract notebook");
    assert!(extracted
        .facts
        .doc
        .as_deref()
        .is_some_and(|d| d.contains("NBA Analysis")));
    let sec_names: Vec<&str> = extracted
        .facts
        .defs
        .iter()
        .filter(|d| d.kind == DefKind::NotebookSection)
        .map(|d| d.name.as_str())
        .collect();
    assert_eq!(
        sec_names,
        vec!["Data Loading", "Q1: Win Percentage Comparison"]
    );
    assert!(extracted.facts.imports.iter().any(|i| i.source == "plots"));
    assert!(extracted
        .facts
        .data_files
        .iter()
        .any(|d| d.path == "data/clean.csv" && d.access == DataAccess::Read));
    assert_eq!(extracted.artifacts.len(), 2);
    assert_eq!(extracted.artifacts[0].kind, ArtifactKind::Plot);
    assert_eq!(
        extracted.artifacts[0].caption.as_deref(),
        Some("Win % by move")
    );
    assert_eq!(extracted.artifacts[1].kind, ArtifactKind::Table);
    assert_eq!(
        stitch_python_source(&raw).as_deref(),
        Some(extracted.stitched_python.as_str())
    );
}

#[test]
fn ast_python_extraction_handles_multiline_io_and_parent_sys_path() {
    let nb = serde_json::json!({
        "nbformat": 4,
        "nbformat_minor": 4,
        "metadata": {},
        "cells": [
            {
                "cell_type": "code",
                "source": [
                    "import sys\n",
                    "sys.path.insert(0, \"..\")\n",
                    "sys.path.append(\"../helpers\")\n",
                    "df = pd.read_csv(\n",
                    "    \"../data/raw.csv\"\n",
                    ")\n",
                    "df.to_csv(\n",
                    "    \"../data/clean.csv\",\n",
                    "    index=False,\n",
                    ")\n"
                ],
                "outputs": []
            }
        ]
    });
    let extracted = extract_notebook(&nb.to_string()).expect("extract");
    assert_eq!(extracted.facts.python_sys_paths, vec!["..", "../helpers"]);
    assert!(extracted
        .facts
        .data_files
        .iter()
        .any(|d| d.path == "../data/raw.csv" && d.access == DataAccess::Read));
    assert!(extracted
        .facts
        .data_files
        .iter()
        .any(|d| d.path == "../data/clean.csv" && d.access == DataAccess::Write));
}

#[test]
fn into_visual_inputs_disambiguates_section_colliding_with_function_name() {
    let nb = serde_json::json!({
        "nbformat": 4,
        "nbformat_minor": 4,
        "metadata": {},
        "cells": [
            {
                "cell_type": "code",
                "source": ["def Setup():\n", "    return 1\n"],
                "outputs": [
                    {
                        "output_type": "display_data",
                        "data": {
                            "text/html": "<table><thead><tr><th>A</th><th>B</th></tr></thead><tbody><tr><td>1</td><td>2</td></tr></tbody></table>"
                        }
                    }
                ]
            }
        ]
    });
    let extracted = extract_notebook(&nb.to_string()).expect("extract");
    let (_facts, _stitched, visuals) = extracted.into_visual_inputs("nb.ipynb");
    assert_eq!(visuals.len(), 1);
    assert_eq!(visuals[0].target_node, "nb.ipynb#Setup~2");
}

#[test]
fn cell_source_returns_cell_text_and_language_filename() {
    let nb = serde_json::json!({
        "nbformat": 4,
        "metadata": { "language_info": { "name": "python" } },
        "cells": [
            { "cell_type": "markdown", "source": ["# Title\n"] },
            { "cell_type": "code", "source": ["x = 1\n", "y = 2\n"] }
        ]
    });
    let raw = nb.to_string();
    assert_eq!(
        cell_source(&raw, None),
        Some(("x = 1\ny = 2\n".into(), "cell.py"))
    );
    assert_eq!(
        cell_source(&raw, Some(0)),
        Some(("# Title\n".into(), "cell.md"))
    );
    assert_eq!(cell_source(&raw, Some(99)), None);
}
