use std::path::Path;

use super::projection::View;
use super::*;
use crate::extract::extract;
use crate::lang::{classify, FileClass};
use crate::layout_stack::StackProjection;
use crate::manifest::{Family, Manifest};
use crate::model::FileFacts;
use crate::requests::{find_requests, Requests};
use crate::resolve::{build_graph, ProjectFile};

/// Like board A1: a web app whose `main.tsx` calls into `api.ts`, where
/// five functions use `client.ts` to send four requests, and a FastAPI
/// server with four handlers in `scans.py` and its `app` in `main.py`.
pub(crate) const SAMPLE: &[(&str, &str)] = &[
    (
        "web/src/main.tsx",
        "import { listScans } from './api';\nexport function start() {\n  listScans();\n}\nstart();\n",
    ),
    (
        "web/src/client.ts",
        "export async function getJson(path: string) {\n  const answer = await window.fetch(path);\n  return answer.json();\n}\n\
         export async function postJson(path: string, body: unknown) {\n  const answer = await window.fetch(path, { method: 'POST', body: JSON.stringify(body) });\n  return answer.json();\n}\n",
    ),
    (
        "web/src/api.ts",
        "import { getJson, postJson } from './client';\n\
         export function createScan(name: string) {\n  return postJson('/scans', { name });\n}\n\
         export function uploadVideo(id: string, video: Blob) {\n  return postJson(`/scans/${id}/video`, video);\n}\n\
         export function getScan(id: string) {\n  return getJson(`/scans/${id}`);\n}\n\
         export function listScans() {\n  return getJson('/scans');\n}\n\
         export function deleteScan(name: string) {\n  return createScan(name);\n}\n",
    ),
    ("server/main.py", "from fastapi import FastAPI\n\napp = FastAPI()\n"),
    (
        "server/scans.py",
        "from main import app\n\n\
         @app.post(\"/scans\")\ndef create_scan():\n    pass\n\n\
         @app.post(\"/scans/{scan_id}/video\")\ndef upload_video(scan_id: str):\n    pass\n\n\
         @app.get(\"/scans/{scan_id}\")\ndef get_scan(scan_id: str):\n    pass\n\n\
         @app.get(\"/scans\")\ndef list_scans():\n    pass\n",
    ),
];

/// The graph and the requests of `sources`. Files under `web/` are a
/// React web app, files under `server/` a FastAPI server.
pub(crate) fn project(sources: &[(String, String)]) -> (GraphIndex, Requests) {
    let mut files: Vec<ProjectFile> = sources
        .iter()
        .map(|(path, source)| {
            let class = classify(path).unwrap();
            let facts = match class {
                FileClass::Code(_, grammar) => Some(extract(grammar, source).unwrap()),
                _ => None,
            };
            ProjectFile {
                path: path.clone(),
                class,
                facts,
                loc: Some(crate::extract::count_lines(source)),
            }
        })
        .collect();
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let mut graph = build_graph(Path::new("/none"), &files).graph;
    let has = |folder: &str| sources.iter().any(|(path, _)| path.starts_with(folder));
    if has("web/") {
        graph.manifests.push(Manifest {
            folder: "web/".to_string(),
            file: "web/package.json".to_string(),
            family: Family::Js,
            name: None,
            deps: vec!["react".to_string()],
            program: false,
        });
    }
    if has("server/") {
        graph.manifests.push(Manifest {
            folder: "server/".to_string(),
            file: "server/pyproject.toml".to_string(),
            family: Family::Python,
            name: None,
            deps: vec!["fastapi".to_string()],
            program: false,
        });
    }
    let index = GraphIndex::new(graph);
    let facts: Vec<(String, FileFacts)> = files
        .iter()
        .filter_map(|file| Some((file.path.clone(), file.facts.clone()?)))
        .collect();
    let requests = find_requests(&index, &facts);
    (index, requests)
}

pub(crate) fn owned(sources: &[(&str, &str)]) -> Vec<(String, String)> {
    sources
        .iter()
        .map(|(path, source)| (path.to_string(), source.to_string()))
        .collect()
}

fn sample() -> (GraphIndex, PartsScene) {
    let (index, requests) = project(&owned(SAMPLE));
    let scene = build_parts(&index, &requests).expect("the sample fits");
    (index, scene)
}

fn name(index: &GraphIndex, node: usize) -> &str {
    &index.nodes()[node].name
}

fn files<'a>(index: &'a GraphIndex, ground: &PartsGround) -> Vec<&'a str> {
    ground
        .slabs
        .iter()
        .map(|slab| index.nodes()[slab.file].id.as_str())
        .collect()
}

fn blocks<'a>(index: &'a GraphIndex, slab: &PartsSlab) -> Vec<&'a str> {
    slab.blocks
        .iter()
        .map(|block| index.nodes()[block.node].name.as_str())
        .collect()
}

pub(crate) fn overlap(a: &Box3, b: &Box3) -> bool {
    let (a_low, a_high, b_low, b_high) = (a.low(), a.high(), b.low(), b.high());
    (0..3).all(|axis| a_low[axis] < b_high[axis] - 1e-3 && b_low[axis] < a_high[axis] - 1e-3)
}

pub(crate) fn assert_no_box_overlaps(scene: &PartsScene) {
    let items = scene.items();
    for (number, &a) in items.iter().enumerate() {
        for &b in &items[number + 1..] {
            assert!(
                !overlap(&scene.area(a), &scene.area(b)),
                "{a:?} and {b:?} overlap"
            );
        }
    }
}

/// Every ground is only as large as what stands on it, plus the same
/// margin on all four sides, and each row of slabs is centered on it.
/// On the sending ground the ends of the bridges count too.
fn assert_grounds_are_compact(scene: &PartsScene) {
    for (g, ground) in scene.grounds.iter().enumerate() {
        let mut content = ground.slabs[0].area;
        for slab in &ground.slabs {
            content = content.union(&slab.area);
        }
        if ground.side == GroundSide::Sends {
            for bridge in &scene.bridges {
                let end = Box3 {
                    z: content.z,
                    depth: 0.0,
                    ..bridge.area
                };
                content = content.union(&end);
            }
        }
        let a = ground.area;
        let margins = [
            content.x - a.x,
            a.x + a.width - (content.x + content.width),
            content.z - a.z,
            a.z + a.depth - (content.z + content.depth),
        ];
        for margin in margins {
            assert!(
                (margin - margins[0]).abs() < 0.01 && margin <= GROUND_MARGIN + 0.01,
                "ground {g} has the margins {margins:?}"
            );
        }
        let middle = a.x + a.width / 2.0;
        let rows: BTreeSet<usize> = ground.slabs.iter().map(|slab| slab.row).collect();
        for row in rows {
            let slabs: Vec<&PartsSlab> =
                ground.slabs.iter().filter(|slab| slab.row == row).collect();
            let left = slabs[0].area.x;
            let last = slabs[slabs.len() - 1].area;
            let right = last.x + last.width;
            assert!(
                ((left + right) / 2.0 - middle).abs() < 0.01,
                "row {row} of ground {g} is not centered"
            );
            assert!(slabs.iter().all(|slab| slab.area.z == slabs[0].area.z));
        }
    }
}

#[test]
fn the_sample_is_a_web_app_and_a_server_with_four_bridges() {
    let (index, scene) = sample();
    assert_eq!(scene.grounds.len(), 2);
    let (web, server) = (&scene.grounds[0], &scene.grounds[1]);
    assert_eq!(
        (web.side, web.kind, web.name.as_str()),
        (GroundSide::Sends, PartKind::WebApp, "Web app")
    );
    assert_eq!(
        (server.side, server.kind, server.name.as_str()),
        (GroundSide::Answers, PartKind::Server, "Server")
    );
    assert_eq!(index.parts()[web.part].kind, PartKind::WebApp);
    // The web app lies across the gap, at the larger `z`.
    assert_eq!(web.area.z, server.area.z + server.area.depth + GAP);

    // The file that sends is nearest the gap. The two short files
    // behind it share one row, which keeps the ground small: the file
    // that uses the senders first, then the one where the part starts.
    assert_eq!(
        files(&index, web),
        ["web/src/api.ts", "web/src/client.ts", "web/src/main.tsx"]
    );
    assert_eq!(files(&index, server), ["server/scans.py", "server/main.py"]);
    let rows = |ground: &PartsGround| ground.slabs.iter().map(|s| s.row).collect::<Vec<_>>();
    assert_eq!(rows(web), [0, 1, 1]);
    assert_eq!(rows(server), [0, 1]);
    assert!(web.slabs[0].area.z < web.slabs[1].area.z);
    assert_eq!(web.slabs[1].area.z, web.slabs[2].area.z);
    assert!(web.slabs[1].area.x < web.slabs[2].area.x);
    assert!(server.slabs[0].area.z > server.slabs[1].area.z);
    assert_grounds_are_compact(&scene);

    // The blocks, in source order along `x`.
    assert_eq!(
        blocks(&index, &web.slabs[0]),
        [
            "createScan",
            "uploadVideo",
            "getScan",
            "listScans",
            "deleteScan"
        ]
    );
    let roles: Vec<BlockRole> = web.slabs[0].blocks.iter().map(|b| b.role).collect();
    assert_eq!(
        roles,
        [
            BlockRole::Sends,
            BlockRole::Sends,
            BlockRole::Sends,
            BlockRole::Sends,
            BlockRole::LeadsToSender
        ]
    );
    assert_eq!(
        web.slabs[0].blocks[4].requests, 1,
        "deleteScan leads to one"
    );
    // `client.ts` is used by the senders: one block for each of its
    // functions that they call.
    assert_eq!(blocks(&index, &web.slabs[1]), ["getJson", "postJson"]);
    assert!(web.slabs[1]
        .blocks
        .iter()
        .all(|block| block.role == BlockRole::Used));
    assert_eq!(blocks(&index, &web.slabs[2]), ["start"]);
    assert_eq!(
        blocks(&index, &server.slabs[0]),
        ["create_scan", "upload_video", "get_scan", "list_scans"]
    );
    assert!(server.slabs[0]
        .blocks
        .iter()
        .all(|block| block.role == BlockRole::Handles && block.requests == 1));
    // `main.py` has no function: its block stands for the whole file.
    let main_py = &server.slabs[1].blocks[0];
    assert_eq!(main_py.node, server.slabs[1].file);
    assert_eq!(main_py.role, BlockRole::Used);
    for ground in &scene.grounds {
        for slab in &ground.slabs {
            assert!(slab
                .blocks
                .windows(2)
                .all(|w| w[0].area.x + w[0].area.width < w[1].area.x));
            for block in &slab.blocks {
                // One footprint, and short functions are short blocks.
                assert_eq!(
                    (block.area.width, block.area.depth),
                    (BLOCK_WIDTH, BLOCK_DEPTH)
                );
                assert_eq!(block.size, BlockSize::Short);
                assert_eq!(block.area.y, slab.area.y + slab.area.height);
            }
        }
        assert_eq!(ground.quiet_files, 0);
        assert_eq!(ground.left_out_functions, 0);
    }

    // Where each part starts.
    let starts: Vec<&str> = scene
        .grounds
        .iter()
        .flat_map(|ground| &ground.slabs)
        .flat_map(|slab| &slab.blocks)
        .filter(|block| block.starts)
        .map(|block| index.nodes()[block.node].id.as_str())
        .collect();
    assert_eq!(starts, ["web/src/main.tsx#start", "server/main.py"]);

    // Four bridges with their labels, each from the sending function
    // to its handler.
    let bridges: Vec<String> = scene
        .bridges
        .iter()
        .map(|bridge| {
            format!(
                "{} {} {} -> {}",
                bridge.method.as_deref().unwrap_or("?"),
                bridge.path,
                name(&index, scene.block(bridge.from_block.unwrap()).node),
                name(&index, scene.block(bridge.to_block).node)
            )
        })
        .collect();
    assert_eq!(
        bridges,
        [
            "POST /scans createScan -> create_scan",
            "POST /scans/*/video uploadVideo -> upload_video",
            "GET /scans/* getScan -> get_scan",
            "GET /scans listScans -> list_scans",
        ]
    );
    let first = &scene.bridges[0];
    assert_eq!((first.from.line, first.to.line), (3, 3));
    assert_eq!(index.nodes()[first.from.file].id, "web/src/api.ts");
    assert_eq!(index.nodes()[first.to.file].id, "server/scans.py");
    for bridge in &scene.bridges {
        let start = scene.slab(bridge.from_slab).area;
        let end = scene.block(bridge.to_block).area;
        assert_eq!(bridge.from_slab, SlabRef { ground: 0, slab: 0 });
        // From the edge of the sending slab to the face of the handler.
        assert_eq!(bridge.area.z + bridge.area.depth, start.z);
        assert_eq!(bridge.area.z, end.z + end.depth);
        assert!(end.x <= bridge.area.x && bridge.area.x + bridge.area.width <= end.x + end.width);
        assert_eq!(bridge.area.y, SLAB_HEIGHT);
        // The bridge reaches over its ground on both ends.
        assert!(
            web.area.x <= bridge.area.x
                && bridge.area.x + bridge.area.width <= web.area.x + web.area.width
        );
    }
    // Parallel and never crossing: along `x`, their sending blocks and
    // their handlers come in the same order as the bridges.
    for pair in scene.bridges.windows(2) {
        assert!(pair[0].area.x + pair[0].area.width < pair[1].area.x);
        let x_of = |at: BlockRef| scene.block(at).area.x;
        assert!(x_of(pair[0].from_block.unwrap()) < x_of(pair[1].from_block.unwrap()));
        assert!(x_of(pair[0].to_block) <= x_of(pair[1].to_block));
    }
    assert_eq!((scene.left_out_bridges, scene.other_requests), (0, 0));
    assert_no_box_overlaps(&scene);

    // The same input gives the same scene.
    assert_eq!(sample().1, scene);
    let bounds = scene.bounds();
    assert_eq!(
        (bounds.x, bounds.y, bounds.z),
        (0.0, -GROUND_THICKNESS, 0.0)
    );
}

#[test]
fn the_item_under_a_place_of_the_picture_is_found() {
    let (index, scene) = sample();
    let (middle_x, middle_z) = scene.middle();
    let at = |projection: &StackProjection, x: f32, y: f32, z: f32| {
        let (px, py) = projection.project(x - middle_x, y, z - middle_z);
        scene.item_at(projection, px, py)
    };
    for projection in [
        StackProjection::new(32.0, 27.0),
        StackProjection::new(-50.0, 90.0),
    ] {
        // The middle of the top of every handler block.
        for (number, block) in scene.grounds[1].slabs[0].blocks.iter().enumerate() {
            let area = block.area;
            assert_eq!(
                at(
                    &projection,
                    area.x + area.width / 2.0,
                    area.y + area.height,
                    area.z + area.depth / 2.0
                ),
                Some(PartsItem::Block(BlockRef {
                    ground: 1,
                    slab: 0,
                    block: number
                })),
                "{}",
                name(&index, block.node)
            );
        }
        // The middle of each bridge, over the gap.
        for (number, bridge) in scene.bridges.iter().enumerate() {
            let area = bridge.area;
            assert_eq!(
                at(
                    &projection,
                    area.x + area.width / 2.0,
                    area.y + area.height,
                    area.z + area.depth / 2.0
                ),
                Some(PartsItem::Bridge(number))
            );
        }
        // The bare corner of the web app's ground.
        let ground = scene.grounds[0].area;
        assert_eq!(
            at(
                &projection,
                ground.x + 4.0,
                0.0,
                ground.z + ground.depth - 4.0
            ),
            Some(PartsItem::Ground(0))
        );
        // Far away: nothing.
        assert_eq!(scene.item_at(&projection, 1.0e6, 0.0), None);
    }
    // From above, a slab shows between its blocks.
    let above = StackProjection::new(0.0, 90.0);
    let slab = scene.grounds[0].slabs[0].area;
    assert_eq!(
        at(&above, slab.x + 3.0, SLAB_HEIGHT, slab.z + 3.0),
        Some(PartsItem::Slab(SlabRef { ground: 0, slab: 0 }))
    );
}

/// Checks `paint_order` by looking: at many places where two boxes
/// overlap in the picture, the one painted first must not be nearer.
pub(crate) fn assert_paints_back_to_front(
    scene: &PartsScene,
    projection: &StackProjection,
    label: &str,
) {
    let order = scene.paint_order(projection);
    let mut all = scene.items();
    all.sort();
    let mut seen = order.clone();
    seen.sort();
    assert_eq!(seen, all, "{label}: every box once");
    let view = View::of(projection);
    // A little smaller, so that boxes that only touch do not count.
    let areas: Vec<Box3> = order
        .iter()
        .map(|&item| {
            let area = scene.area(item);
            Box3 {
                x: area.x + 0.01,
                y: area.y + 0.01,
                z: area.z + 0.01,
                width: area.width - 0.02,
                height: area.height - 0.02,
                depth: area.depth - 0.02,
            }
        })
        .collect();
    let outlines: Vec<[f32; 4]> = areas.iter().map(|area| view.outline(area)).collect();
    const STEPS: usize = 9;
    for a in 0..order.len() {
        for b in a + 1..order.len() {
            let (p, q) = (outlines[a], outlines[b]);
            let (left, top) = (p[0].max(q[0]), p[1].max(q[1]));
            let (right, bottom) = (p[2].min(q[2]), p[3].min(q[3]));
            if left >= right || top >= bottom {
                continue;
            }
            for i in 0..STEPS {
                for j in 0..STEPS {
                    let x = left + (right - left) * (i as f32 + 0.5) / STEPS as f32;
                    let y = top + (bottom - top) * (j as f32 + 0.5) / STEPS as f32;
                    let (Some(first), Some(then)) =
                        (view.hit(&areas[a], x, y), view.hit(&areas[b], x, y))
                    else {
                        continue;
                    };
                    if first.1 - first.0 < 1e-2 || then.1 - then.0 < 1e-2 {
                        continue;
                    }
                    assert!(
                        first.0 >= then.0 - 1e-2,
                        "{label}: {:?} is painted before {:?} but is in front of it",
                        order[a],
                        order[b]
                    );
                }
            }
        }
    }
}

#[test]
fn the_paint_order_is_right_from_every_side() {
    let (_, scene) = sample();
    let (_, big) = big_project();
    let turns = [
        -170.0, -135.0, -90.0, -60.0, -20.0, 0.0, 32.0, 45.0, 89.5, 90.0, 135.0, 180.0, 260.0,
    ];
    for turn in turns {
        for tilt in [10.0, 27.0, 60.0, 90.0] {
            let projection = StackProjection::new(turn, tilt);
            let label = format!("turn {turn}, tilt {tilt}");
            assert_paints_back_to_front(&scene, &projection, &label);
            assert_paints_back_to_front(&big, &projection, &label);
        }
    }
    // A box with a bridge in front of it: painted first.
    let projection = StackProjection::new(32.0, 27.0);
    let order = scene.paint_order(&projection);
    assert_eq!(order, scene.paint_order(&projection), "stable");
    let at = |item: PartsItem| order.iter().position(|&i| i == item).unwrap();
    assert!(at(PartsItem::Ground(0)) < at(PartsItem::Slab(SlabRef { ground: 0, slab: 0 })));
}

#[test]
fn a_long_bridge_beside_a_tall_block_is_painted_right() {
    // One number per box (the distance of its middle) gets this wrong:
    // a long bridge's middle lies far behind a short box beside its
    // near end, which the bridge's near end is in front of.
    let scene = PartsScene {
        grounds: Vec::new(),
        bridges: vec![
            PartsBridge {
                method: None,
                path: String::new(),
                from: CodePlace {
                    part: 0,
                    file: 0,
                    function: None,
                    line: 1,
                },
                to: CodePlace {
                    part: 0,
                    file: 0,
                    function: None,
                    line: 1,
                },
                from_slab: SlabRef { ground: 0, slab: 0 },
                from_block: None,
                to_block: BlockRef {
                    ground: 0,
                    slab: 0,
                    block: 0,
                },
                area: Box3 {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                    width: 10.0,
                    height: 4.0,
                    depth: 600.0,
                },
            },
            PartsBridge {
                method: None,
                path: String::new(),
                from: CodePlace {
                    part: 0,
                    file: 0,
                    function: None,
                    line: 1,
                },
                to: CodePlace {
                    part: 0,
                    file: 0,
                    function: None,
                    line: 1,
                },
                from_slab: SlabRef { ground: 0, slab: 0 },
                from_block: None,
                to_block: BlockRef {
                    ground: 0,
                    slab: 0,
                    block: 0,
                },
                area: Box3 {
                    x: 14.0,
                    y: 0.0,
                    z: 0.0,
                    width: 40.0,
                    height: 40.0,
                    depth: 40.0,
                },
            },
        ],
        left_out_bridges: 0,
        other_requests: 0,
        left_out_features: 0,
    };
    for turn in [-150.0, -100.0, -45.0, 10.0, 32.0, 80.0, 120.0, 200.0] {
        let projection = StackProjection::new(turn, 27.0);
        assert_paints_back_to_front(&scene, &projection, &format!("turn {turn}"));
    }
}

/// A web app of four files that send 30 requests from 28 functions,
/// and a server of four files that answers them. `f0_9` sends three
/// requests, every other function one. Three files take no part.
fn big_project() -> (GraphIndex, PartsScene) {
    let mut sources: Vec<(String, String)> = Vec::new();
    for file in 0..4 {
        let functions = if file == 0 { 10 } else { 6 };
        let mut web = String::new();
        let mut server = String::from("from fastapi import FastAPI\napp = FastAPI()\n\n");
        for function in 0..functions {
            let times = if file == 0 && function == 9 { 3 } else { 1 };
            web.push_str(&format!("export async function f{file}_{function}() {{\n"));
            for _ in 0..times {
                web.push_str(&format!("  await fetch('/r{file}/{function}');\n"));
            }
            web.push_str("}\n");
            server.push_str(&format!(
                "@app.get(\"/r{file}/{function}\")\ndef h{file}_{function}():\n    pass\n\n"
            ));
        }
        sources.push((format!("web/src/api{file}.ts"), web));
        sources.push((format!("server/routes{file}.py"), server));
    }
    for quiet in 0..3 {
        sources.push((
            format!("web/src/util{quiet}.ts"),
            format!("export function u{quiet}() {{ return {quiet}; }}\n"),
        ));
    }
    let (index, requests) = project(&sources);
    let scene = build_parts(&index, &requests).expect("it fits");
    (index, scene)
}

#[test]
fn a_large_project_keeps_the_blocks_and_bridges_with_the_most_requests() {
    let (index, scene) = big_project();
    let (web, server) = (&scene.grounds[0], &scene.grounds[1]);
    for ground in [web, server] {
        let count: usize = ground.slabs.iter().map(|slab| slab.blocks.len()).sum();
        assert_eq!(count, MAX_BLOCKS_PER_GROUND);
        assert!(ground
            .slabs
            .iter()
            .all(|s| s.blocks.len() <= MAX_BLOCKS_PER_SLAB));
        // 28 functions matter, 24 fit.
        assert_eq!(ground.left_out_functions, 4);
        assert_eq!(
            ground
                .slabs
                .iter()
                .map(|s| s.left_out_functions)
                .sum::<usize>(),
            4
        );
    }
    assert_eq!(web.quiet_files, 3);
    assert_eq!(server.quiet_files, 0);
    // The first file has ten senders; eight fit, and the one with three
    // requests is among them though it comes last in the file.
    let first = &web.slabs[0];
    assert_eq!(index.nodes()[first.file].id, "web/src/api0.ts");
    assert_eq!(first.blocks.len(), MAX_BLOCKS_PER_SLAB);
    assert_eq!(first.left_out_functions, 2);
    assert!(blocks(&index, first).contains(&"f0_9"));
    assert!(!blocks(&index, first).contains(&"f0_8"));

    assert_eq!(scene.bridges.len(), MAX_BRIDGES);
    assert_eq!(scene.left_out_bridges, 30 - MAX_BRIDGES);
    let to_busy = scene
        .bridges
        .iter()
        .filter(|bridge| name(&index, scene.block(bridge.to_block).node) == "h0_9")
        .count();
    assert_eq!(to_busy, MAX_BRIDGES_PER_BLOCK);
    assert!(scene
        .bridges
        .windows(2)
        .all(|w| w[0].area.x + w[0].area.width < w[1].area.x));
    assert_no_box_overlaps(&scene);
    assert_grounds_are_compact(&scene);
}

#[test]
fn a_project_with_only_a_web_app_does_not_fit() {
    let (index, requests) = project(&owned(&[(
        "web/src/api.ts",
        "export function load() {\n  return fetch('/scans');\n}\n",
    )]));
    let answer = build_parts(&index, &requests).unwrap_err();
    assert_eq!(answer.reason, NoFitReason::NoLinkedRequest);
    assert!(!answer.message.is_empty());

    let (index, requests) = project(&owned(&[(
        "web/src/main.ts",
        "export function start() {\n  return 1;\n}\n",
    )]));
    let answer = build_parts(&index, &requests).unwrap_err();
    assert_eq!(answer.reason, NoFitReason::NoRequests);
}

#[test]
fn a_request_with_no_route_and_a_route_with_no_request_are_marks() {
    let mut sources = owned(SAMPLE);
    for (path, source) in &mut sources {
        if path == "web/src/api.ts" {
            source.push_str(
                "export function readWeather() {\n  return getJson('/weather/today');\n}\n",
            );
        }
        if path == "server/scans.py" {
            source.push_str(
                "\n@app.delete(\"/scans/{scan_id}\")\ndef delete_scan(scan_id: str):\n    pass\n",
            );
        }
    }
    let (index, requests) = project(&sources);
    let scene = build_parts(&index, &requests).unwrap();
    assert_eq!(scene.bridges.len(), 4);
    let (web, server) = (&scene.grounds[0], &scene.grounds[1]);
    let weather = web.slabs[0]
        .blocks
        .iter()
        .find(|block| name(&index, block.node) == "readWeather")
        .expect("a sender with no route still has its block");
    assert_eq!(weather.requests, 0);
    let marks: Vec<(MarkKind, Option<&str>, &str)> = weather
        .marks
        .iter()
        .map(|m| (m.kind, m.method.as_deref(), m.path.as_str()))
        .collect();
    assert_eq!(marks, [(MarkKind::NoRoute, Some("GET"), "/weather/today")]);
    // The unused route is on its handler, after the ones with bridges.
    let handlers = &server.slabs[0];
    assert_eq!(
        blocks(&index, handlers),
        [
            "create_scan",
            "upload_video",
            "get_scan",
            "list_scans",
            "delete_scan"
        ]
    );
    let unused = &handlers.blocks[4];
    assert_eq!(unused.marks.len(), 1);
    assert_eq!(unused.marks[0].kind, MarkKind::UnusedRoute);
    assert_eq!(unused.marks[0].path, "/scans/*");
    assert!(scene
        .bridges
        .iter()
        .all(|bridge| scene.block(bridge.to_block).node != unused.node));
    assert_no_box_overlaps(&scene);
    assert_grounds_are_compact(&scene);
}

#[test]
fn block_heights_have_three_steps() {
    assert_eq!(BlockSize::of_lines(1), BlockSize::Short);
    assert_eq!(BlockSize::of_lines(SHORT_LINES), BlockSize::Short);
    assert_eq!(BlockSize::of_lines(SHORT_LINES + 1), BlockSize::Medium);
    assert_eq!(BlockSize::of_lines(MEDIUM_LINES), BlockSize::Medium);
    assert_eq!(BlockSize::of_lines(MEDIUM_LINES + 1), BlockSize::Long);
    // The proportions of board A1.
    assert_eq!(
        [BlockSize::Short, BlockSize::Medium, BlockSize::Long].map(BlockSize::height),
        [26.0, 38.0, 50.0]
    );
}

#[test]
fn the_picture_fits_its_frame_at_every_turn() {
    let (_, scene) = sample();
    let (middle_x, middle_z) = scene.middle();
    for turn in [0.0, 32.0, 77.0, 200.0] {
        let projection = StackProjection::new(turn, 27.0);
        let (scale, (ox, oy)) = scene.fit(&projection, 900.0, 600.0);
        for item in scene.items() {
            for (x, y, z) in scene.area(item).corners() {
                let (px, py) = projection.project(x - middle_x, y, z - middle_z);
                let (sx, sy) = (ox + px * scale, oy + py * scale);
                assert!((-0.01..=900.01).contains(&sx), "turn {turn}: x {sx}");
                assert!((-0.01..=600.01).contains(&sy), "turn {turn}: y {sy}");
            }
        }
    }
}

#[test]
fn test_folders_are_never_chosen_as_the_server() {
    let root = std::env::temp_dir().join(format!("und-outline-shape-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let files = [
        (
            "package.json",
            r#"{"name":"outline","dependencies":{"react":"^19.0.0","koa":"^3.0.0"}}"#,
        ),
        (
            "app/stores/DocumentsStore.ts",
            "export async function listDocuments() {\n  return await client.post('/documents.list');\n}\n\
             export async function createAttachment() {\n  return await client.post('/api/attachments.create');\n}\n",
        ),
        (
            "server/routes/api/documents.ts",
            "router.post(\"documents.list\", async (ctx) => {\n  ctx.body = [];\n});\n",
        ),
        (
            "server/routes/api/attachments.ts",
            "router.post(\"attachments.create\", async (ctx) => {\n  ctx.body = {};\n});\n",
        ),
        (
            "server/storage/files/presignedPut.test.ts",
            "it('creates attachment', async () => {\n  await server.post('/api/attachments.create', user, {});\n});\n",
        ),
    ];
    for (rel, content) in files {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }
    let report = crate::scan(&crate::ScanOptions {
        root: root.clone(),
        db_path: None,
        force: true,
    })
    .unwrap();
    let store = crate::store::Store::open(&report.db_path).unwrap();
    let index = GraphIndex::new(store.load_graph().unwrap());
    let requests = crate::requests::requests_in_store(&index, &store).unwrap();
    let scene = build_parts(&index, &requests).unwrap();
    assert_eq!(scene.grounds.len(), 2);
    assert_eq!(scene.grounds[0].kind, PartKind::WebApp);
    assert_eq!(scene.grounds[1].kind, PartKind::Server);
    assert_eq!(scene.bridges.len(), 2);
    assert!(scene
        .bridges
        .iter()
        .all(|bridge| index.parts()[bridge.to.part].kind == PartKind::Server));
    drop(store);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn full_stack_fastapi_template_builds_web_app_and_server() {
    let root = std::env::temp_dir().join(format!("und-fastapi-template-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let files = [
        (
            "frontend/package.json",
            r#"{"name":"frontend","dependencies":{"react":"^19.0.0"}}"#,
        ),
        (
            "frontend/src/client/sdk.gen.ts",
            r#"
export class ItemsService {
public static readItems(options?: Options) {
    return (options?.client ?? client).get<Res>({
        url: '/api/v1/items/',
        ...options
    });
}
public static createItem(options: Options) {
    return (options.client ?? client).post<Res>({
        url: '/api/v1/items/',
        ...options
    });
}
}
export class LoginService {
public static loginAccessToken(options: Options) {
    return (options.client ?? client).post<Res>({
        url: '/api/v1/login/access-token',
        ...options
    });
}
}
"#,
        ),
        (
            "backend/pyproject.toml",
            "[project]\nname = \"app\"\ndependencies = [\"fastapi>=0.110.0\"]\n",
        ),
        (
            "backend/app/api/routes/items.py",
            "from fastapi import APIRouter\n\n\
             router = APIRouter(prefix=\"/items\", tags=[\"items\"])\n\n\
             @router.get(\"/\")\ndef read_items():\n    return []\n\n\
             @router.post(\"/\")\ndef create_item():\n    return {}\n",
        ),
        (
            "backend/app/api/routes/login.py",
            "from fastapi import APIRouter\n\n\
             router = APIRouter(tags=[\"login\"])\n\n\
             @router.post(\"/login/access-token\")\ndef login_access_token():\n    return {}\n",
        ),
        (
            "scripts/prepare_release.py",
            "import typer\n\napp = typer.Typer()\n\n\
             @app.command()\ndef prepare():\n    pass\n\n\
             @app.command()\ndef current_version():\n    pass\n\n\
             @app.command()\ndef release_notes():\n    pass\n",
        ),
    ];
    for (rel, content) in files {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }
    let report = crate::scan(&crate::ScanOptions {
        root: root.clone(),
        db_path: None,
        force: true,
    })
    .unwrap();
    let store = crate::store::Store::open(&report.db_path).unwrap();
    let index = GraphIndex::new(store.load_graph().unwrap());
    let requests = crate::requests::requests_in_store(&index, &store).unwrap();
    let scene = build_parts(&index, &requests).unwrap();
    assert_eq!(scene.grounds.len(), 2);
    assert_eq!(scene.grounds[0].kind, PartKind::WebApp);
    assert_eq!(scene.grounds[1].kind, PartKind::Server);
    assert_eq!(scene.bridges.len(), 3);
    let commands = crate::commands::find_commands(&index, &store).unwrap();
    assert!(commands.commands.is_empty());
    drop(store);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn layout_general_groups_plain_multi_folder_library_with_bridges() {
    let root =
        std::env::temp_dir().join(format!("und-layout-general-folders-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let files = [
        (
            "src/app/main.ts",
            "import { formatTitle } from '../util/format';\n\
             import { loadStore } from '../data/store';\n\
             export function main() {\n  const s = loadStore();\n  return formatTitle(s);\n}\n",
        ),
        (
            "src/util/format.ts",
            "export function formatTitle(name: string) {\n  return name.trim().toLowerCase();\n}\n",
        ),
        (
            "src/data/store.ts",
            "export function loadStore() {\n  return 'ready';\n}\n",
        ),
    ];
    for (rel, content) in files {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }
    let report = crate::scan(&crate::ScanOptions {
        root: root.clone(),
        db_path: None,
        force: true,
    })
    .unwrap();
    let store = crate::store::Store::open(&report.db_path).unwrap();
    let index = GraphIndex::new(store.load_graph().unwrap());
    let scene = layout_general(&index).expect("general bespoke layout builds for plain library");
    assert!(
        scene.grounds.len() >= 2 && scene.grounds.len() <= GENERAL_MAX_GROUNDS,
        "expected 2..=5 grounds, got {}",
        scene.grounds.len()
    );
    assert!(
        scene.grounds.iter().all(|g| !g.slabs.is_empty()),
        "every ground holds at least one curated slab"
    );
    assert!(
        !scene.bridges.is_empty(),
        "cross-folder imports produce real inter-ground dependency bridges"
    );
    // Deterministic across repeated calls.
    assert_eq!(scene, layout_general(&index).unwrap());
    drop(store);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn layout_general_handles_single_file_and_empty_graph() {
    let empty = GraphIndex::new(crate::model::Graph::default());
    assert!(layout_general(&empty).is_none());

    let root =
        std::env::temp_dir().join(format!("und-layout-general-single-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(
        root.join("index.ts"),
        "export function greet(who: string) {\n  return `hi ${who}`;\n}\n",
    )
    .unwrap();
    let report = crate::scan(&crate::ScanOptions {
        root: root.clone(),
        db_path: None,
        force: true,
    })
    .unwrap();
    let store = crate::store::Store::open(&report.db_path).unwrap();
    let index = GraphIndex::new(store.load_graph().unwrap());
    let scene = layout_general(&index).expect("single-file project still gets bespoke 3D scene");
    assert_eq!(scene.grounds.len(), 1);
    assert_eq!(scene.grounds[0].slabs.len(), 1);
    assert!(!scene.grounds[0].slabs[0].blocks.is_empty());
    drop(store);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn layout_general_does_not_hijack_mixed_repo_with_incidental_notebook() {
    use crate::model::{Confidence, Edge, EdgeKind, Graph, Node, NodeKind};

    let mut nodes = vec![
        Node {
            id: "examples/demo.ipynb".to_string(),
            kind: NodeKind::File,
            subkind: Some("notebook".to_string()),
            name: "demo.ipynb".to_string(),
            path: Some("examples/demo.ipynb".to_string()),
            start_line: Some(1),
            end_line: Some(20),
            parent: None,
            exported: false,
            signature: None,
            doc: None,
            summary: None,
            loc: Some(20),
            body_hash: None,
        },
        Node {
            id: "examples/demo.ipynb#Overview".to_string(),
            kind: NodeKind::Function,
            subkind: Some("notebook_section:explore".to_string()),
            name: "Overview".to_string(),
            path: Some("examples/demo.ipynb".to_string()),
            start_line: Some(1),
            end_line: Some(10),
            parent: Some("examples/demo.ipynb".to_string()),
            exported: false,
            signature: None,
            doc: None,
            summary: None,
            loc: Some(10),
            body_hash: None,
        },
    ];
    let mut edges = vec![Edge {
        src: "examples/demo.ipynb".to_string(),
        dst: "examples/demo.ipynb#Overview".to_string(),
        kind: EdgeKind::Contains,
        confidence: Confidence::Exact,
        line: Some(1),
    }];
    for dir in ["core", "utils"] {
        for i in 0..5 {
            let file_id = format!("{dir}/mod_{i}.py");
            let fn_id = format!("{file_id}#run_{i}");
            nodes.push(Node {
                id: file_id.clone(),
                kind: NodeKind::File,
                subkind: Some("python".to_string()),
                name: format!("mod_{i}.py"),
                path: Some(file_id.clone()),
                start_line: Some(1),
                end_line: Some(30),
                parent: None,
                exported: false,
                signature: None,
                doc: None,
                summary: None,
                loc: Some(30),
                body_hash: None,
            });
            nodes.push(Node {
                id: fn_id.clone(),
                kind: NodeKind::Function,
                subkind: None,
                name: format!("run_{i}"),
                path: Some(file_id.clone()),
                start_line: Some(1),
                end_line: Some(20),
                parent: Some(file_id.clone()),
                exported: true,
                signature: None,
                doc: None,
                summary: None,
                loc: Some(20),
                body_hash: None,
            });
            edges.push(Edge {
                src: file_id,
                dst: fn_id,
                kind: EdgeKind::Contains,
                confidence: Confidence::Exact,
                line: Some(1),
            });
        }
    }
    let index = GraphIndex::new(Graph {
        nodes,
        edges,
        ..Graph::default()
    });
    let scene = layout_general(&index).expect("mixed repo scene");
    assert_ne!(
        scene.grounds[0].kind,
        PartKind::Notebook,
        "an incidental demo notebook must not hijack a multi-module repo into layout_notebook"
    );
}

#[test]
fn layout_notebook_preserves_pipeline_section_order_when_later_section_has_bridge() {
    use crate::model::{Confidence, Edge, EdgeKind, Graph, Node, NodeKind};

    let nb = "analysis.ipynb".to_string();
    let ds = "data/out.csv".to_string();
    let sec = |name: &str, stage: &str, line: u32| Node {
        id: format!("{nb}#{name}"),
        kind: NodeKind::Function,
        subkind: Some(format!("notebook_section:{stage}")),
        name: name.to_string(),
        path: Some(nb.clone()),
        start_line: Some(line),
        end_line: Some(line + 5),
        parent: Some(nb.clone()),
        exported: false,
        signature: None,
        doc: None,
        summary: None,
        loc: Some(6),
        body_hash: None,
    };
    let s1 = sec("Load Data", "data", 1);
    let s2 = sec("Clean Data", "clean", 10);
    let s3 = sec("Final Results", "results", 20);
    let nodes = vec![
        Node {
            id: nb.clone(),
            kind: NodeKind::File,
            subkind: Some("notebook".to_string()),
            name: nb.clone(),
            path: Some(nb.clone()),
            start_line: Some(1),
            end_line: Some(30),
            parent: None,
            exported: false,
            signature: None,
            doc: None,
            summary: None,
            loc: Some(30),
            body_hash: None,
        },
        s1.clone(),
        s2.clone(),
        s3.clone(),
        Node {
            id: ds.clone(),
            kind: NodeKind::File,
            subkind: Some("dataset".to_string()),
            name: "out.csv".to_string(),
            path: Some(ds.clone()),
            start_line: None,
            end_line: None,
            parent: None,
            exported: false,
            signature: None,
            doc: None,
            summary: None,
            loc: Some(10),
            body_hash: None,
        },
    ];
    let edges = vec![
        Edge {
            src: nb.clone(),
            dst: s1.id.clone(),
            kind: EdgeKind::Contains,
            confidence: Confidence::Exact,
            line: Some(1),
        },
        Edge {
            src: nb.clone(),
            dst: s2.id.clone(),
            kind: EdgeKind::Contains,
            confidence: Confidence::Exact,
            line: Some(10),
        },
        Edge {
            src: nb.clone(),
            dst: s3.id.clone(),
            kind: EdgeKind::Contains,
            confidence: Confidence::Exact,
            line: Some(20),
        },
        Edge {
            src: s3.id.clone(),
            dst: ds,
            kind: EdgeKind::Writes,
            confidence: Confidence::Exact,
            line: Some(22),
        },
    ];
    let index = GraphIndex::new(Graph {
        nodes,
        edges,
        ..Graph::default()
    });
    let scene = layout_notebook(&index).expect("notebook scene");
    assert_eq!(scene.grounds[0].kind, PartKind::Notebook);
    let slab = &scene.grounds[0].slabs[0];
    let block_names: Vec<&str> = slab
        .blocks
        .iter()
        .map(|b| index.nodes()[b.node].name.as_str())
        .collect();
    assert_eq!(
        block_names,
        vec!["Load Data", "Clean Data", "Final Results"]
    );
    assert_eq!(scene.bridges.len(), 1);
}

#[test]
fn layout_general_clusters_large_monorepo_into_balanced_2d_archipelago() {
    use crate::model::{Confidence, Edge, EdgeKind, Graph, Node, NodeKind};

    // Simulate a 5-package, 100-file monorepo with dense cross-package imports
    // (the exact pattern that previously collapsed into a 108-brick 20:1 skewer).
    let packages = [
        ("packages/web/src", "web"),
        ("packages/plugin/src", "plugin"),
        ("packages/core/src", "core"),
        ("packages/scripts/src", "scripts"),
        ("packages/settings/src", "settings"),
    ];
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for &(dir, tag) in &packages {
        for i in 0..20 {
            let file_id = format!("{dir}/{tag}_{i}.ts");
            nodes.push(Node {
                id: file_id.clone(),
                kind: NodeKind::File,
                subkind: Some("typescript".to_string()),
                name: format!("{tag}_{i}.ts"),
                path: Some(file_id.clone()),
                start_line: Some(1),
                end_line: Some(80),
                parent: None,
                exported: false,
                signature: None,
                doc: None,
                summary: None,
                loc: Some(80),
                body_hash: None,
            });
            for j in 0..4 {
                let fn_id = format!("{file_id}#{tag}Fn{i}_{j}");
                nodes.push(Node {
                    id: fn_id.clone(),
                    kind: NodeKind::Function,
                    subkind: None,
                    name: format!("{tag}Fn{i}_{j}"),
                    path: Some(file_id.clone()),
                    start_line: Some(1 + j * 15),
                    end_line: Some(12 + j * 15),
                    parent: Some(file_id.clone()),
                    exported: true,
                    signature: None,
                    doc: None,
                    summary: None,
                    loc: Some(12),
                    body_hash: None,
                });
                edges.push(Edge {
                    src: file_id.clone(),
                    dst: fn_id,
                    kind: EdgeKind::Contains,
                    confidence: Confidence::Exact,
                    line: Some(1 + j * 15),
                });
            }
        }
    }
    // Dense cross-package calls: web -> core & settings, plugin -> core & scripts,
    // scripts -> core & settings.
    for i in 0..10 {
        for (src_pkg, dst_pkg) in [
            ("packages/web/src/web", "packages/core/src/core"),
            ("packages/web/src/web", "packages/settings/src/settings"),
            ("packages/plugin/src/plugin", "packages/core/src/core"),
            ("packages/plugin/src/plugin", "packages/scripts/src/scripts"),
            ("packages/scripts/src/scripts", "packages/core/src/core"),
        ] {
            let src_file = format!("{src_pkg}_{i}.ts");
            let dst_file = format!("{dst_pkg}_{}.ts", i % 5);
            edges.push(Edge {
                src: src_file,
                dst: dst_file,
                kind: EdgeKind::Imports,
                confidence: Confidence::Exact,
                line: Some(1),
            });
        }
    }

    let index = GraphIndex::new(Graph {
        nodes,
        edges,
        ..Graph::default()
    });
    let scene = layout_general(&index).expect("5-package monorepo builds a general 3D scene");
    assert_eq!(scene.grounds.len(), 5, "all 5 packages become grounds");
    let sends = scene
        .grounds
        .iter()
        .filter(|g| g.side == GroundSide::Sends)
        .count();
    let answers = scene
        .grounds
        .iter()
        .filter(|g| g.side == GroundSide::Answers)
        .count();
    assert!(
        sends >= 2 && answers >= 2,
        "5 grounds should cluster into 2 facing banks (got {sends} sends, {answers} answers)"
    );
    let total_blocks: usize = scene
        .grounds
        .iter()
        .flat_map(|g| g.slabs.iter())
        .map(|s| s.blocks.len())
        .sum();
    assert!(
        total_blocks <= 30,
        "overview should stay calm and compact (<= 30 blocks), got {total_blocks}"
    );
    let bounds = scene.bounds();
    let aspect = (bounds.width / bounds.depth.max(1.0)).max(bounds.depth / bounds.width.max(1.0));
    assert!(
        aspect <= 2.2,
        "scene should have balanced 2D proportions (aspect <= 2.2), got {aspect:.2} ({}x{})",
        bounds.width,
        bounds.depth
    );
    assert!(
        !scene.bridges.is_empty(),
        "dense cross-package imports should produce bridges across the aisle"
    );
    assert_no_box_overlaps(&scene);
    assert_paints_back_to_front(
        &scene,
        &StackProjection::new(45.0, 35.264),
        "5-package monorepo archipelago",
    );
    assert_eq!(scene, layout_general(&index).unwrap());
}
