//! Checks every case in the committed `contracts/grid_vectors.json` against `baldosa_core::grid`,
//! so the contract and the implementation cannot drift apart. Floats are compared bit for bit.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::num::NonZeroU32;

use baldosa_core::grid::{
    self, Camera, ChunkCoord, LodParams, TileRange, Viewport, WorldBounds, ZoomParams,
};
use serde_json::{Value, json};

const GROUPS: &[&str] = &[
    "wrap",
    "canonical",
    "chunk_of",
    "chunk_key",
    "chunk_key_parse",
    "visible_tiles",
    "visible_chunks",
    "hit_test",
    "zoom_at",
    "zoom_limits",
    "camera_recentre",
    "lod_thresholds",
    "lod",
    "lod_sequence",
    "deep_link_parse",
    "deep_link_format",
];

fn load() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../contracts/grid_vectors.json"
    );
    let text = std::fs::read_to_string(path).expect("contracts/grid_vectors.json (run `just gen`)");
    serde_json::from_str(&text).expect("valid JSON")
}

fn int(v: &Value) -> i64 {
    v.as_i64()
        .unwrap_or_else(|| panic!("integer expected, got {v}"))
}

fn i32_(v: &Value) -> i32 {
    i32::try_from(int(v)).unwrap()
}

fn u32_(v: &Value) -> u32 {
    u32::try_from(int(v)).unwrap()
}

fn float(v: &Value) -> f64 {
    v.as_f64()
        .unwrap_or_else(|| panic!("number expected, got {v}"))
}

fn bounds(v: &Value) -> WorldBounds {
    WorldBounds::new(
        i32_(&v["min_x"]),
        i32_(&v["max_x"]),
        i32_(&v["min_y"]),
        i32_(&v["max_y"]),
    )
    .unwrap()
}

fn camera(v: &Value) -> Camera {
    Camera {
        x: float(&v["x"]),
        y: float(&v["y"]),
        scale: float(&v["scale"]),
    }
}

fn camera_json(c: Camera) -> Value {
    json!({ "x": c.x, "y": c.y, "scale": c.scale })
}

fn viewport(v: &Value) -> Viewport {
    Viewport {
        width: float(&v["width"]),
        height: float(&v["height"]),
    }
}

fn range(v: &Value) -> TileRange {
    TileRange {
        x0: int(&v["x0"]),
        y0: int(&v["y0"]),
        x1: int(&v["x1"]),
        y1: int(&v["y1"]),
    }
}

fn range_json(r: TileRange) -> Value {
    json!({ "x0": r.x0, "y0": r.y0, "x1": r.x1, "y1": r.y1 })
}

fn lod_params(v: &Value) -> LodParams {
    let thresholds = v["thresholds_px"]
        .as_array()
        .unwrap()
        .iter()
        .map(u32_)
        .collect();
    LodParams::new(thresholds, u32_(&v["hysteresis_percent"])).unwrap()
}

/// Computes the expected value of one case from its input.
fn evaluate(group: &str, input: &Value) -> Value {
    match group {
        "wrap" => {
            let size = NonZeroU32::new(u32_(&input["size"])).unwrap();
            json!(grid::wrap(int(&input["v"]), i32_(&input["min"]), size))
        }
        "canonical" => {
            let (x, y) = bounds(&input["bounds"]).canonical(int(&input["x"]), int(&input["y"]));
            json!({ "x": x, "y": y })
        }
        "chunk_of" => {
            let (x, y) = (i32_(&input["x"]), i32_(&input["y"]));
            let c = grid::chunk_of(x, y);
            let (lx, ly) = grid::tile_in_chunk(x, y);
            json!({ "cx": c.cx, "cy": c.cy, "local_x": lx, "local_y": ly, "key": c.key() })
        }
        "chunk_key" => {
            let c = ChunkCoord {
                cx: i32_(&input["cx"]),
                cy: i32_(&input["cy"]),
            };
            let version = input["version"].as_u64().unwrap();
            json!({ "key": c.key(), "object_key": c.object_key(version), "tiles": range_json(c.tiles()) })
        }
        "chunk_key_parse" => match ChunkCoord::parse_key(input["key"].as_str().unwrap()) {
            Ok(c) => json!({ "cx": c.cx, "cy": c.cy }),
            Err(_) => Value::Null,
        },
        "visible_tiles" => {
            let (c, v) = (camera(&input["camera"]), viewport(&input["viewport"]));
            let r = grid::visible_world_rect(c, v);
            json!({
                "rect": { "left": r.left, "top": r.top, "right": r.right, "bottom": r.bottom },
                "tiles": range_json(grid::visible_tile_range(c, v)),
            })
        }
        "visible_chunks" => {
            let draws =
                grid::visible_chunks(&bounds(&input["bounds"]), range(&input["tiles"])).unwrap();
            Value::Array(
                draws
                    .iter()
                    .map(|d| {
                        json!({
                            "copy_x": d.copy.0, "copy_y": d.copy.1,
                            "offset_x": d.offset.0, "offset_y": d.offset.1,
                            "cx": d.chunk.cx, "cy": d.chunk.cy,
                            "tiles": range_json(d.tiles),
                        })
                    })
                    .collect(),
            )
        }
        "hit_test" => {
            let ((wx, wy), (x, y)) = grid::hit_test(
                camera(&input["camera"]),
                viewport(&input["viewport"]),
                &bounds(&input["bounds"]),
                float(&input["screen_x"]),
                float(&input["screen_y"]),
            );
            json!({ "world_x": wx, "world_y": wy, "x": x, "y": y })
        }
        "zoom_at" => camera_json(grid::zoom_at(
            camera(&input["camera"]),
            viewport(&input["viewport"]),
            float(&input["focal_x"]),
            float(&input["focal_y"]),
            float(&input["scale"]),
        )),
        "zoom_limits" => {
            let p = &input["params"];
            let params = ZoomParams::new(
                u32_(&p["zoom_out_floor_dp"]),
                u32_(&p["zoom_in_max_viewport_percent"]),
            )
            .unwrap();
            let z = grid::zoom_limits(
                viewport(&input["viewport"]),
                &bounds(&input["bounds"]),
                params,
            );
            let clamped: Vec<f64> = input["scales"]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| z.clamp(float(s)))
                .collect();
            json!({ "min": z.min, "max": z.max, "clamped": clamped })
        }
        "camera_recentre" => {
            let (b, c) = (bounds(&input["bounds"]), camera(&input["camera"]));
            json!({
                "needs_recentre": grid::needs_recentre(c, &b),
                "camera": camera_json(grid::canonical_camera(c, &b)),
            })
        }
        "lod_thresholds" => {
            let p = lod_params(&input["params"]);
            let n = p.thresholds_px().len();
            let up: Vec<f64> = (0..n).map(|i| p.up_px(i)).collect();
            let down: Vec<f64> = (0..n).map(|i| p.down_px(i)).collect();
            json!({ "up_px": up, "down_px": down })
        }
        "lod" => {
            let current = input["current"].as_u64().map(|c| u8::try_from(c).unwrap());
            json!(grid::select_lod(
                float(&input["p"]),
                current,
                &lod_params(&input["params"])
            ))
        }
        "lod_sequence" => {
            let p = lod_params(&input["params"]);
            let mut level = None;
            let levels: Vec<u8> = input["p"]
                .as_array()
                .unwrap()
                .iter()
                .map(|px| {
                    let l = grid::select_lod(float(px), level, &p);
                    level = Some(l);
                    l
                })
                .collect();
            json!(levels)
        }
        "deep_link_parse" => match grid::parse_deep_link(input["path"].as_str().unwrap()) {
            Ok(l) => json!({ "x": l.x, "y": l.y, "zoom_dp": l.zoom_dp }),
            Err(_) => Value::Null,
        },
        "deep_link_format" => json!(grid::format_deep_link(
            i32_(&input["x"]),
            i32_(&input["y"]),
            input["zoom_dp"].as_u64().map(|z| u32::try_from(z).unwrap()),
        )),
        other => panic!("unknown vector group {other:?}"),
    }
}

/// Structural equality with floats compared bit for bit (`serde_json` equality already does this for
/// finite numbers; this also reports the path of the first difference).
fn assert_same(path: &str, expected: &Value, actual: &Value) {
    match (expected, actual) {
        (Value::Object(e), Value::Object(a)) => {
            let mut ek: Vec<_> = e.keys().collect();
            let mut ak: Vec<_> = a.keys().collect();
            ek.sort();
            ak.sort();
            assert_eq!(ek, ak, "{path}: keys");
            for (k, v) in e {
                assert_same(&format!("{path}.{k}"), v, &a[k]);
            }
        }
        (Value::Array(e), Value::Array(a)) => {
            assert_eq!(e.len(), a.len(), "{path}: length");
            for (i, (ev, av)) in e.iter().zip(a).enumerate() {
                assert_same(&format!("{path}[{i}]"), ev, av);
            }
        }
        (Value::Number(e), Value::Number(a)) if e.is_f64() || a.is_f64() => {
            let (e, a) = (e.as_f64().unwrap(), a.as_f64().unwrap());
            assert_eq!(e.to_bits(), a.to_bits(), "{path}: {e} != {a}");
        }
        _ => assert_eq!(expected, actual, "{path}"),
    }
}

#[test]
fn committed_vectors_match_the_implementation() {
    let doc = load();
    assert_eq!(doc["schema"], json!(1));
    assert_eq!(
        int(&doc["params"]["chunk_size"]),
        i64::from(grid::CHUNK_SIZE)
    );

    let cases = doc["cases"].as_object().expect("cases object");
    let descriptions = doc["descriptions"]
        .as_object()
        .expect("descriptions object");
    let mut names: Vec<&str> = cases.keys().map(String::as_str).collect();
    names.sort_unstable();
    let mut known = GROUPS.to_vec();
    known.sort_unstable();
    assert_eq!(names, known, "vector groups");

    let mut total = 0;
    for (group, list) in cases {
        assert!(
            descriptions.get(group).and_then(Value::as_str).is_some(),
            "{group}: description"
        );
        let list = list.as_array().expect("case list");
        assert!(!list.is_empty(), "{group}: no cases");
        for (i, c) in list.iter().enumerate() {
            let actual = evaluate(group, &c["input"]);
            assert_same(&format!("{group}[{i}]"), &c["expected"], &actual);
            total += 1;
        }
    }
    assert!(total >= 500, "only {total} cases");
}

#[test]
fn default_params_are_valid() {
    let doc = load();
    let p = &doc["params"];
    lod_params(&json!({
        "thresholds_px": p["lod_thresholds_px"],
        "hysteresis_percent": p["lod_hysteresis_percent"],
    }));
    ZoomParams::new(
        u32_(&p["zoom_out_floor_dp"]),
        u32_(&p["zoom_in_max_viewport_percent"]),
    )
    .unwrap();
}
