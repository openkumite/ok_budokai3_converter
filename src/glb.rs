//! Writes models as binary glTF 2.0.
use crate::formats::{Image, Keys, Material, Model, Motion};
use anyhow::Result;
use serde_json::{Value, json};
use std::collections::HashMap;

const FPS: f32 = 60.0;

pub fn png(img: &Image) -> Result<Vec<u8>> {
    let mut out = vec![];
    let mut e = png::Encoder::new(&mut out, img.w as u32, img.h as u32);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    e.write_header()?.write_image_data(&img.rgba)?;
    Ok(out)
}

/// A 3x4 matrix (rotation+scale columns, then translation), column-major.
pub type Mat = [[f32; 3]; 4];
pub fn apply(m: &Mat, p: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|r| m[0][r] * p[0] + m[1][r] * p[1] + m[2][r] * p[2] + m[3][r])
}
pub fn world(model: &Model) -> Vec<Mat> {
    let local: Vec<Mat> = model
        .iter()
        .map(|n| {
            let ([x, y, z, w], s) = (n.rotation, n.scale);
            [
                [(1.0 - 2.0 * (y * y + z * z)) * s[0], 2.0 * (x * y + z * w) * s[0], 2.0 * (x * z - y * w) * s[0]],
                [2.0 * (x * y - z * w) * s[1], (1.0 - 2.0 * (x * x + z * z)) * s[1], 2.0 * (y * z + x * w) * s[1]],
                [2.0 * (x * z + y * w) * s[2], 2.0 * (y * z - x * w) * s[2], (1.0 - 2.0 * (x * x + y * y)) * s[2]],
                n.position,
            ]
        })
        .collect();
    (0..model.len())
        .map(|i| {
            let (mut m, mut at) = (local[i], model[i].parent);
            for _ in 0..model.len() {
                let Some(p) = at else { break };
                let t = &local[p];
                m = [0, 1, 2, 3].map(|c| {
                    let v = apply(t, m[c]);
                    if c == 3 { v } else { [0, 1, 2].map(|r| v[r] - t[3][r]) }
                });
                at = model[p].parent;
            }
            m
        })
        .collect()
}
fn inverse(m: &Mat) -> [f32; 16] {
    use crate::formats::{cross, dot};
    let (a, b, c) = (m[0], m[1], m[2]);
    let det = dot(a, cross(b, c));
    let k = if det.abs() < 1e-20 { 0.0 } else { 1.0 / det };
    let rows = [cross(b, c), cross(c, a), cross(a, b)].map(|r| r.map(|v| v * k));
    let mut o = [0.0; 16];
    for (r, row) in rows.iter().enumerate() {
        for c in 0..3 {
            o[c * 4 + r] = row[c];
        }
        o[12 + r] = -dot(*row, m[3]);
    }
    o[15] = 1.0;
    o
}

#[derive(Default)]
struct Buf {
    bin: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
    seen: HashMap<(Vec<u8>, u32), usize>,
}
impl Buf {
    fn view(&mut self, data: &[u8]) -> usize {
        self.bin.resize(self.bin.len().next_multiple_of(4), 0);
        self.views.push(json!({"buffer": 0, "byteOffset": self.bin.len(), "byteLength": data.len()}));
        self.bin.extend(data);
        self.views.len() - 1
    }
    fn accessor(&mut self, data: Vec<u8>, comp: u32, kind: &str, count: usize, extra: Value) -> usize {
        let view = self.view(&data);
        let mut a = json!({"bufferView": view, "componentType": comp, "type": kind, "count": count});
        for (k, v) in extra.as_object().into_iter().flatten() {
            a[k] = v.clone();
        }
        self.accessors.push(a);
        self.accessors.len() - 1
    }
    /// Key times repeat across most tracks, so identical ones are stored once.
    fn shared(&mut self, data: Vec<u8>, comp: u32, kind: &str, count: usize, extra: Value) -> usize {
        let key = (data.clone(), comp);
        if let Some(i) = self.seen.get(&key) {
            return *i;
        }
        let i = self.accessor(data, comp, kind, count, extra);
        self.seen.insert(key, i);
        i
    }
}
fn bytes<'a>(v: impl IntoIterator<Item = &'a f32>) -> Vec<u8> {
    v.into_iter().flat_map(|f| f.to_le_bytes()).collect()
}

/// Bone name without the per-character prefix: XGOK_BODY, GOK_BODY and XGOK_BODY_1 are all BODY.
fn bone(name: &str) -> &str {
    let s = name.split_once('_').map_or(name, |s| s.1);
    if s.starts_with("BODY_") { "BODY" } else { s }
}

pub struct Object<'a> {
    pub model: &'a Model,
    /// clip-name prefix and its motions
    pub motions: Vec<(String, &'a [Motion])>,
}

pub struct Written {
    pub glb: Vec<u8>,
    pub triangles: usize,
    pub clips: usize,
}

pub fn write(objects: &[Object], textures: &[Option<Image>]) -> Result<Written> {
    let mut b = Buf::default();
    let (mut nodes, mut meshes, mut skins, mut animations): (Vec<Value>, Vec<Value>, Vec<Value>, Vec<Value>) =
        Default::default();
    let (mut images, mut samplers, mut texs, mut mats): (Vec<Value>, Vec<Value>, Vec<Value>, Vec<Value>) =
        Default::default();
    let (mut roots, mut image_ids, mut mat_ids) = (vec![], HashMap::new(), HashMap::<(Material, bool), usize>::new());
    let mut triangles = 0;
    for ob in objects {
        let (model, first) = (ob.model, nodes.len());
        for (i, n) in model.iter().enumerate() {
            let mut v = json!({"name": n.name, "rotation": n.rotation, "translation": n.position, "scale": n.scale});
            let kids: Vec<usize> =
                (0..model.len()).filter(|k| model[*k].parent == Some(i)).map(|k| first + k).collect();
            if !kids.is_empty() {
                v["children"] = json!(kids);
            }
            if n.parent.is_none() {
                roots.push(first + i);
            }
            nodes.push(v);
        }
        let mut skin = None;
        for (i, n) in model.iter().enumerate() {
            let mut prims = vec![];
            for p in n.parts.iter().filter(|p| !p.indices.is_empty()) {
                triangles += p.indices.len() / 3;
                let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
                for v in &p.vertices {
                    for k in 0..3 {
                        lo[k] = lo[k].min(v.pos[k]);
                        hi[k] = hi[k].max(v.pos[k]);
                    }
                }
                let count = p.vertices.len();
                let m = p.material;
                let mut at = json!({"POSITION": b.accessor(bytes(p.vertices.iter().flat_map(|v| &v.pos)), 5126, "VEC3", count, json!({"min": lo, "max": hi}))});
                if m.normals {
                    let unit = |v: [f32; 3]| {
                        let l = crate::formats::dot(v, v).sqrt();
                        if l > 1e-6 { v.map(|c| c / l) } else { [0.0, 1.0, 0.0] }
                    };
                    let d: Vec<[f32; 3]> = p.vertices.iter().map(|v| unit(v.normal)).collect();
                    at["NORMAL"] = json!(b.accessor(bytes(d.iter().flatten()), 5126, "VEC3", count, Value::Null));
                }
                if m.texture.is_some() {
                    at["TEXCOORD_0"] = json!(b.accessor(
                        bytes(p.vertices.iter().flat_map(|v| &v.uv)),
                        5126,
                        "VEC2",
                        count,
                        Value::Null
                    ));
                }
                let mut faded = false;
                if m.colors {
                    // the GS multiplies in gamma space, glTF in linear: convert the colours
                    let d = p
                        .vertices
                        .iter()
                        .flat_map(|v| {
                            faded |= v.color[3] < 0.99;
                            let c = v.color.map(|c| c.clamp(0.0, 1.0));
                            [c[0].powf(2.2), c[1].powf(2.2), c[2].powf(2.2), c[3]].map(|c| (c * 65535.0) as u16)
                        })
                        .flat_map(u16::to_le_bytes)
                        .collect();
                    at["COLOR_0"] = json!(b.accessor(d, 5123, "VEC4", count, json!({"normalized": true})));
                }
                if n.skinned {
                    let j = p
                        .vertices
                        .iter()
                        .flat_map(|v| [v.joints[0].0, v.joints[1].0, 0, 0])
                        .flat_map(u16::to_le_bytes)
                        .collect();
                    let w: Vec<f32> =
                        p.vertices.iter().flat_map(|v| [v.joints[0].1, v.joints[1].1, 0.0, 0.0]).collect();
                    at["JOINTS_0"] = json!(b.accessor(j, 5123, "VEC4", count, Value::Null));
                    at["WEIGHTS_0"] = json!(b.accessor(bytes(&w), 5126, "VEC4", count, Value::Null));
                }
                let material = match mat_ids.get(&(m, faded)) {
                    Some(i) => *i,
                    None => {
                        let img = m.texture.and_then(|t| textures.get(t as usize)?.as_ref());
                        let mut v = json!({
                            "doubleSided": true,
                            "pbrMetallicRoughness": {"metallicFactor": 0, "roughnessFactor": 1,
                                "baseColorFactor": m.tint.map(|c| f32::from_bits(c).clamp(0.0, 1.0))},
                        });
                        if let (Some(img), Some(t)) = (img, m.texture) {
                            let image = match image_ids.get(&t) {
                                Some(i) => *i,
                                None => {
                                    let view = b.view(&png(img)?);
                                    images.push(json!({"bufferView": view, "mimeType": "image/png", "name": format!("tex{t:02}")}));
                                    image_ids.insert(t, images.len() - 1);
                                    images.len() - 1
                                }
                            };
                            let wrap = |c: bool| if c { 33071 } else { 10497 };
                            samplers.push(json!({"magFilter": 9729, "minFilter": 9987, "wrapS": wrap(m.clamp.0), "wrapT": wrap(m.clamp.1)}));
                            texs.push(json!({"source": image, "sampler": samplers.len() - 1}));
                            v["pbrMetallicRoughness"]["baseColorTexture"] = json!({"index": texs.len() - 1});
                        }
                        let alpha = |f: fn(u8) -> bool| {
                            img.map_or(0, |i| i.rgba.as_chunks::<4>().0.iter().filter(|p| f(p[3])).count())
                        };
                        if m.blend
                            && (m.additive || faded || alpha(|a| (16..240).contains(&a)) * 20 > alpha(|_| true).max(1))
                        {
                            v["alphaMode"] = json!("BLEND");
                        } else if m.blend || m.cutout {
                            v["alphaMode"] = json!("MASK"); // sorts correctly, unlike BLEND
                        }
                        if m.additive {
                            v["extras"] = json!({"additive": true}); // glTF has no additive mode; the gallery reads this
                        }
                        if !m.normals {
                            v["extensions"] = json!({"KHR_materials_unlit": {}});
                        }
                        mats.push(v);
                        mat_ids.insert((m, faded), mats.len() - 1);
                        mats.len() - 1
                    }
                };
                let ix = p.indices.iter().flat_map(|i| i.to_le_bytes()).collect();
                let ix = b.accessor(ix, 5125, "SCALAR", p.indices.len(), Value::Null);
                prims.push(json!({"attributes": at, "indices": ix, "material": material}));
            }
            if prims.is_empty() {
                continue;
            }
            meshes.push(json!({"name": n.name, "primitives": prims}));
            if n.skinned {
                let skin = *skin.get_or_insert_with(|| {
                    let inv: Vec<f32> = world(model).iter().flat_map(inverse).collect();
                    let inv = b.accessor(bytes(&inv), 5126, "MAT4", model.len(), Value::Null);
                    skins.push(
                        json!({"inverseBindMatrices": inv, "joints": (first..first + model.len()).collect::<Vec<_>>()}),
                    );
                    skins.len() - 1
                });
                roots.push(nodes.len());
                nodes.push(json!({"name": format!("{}_skin", n.name), "mesh": meshes.len() - 1, "skin": skin}));
            } else {
                nodes[first + i]["mesh"] = json!(meshes.len() - 1);
            }
        }
        let character = model.iter().any(|n| n.skinned);
        let mut bones = HashMap::new();
        for (i, n) in model.iter().enumerate() {
            bones.entry(bone(&n.name)).or_insert(first + i);
        }
        for (prefix, motions) in &ob.motions {
            for m in *motions {
                let (mut channels, mut samps) = (vec![], vec![]);
                for t in &m.tracks {
                    let Some(node) = bones.get(bone(&t.bone)) else { continue };
                    let time: Vec<f32> = t.frames.iter().map(|f| *f as f32 / FPS).collect();
                    let n = time.len();
                    let input =
                        b.shared(bytes(&time), 5126, "SCALAR", n, json!({"min": [time[0]], "max": [time[n - 1]]}));
                    let (path, output) = match &t.keys {
                        Keys::Rotation(r) => {
                            let d = r
                                .iter()
                                .flatten()
                                .map(|c| (c * 32767.0).round() as i16)
                                .flat_map(i16::to_le_bytes)
                                .collect();
                            ("rotation", b.shared(d, 5122, "VEC4", n, json!({"normalized": true})))
                        }
                        Keys::Position(p) => {
                            // characters store offsets from the rest pose, everything else stores positions
                            let rest = if character { model[node - first].position } else { [0.0; 3] };
                            let d: Vec<f32> =
                                p.iter().flat_map(|v| [v[0] + rest[0], v[1] + rest[1], v[2] + rest[2]]).collect();
                            ("translation", b.shared(bytes(&d), 5126, "VEC3", n, Value::Null))
                        }
                        Keys::Scale(p) => ("scale", b.shared(bytes(p.iter().flatten()), 5126, "VEC3", n, Value::Null)),
                    };
                    channels.push(json!({"sampler": samps.len(), "target": {"node": node, "path": path}}));
                    samps.push(json!({"input": input, "output": output}));
                }
                if !channels.is_empty() {
                    animations.push(
                        json!({"name": format!("{prefix} {:03}", m.slot), "channels": channels, "samplers": samps}),
                    );
                }
            }
        }
    }
    let clips = animations.len();
    b.bin.resize(b.bin.len().next_multiple_of(4), 0);
    let mut doc = json!({
        "asset": {"version": "2.0", "generator": "ok_budokai3_converter"},
        "scene": 0, "scenes": [{"nodes": roots}],
        "buffers": [{"byteLength": b.bin.len()}],
    });
    if mats.iter().any(|m| m.get("extensions").is_some()) {
        doc["extensionsUsed"] = json!(["KHR_materials_unlit"]);
    }
    for (k, v) in [
        ("nodes", nodes),
        ("meshes", meshes),
        ("skins", skins),
        ("animations", animations),
        ("materials", mats),
        ("textures", texs),
        ("images", images),
        ("samplers", samplers),
        ("accessors", b.accessors),
        ("bufferViews", b.views),
    ] {
        if !v.is_empty() {
            doc[k] = Value::Array(v); // glTF forbids empty arrays
        }
    }
    let mut js = serde_json::to_vec(&doc)?;
    js.resize(js.len().next_multiple_of(4), b' ');
    let mut glb = b"glTF".to_vec();
    for v in [2, (28 + js.len() + b.bin.len()) as u32, js.len() as u32] {
        glb.extend(v.to_le_bytes());
    }
    glb.extend(b"JSON");
    glb.extend(js);
    glb.extend((b.bin.len() as u32).to_le_bytes());
    glb.extend(b"BIN\0");
    glb.extend(b.bin);
    Ok(Written { glb, triangles, clips })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::formats::{Node, Track};

    #[test]
    fn character_positions_are_offsets() {
        let has = |skinned, v: [f32; 3]| {
            let model = vec![Node {
                name: "X_ARM".into(),
                parent: None,
                rotation: [0.0, 0.0, 0.0, 1.0],
                position: [1.0, 2.0, 3.0],
                scale: [1.0; 3],
                parts: vec![],
                skinned,
            }];
            let motions = [Motion {
                slot: 0,
                tracks: vec![Track {
                    bone: "Y_ARM".into(),
                    frames: vec![0],
                    keys: Keys::Position(vec![[10.0, 0.0, 0.0]]),
                }],
            }];
            let glb = write(&[Object { model: &model, motions: vec![("Main".into(), &motions)] }], &[]).unwrap().glb;
            let want: Vec<u8> = v.iter().flat_map(|c| c.to_le_bytes()).collect();
            glb.windows(12).any(|w| w == want)
        };
        assert!(has(true, [11.0, 2.0, 3.0]));
        assert!(has(false, [10.0, 0.0, 0.0]));
    }
}
