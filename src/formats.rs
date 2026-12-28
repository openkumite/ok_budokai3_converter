//! Parsers for the Dimps containers: AMB (archive), AMT (textures), AMO/AMG (models), AMM (motions), MDD (stages).
//! All offsets come from the file, so every read is bounds-checked and malformed data yields `None`.
use crate::disc::{at, u32le};
use std::collections::HashMap;

pub fn f32le(d: &[u8], o: usize) -> Option<f32> {
    u32le(d, o).map(f32::from_bits)
}
fn floats<const N: usize>(d: &[u8], o: usize) -> Option<[f32; N]> {
    let mut r = [0.0; N];
    for (i, v) in r.iter_mut().enumerate() {
        *v = f32le(d, o + i * 4)?;
    }
    Some(r)
}
pub fn is(d: &[u8], magic: &[u8; 4]) -> bool {
    d.starts_with(magic)
}

pub fn amb(d: &[u8]) -> Vec<&[u8]> {
    let read = || {
        let (n, t) = (at(d, 16)?, at(d, 20)?);
        (0..n.min(d.len() / 16))
            .map(|i| {
                let (o, z) = (at(d, t + i * 16)?, at(d, t + i * 16 + 4)?);
                d.get(o..o.checked_add(z)?)
            })
            .collect::<Option<Vec<_>>>()
    };
    if is(d, b"#AMB") { read().unwrap_or_default() } else { vec![] }
}

#[derive(Clone)]
pub struct Image {
    pub w: usize,
    pub h: usize,
    pub rgba: Vec<u8>,
}

/// Textures keep their table position: meshes refer to them by index.
pub fn amt(d: &[u8]) -> Vec<Option<Image>> {
    if !is(d, b"#AMT") {
        return vec![];
    }
    let (n, t) = (at(d, 16).unwrap_or(0).min(d.len() / 4), at(d, 20).unwrap_or(0));
    (0..n).map(|i| texture(d, at(d, t + i * 4)?)).collect()
}

/// Pixels and palettes are stored as ready-to-send DMA packets, so each starts with a VIF code and a GIF tag.
const GIF_TAG: usize = 32;

fn texture(d: &[u8], e: usize) -> Option<Image> {
    let (psm, dims) = (at(d, e + 8)?, at(d, e + 16)?);
    let (w, h, px, pal) = (dims & 0xffff, dims >> 16, at(d, e + 20)? + GIF_TAG, at(d, e + 36)? + GIF_TAG);
    if e == 0 || w == 0 || h == 0 || w > 1024 || h > 1024 {
        return None;
    }
    let eight = match psm {
        0x13 => true,
        0x14 => false,
        _ => return None,
    };
    let src = d.get(px..px.checked_add(if eight { w * h } else { (w * h).div_ceil(2) })?)?;
    let pal = d.get(pal..pal.checked_add(if eight { 1024 } else { 64 })?)?;
    let mut rgba = Vec::with_capacity(w * h * 4);
    for i in 0..w * h {
        let c = if eight {
            let c = src[i] as usize;
            // CSM1 palettes store entries 8-15 and 16-23 of each 32 swapped
            (c & !0x18) | (c & 8) << 1 | (c & 16) >> 1
        } else {
            (src[i / 2] >> ((i & 1) * 4) & 15) as usize
        };
        let p = &pal[c * 4..c * 4 + 4];
        rgba.extend([p[0], p[1], p[2], (p[3] as u32 * 255 / 128).min(255) as u8]); // GS alpha: 0x80 = opaque
    }
    Some(Image { w, h, rgba })
}

/// The game draws characters twice: the base texture, then a ramp subtracted from it that holds the skin or hair
/// colour, from shadow (left) to light (right). glTF has no such pass, so the lit colour is baked in.
pub fn bake_ramps(model: &mut Model, textures: &mut Vec<Option<Image>>) {
    let mut done: HashMap<(u32, u32), u32> = HashMap::new();
    for m in model.iter_mut().flat_map(|n| &mut n.parts).map(|p| &mut p.material) {
        let (Some(t), Some(r)) = (m.texture, m.ramp.take()) else { continue };
        let baked = *done.entry((t, r)).or_insert_with(|| {
            let get = |i: u32| textures.get(i as usize).and_then(|t| t.as_ref());
            let (Some(base), Some(ramp)) = (get(t), get(r)) else { return t };
            // the brightest tone of the middle row; the outermost columns are bleed
            let row = &ramp.rgba[ramp.h / 2 * ramp.w * 4..][..ramp.w * 4];
            let lit = row
                .as_chunks::<4>()
                .0
                .iter()
                .skip(ramp.w / 8)
                .take(ramp.w * 3 / 4)
                .min_by_key(|c| c[..3].iter().map(|v| *v as u32).sum::<u32>());
            let (mut img, Some(lit)) = (base.clone(), lit) else { return t };
            for p in img.rgba.as_chunks_mut::<4>().0 {
                for k in 0..3 {
                    // alpha marks what the ramp must not touch, such as eyes
                    p[k] = p[k].saturating_sub((lit[k] as u32 * (255 - p[3] as u32) / 255) as u8);
                }
            }
            textures.push(Some(img));
            textures.len() as u32 - 1
        });
        m.texture = Some(baked);
    }
}

#[derive(Clone, Copy, Default)]
pub struct Vertex {
    pub pos: [f32; 3],
    pub normal: [f32; 3],
    pub color: [f32; 4],
    pub uv: [f32; 2],
    /// (joint, weight) pairs; only meaningful when the mesh is skinned
    pub joints: [(u16, f32); 2],
}
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Material {
    pub texture: Option<u32>,
    /// toon shading ramp, removed by `bake_ramps`
    pub ramp: Option<u32>,
    /// without either of these the texture's alpha is a shading mask, not transparency, and must be ignored
    pub blend: bool,
    pub cutout: bool,
    pub additive: bool,
    pub clamp: (bool, bool),
    pub normals: bool,
    pub colors: bool,
    /// base colour, as bits so the material can be a map key
    pub tint: [u32; 4],
}
pub struct Part {
    pub material: Material,
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
}
pub struct Node {
    pub name: String,
    pub parent: Option<usize>,
    pub rotation: [f32; 4],
    pub position: [f32; 3],
    pub scale: [f32; 3],
    pub parts: Vec<Part>,
    pub skinned: bool,
}
pub type Model = Vec<Node>;

fn amgs(d: &[u8]) -> Option<Vec<&[u8]>> {
    let (n, t) = (at(d, 24)?, at(d, 28)?);
    (0..n.min(256)).map(|i| d.get(at(d, t + i * 4)?..)).collect()
}
fn names(d: &[u8], o: usize, n: usize) -> Vec<String> {
    (0..n)
        .map(|i| {
            let s = d.get(o + i * 32..o + i * 32 + 32).unwrap_or(&[]);
            String::from_utf8_lossy(s.split(|c| *c == 0).next().unwrap_or(&[])).into_owned()
        })
        .collect()
}

/// The model in its default state. AMG 0 holds the whole skeleton; the others are alternates (see `alternates`).
pub fn amo(d: &[u8]) -> Option<Model> {
    if !is(d, b"#AMO") {
        return None;
    }
    amg(amgs(d)?.first()?, &names(d, at(d, 36)?, at(d, 16)?.min(4096)))
}
/// Effects keep one unrelated mesh per AMG in a single-node AMO; this returns AMG 1 onwards.
pub fn alternates(d: &[u8]) -> Vec<Model> {
    if at(d, 16) != Some(1) {
        return vec![];
    }
    amgs(d).unwrap_or_default().iter().skip(1).filter_map(|g| amg(g, &[])).collect()
}

fn amg(q: &[u8], names: &[String]) -> Option<Model> {
    if !is(q, b"#AMG") {
        return None;
    }
    let (n, base) = (at(q, 16)?.min(4096), at(q, 20)?);
    let index = |o: usize| (o >= base && o != 0).then(|| (o - base) / 80).filter(|i| *i < n);
    let mut nodes: Model = vec![];
    // vertex address inside the AMG -> (bone, weight); a vertex is listed under one bone only
    let mut skin: HashMap<usize, (usize, f32)> = HashMap::new();
    for i in 0..n {
        let e = base + i * 80;
        nodes.push(Node {
            name: names.get(i).filter(|s| !s.is_empty()).cloned().unwrap_or_else(|| format!("node{i}")),
            parent: index(at(q, e + 64)?).filter(|p| *p != i),
            rotation: floats(q, e)?,
            position: floats(q, e + 16)?,
            scale: floats(q, e + 32)?,
            parts: vec![],
            skinned: false,
        });
        let mesh = at(q, e + 52)?;
        let groups = if mesh == 0 { 0 } else { at(q, mesh + 8)? };
        if groups == 0 {
            continue;
        }
        for g in 0..at(q, groups + 12)?.min(256) {
            let g = groups + 16 + g * 32;
            let w = f32le(q, g)?;
            // full entries are pos+address+normal (32 bytes), short ones pos+address (16)
            for (count, list, stride) in [(at(q, g + 4)?, at(q, g + 8)?, 32), (at(q, g + 12)?, at(q, g + 16)?, 16)] {
                for k in 0..count.min(q.len() / stride) {
                    skin.insert(at(q, list + k * stride + 12)?, (i, w));
                }
            }
        }
    }
    for i in 0..n {
        let mesh = at(q, base + i * 80 + 52)?;
        let list = if mesh == 0 { 0 } else { at(q, mesh + 4)? };
        if list == 0 {
            continue;
        }
        let (count, table) = (at(q, list)?, at(q, list + 4)?);
        for s in 0..count.min(4096) {
            submesh(q, list + at(q, list + table + s * 4)?, i, &skin, &mut nodes)?;
        }
    }
    Some(nodes)
}

fn submesh(q: &[u8], o: usize, node: usize, skin: &HashMap<usize, (usize, f32)>, nodes: &mut Model) -> Option<()> {
    let flags = at(q, o)?;
    let (normals, colors, uvs) = (flags & 1 != 0, flags & 2 != 0, flags & 4 != 0);
    let stride = 16 * (1 + (normals || colors) as usize + uvs as usize);
    let reg = |r: usize| (0..5).map(|i| o + 0x40 + i * 16).find(|p| at(q, p + 8) == Some(r)).and_then(|p| at(q, p));
    let clamp = reg(0x08).unwrap_or(0); // CLAMP_1
    let material = Material {
        texture: u32le(q, o + 8).filter(|t| *t != u32::MAX && uvs),
        ramp: u32le(q, o + 12).filter(|t| *t != u32::MAX && uvs),
        blend: flags & 0x800 != 0,
        cutout: flags & 0x1000 != 0,
        additive: flags & 0x800 != 0 && reg(0x42) == Some(0x48), // ALPHA_1: Cs*As + Cd
        clamp: (clamp & 3 == 1, clamp >> 2 & 3 == 1),
        normals,
        colors,
        tint: {
            let (a, b) = (floats::<4>(q, o + 0x20)?, floats::<4>(q, o + 0x30)?); // untextured parts use the second one
            [0, 1, 2, 3].map(|i| (a[i] * b[i]).to_bits())
        },
    };
    let slot = match nodes[node].parts.iter().position(|p| p.material == material) {
        Some(s) => s,
        None => {
            nodes[node].parts.push(Part { material, vertices: vec![], indices: vec![] });
            nodes[node].parts.len() - 1
        }
    };
    let mut part =
        std::mem::replace(&mut nodes[node].parts[slot], Part { material, vertices: vec![], indices: vec![] });
    let mut pos = o + 0x90 + 16;
    let end = pos + (at(q, o + 0x90)? & 0xffff) * 16;
    while pos < end {
        let code = u32le(q, pos)?;
        pos += 4;
        // every packet on the disc is an UNPACK V4-32 (0x6c); the rest are NOP/MSCAL/MSCNT
        if code >> 24 & 0x7f != 0x6c {
            continue;
        }
        let (strip, count) = (at(q, pos)? != 0, at(q, pos + 4)?.min(256));
        let first = part.vertices.len() as u32;
        for k in 0..count {
            let v = pos + 16 + k * stride;
            let mut vx = Vertex { pos: floats(q, v)?, color: [1.0; 4], ..Default::default() };
            if normals {
                vx.normal = floats(q, v + 16)?;
            } else if colors {
                vx.color = floats(q, v + 16)?;
            }
            if uvs {
                vx.uv = floats(q, v + stride - 16)?;
            }
            vx.joints = [(node as u16, 1.0), (0, 0.0)];
            if let Some(&(bone, w)) = skin.get(&v) {
                nodes[node].skinned = true;
                // only one bone is stored; its parent carries what is left of the weight
                let parent = nodes[bone].parent.unwrap_or(bone);
                vx.joints = if w < 0.999 {
                    [(bone as u16, w), (parent as u16, 1.0 - w)]
                } else {
                    [(bone as u16, 1.0), (0, 0.0)]
                };
            }
            part.vertices.push(vx);
        }
        let count = count as u32;
        let tris: Vec<[u32; 3]> = if strip {
            (2..count).map(|k| if k & 1 == 0 { [k - 2, k - 1, k] } else { [k - 1, k - 2, k] }).collect()
        } else {
            (0..count / 3).map(|k| [k * 3, k * 3 + 1, k * 3 + 2]).collect()
        };
        for t in tris {
            let [a, b, c] = t.map(|k| part.vertices[(first + k) as usize]);
            let face = cross(sub(b.pos, a.pos), sub(c.pos, a.pos));
            if dot(face, face) == 0.0 {
                continue;
            }
            let n = [0, 1, 2].map(|i| a.normal[i] + b.normal[i] + c.normal[i]);
            // the PS2 never culls, so strips are not wound consistently; trust the normals
            let t = if dot(face, n) < 0.0 { [t[0], t[2], t[1]] } else { t };
            part.indices.extend(t.map(|k| first + k));
        }
        pos += (code >> 16 & 0xff) as usize * 16;
    }
    nodes[node].parts[slot] = part;
    Some(())
}

pub fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
pub fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub enum Keys {
    Rotation(Vec<[f32; 4]>),
    Position(Vec<[f32; 3]>),
    Scale(Vec<[f32; 3]>),
}
pub struct Track {
    pub bone: String,
    pub frames: Vec<u32>,
    pub keys: Keys,
}
pub struct Motion {
    pub slot: usize,
    pub tracks: Vec<Track>,
}

pub fn amm(d: &[u8]) -> Vec<Motion> {
    let read = || {
        if !is(d, b"#AMM") {
            return None;
        }
        let (n, t, bones) = (at(d, 16)?, at(d, 20)?, at(d, 24)?.min(4096));
        let names = names(d, at(d, 28)?, bones);
        let mut out = vec![];
        for slot in 0..n.min(d.len() / 16) {
            let (flags, table) = (at(d, t + slot * 16)?, at(d, t + slot * 16 + 12)?);
            if table == 0 {
                continue; // most slots are empty: the table is indexed by move id
            }
            let per = if flags & 0x10 != 0 { 3 } else { 2 };
            let mut tracks = vec![];
            for (b, bone) in names.iter().enumerate() {
                for kind in 0..per {
                    let o = at(d, table + (b * per + kind) * 4)?;
                    if o != 0 {
                        tracks.extend(track(d, o, kind).map(|(frames, keys)| Track {
                            bone: bone.clone(),
                            frames,
                            keys,
                        }));
                    }
                }
            }
            out.push(Motion { slot, tracks });
        }
        Some(out)
    };
    read().unwrap_or_default()
}

fn track(d: &[u8], o: usize, kind: usize) -> Option<(Vec<u32>, Keys)> {
    let n = at(d, o + 8)?;
    let (mut frames, mut rot, mut vec) = (vec![], vec![], vec![]);
    for k in 0..n.min(d.len() / 8) {
        let e = o + 12 + k * if kind == 0 { 8 } else { 16 };
        let frame = if kind == 0 { u32le(d, e)? & 0xffff } else { u32le(d, e)? };
        if frames.last().is_some_and(|l| *l >= frame) {
            continue; // glTF needs strictly increasing times
        }
        frames.push(frame);
        if kind == 0 {
            let s = |i: usize| {
                i16::from_le_bytes([d[e + 2 + i * 2], d[e + 3 + i * 2]]) as f32 * std::f32::consts::PI / 32768.0
            };
            d.get(e..e + 8)?;
            rot.push(euler([s(0), s(1), s(2)]));
        } else {
            vec.push(floats(d, e + 4)?);
        }
    }
    let keys = match kind {
        0 => Keys::Rotation(rot),
        1 => Keys::Position(vec),
        _ => Keys::Scale(vec),
    };
    (!frames.is_empty()).then_some((frames, keys))
}

/// X first, then Y, then Z: q = qz * qy * qx.
pub fn euler(r: [f32; 3]) -> [f32; 4] {
    let [(sx, cx), (sy, cy), (sz, cz)] = r.map(|a| (a / 2.0).sin_cos());
    [sx * cy * cz - cx * sy * sz, cx * sy * cz + sx * cy * sz, cx * cy * sz - sx * sy * cz, cx * cy * cz + sx * sy * sz]
}

/// One set of models that share a texture block.
pub struct StageArea<'a> {
    pub textures: &'a [u8],
    pub models: Vec<(&'a [u8], Option<&'a [u8]>)>,
}
/// Stage file: the playable areas (intact, destroyed...), then the loose objects.
pub fn mdd(d: &[u8]) -> Option<(Vec<StageArea<'_>>, StageArea<'_>)> {
    if !is(d, b"#MDD") {
        return None;
    }
    // an object wrapper is {_, _, AMO offset, AMM offset or 0}
    let object = |o: usize| Some((d.get(at(d, o + 8)?..)?, at(d, o + 12).filter(|a| *a != 0).and_then(|a| d.get(a..))));
    let (areas, extras) = (at(d, 4)?.min(8), at(d, 8)?.min(64));
    let mut out = vec![];
    for i in 0..areas {
        let a = at(d, 0x40 + i * 4)?;
        let (count, textures, list) = (at(d, a + 0x90)?.min(256), at(d, a + 0xa4)?, at(d, a + 0xa8)?);
        out.push(StageArea {
            textures: d.get(textures..)?,
            models: (0..count).map(|k| object(at(d, list + k * 4)?)).collect::<Option<_>>()?,
        });
    }
    let loose = StageArea {
        textures: if extras > 0 { d.get(0x60..)? } else { &[] },
        models: (0..extras).filter_map(|k| object(at(d, 0x40 + (areas + k) * 4)?)).collect(),
    };
    Some((out, loose))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn euler_applies_x_then_y_then_z() {
        let h = std::f32::consts::FRAC_PI_2;
        let q = euler([h, h, 0.0]); // y-axis -X90-> z -Y90-> x
        let (u, w, v) = ([q[0], q[1], q[2]], q[3], [0.0, 1.0, 0.0]);
        let t = cross(u, v).map(|c| c * 2.0);
        let c = cross(u, t);
        let r = [0, 1, 2].map(|i| v[i] + w * t[i] + c[i]);
        assert!((r[0] - 1.0).abs() < 1e-5 && r[1].abs() < 1e-5 && r[2].abs() < 1e-5, "{r:?}");
    }

    #[test]
    fn texture_unswizzles_palette_and_scales_alpha() {
        let mut d = vec![0u8; 0x84 + 32 + 1024];
        d[..4].copy_from_slice(b"#AMT");
        let mut put = |o: usize, v: u32| d[o..o + 4].copy_from_slice(&v.to_le_bytes());
        for (o, v) in [(16, 1), (20, 0x20), (0x20, 0x30), (0x38, 0x13), (0x40, 0x10004), (0x44, 0x60), (0x54, 0x84)] {
            put(o, v);
        }
        put(0xa4 + 16 * 4, 0x80_03_02_01); // stored at 16, so it is colour 8
        d[0x80] = 8;
        let img = amt(&d)[0].clone().unwrap();
        assert_eq!((img.w, img.h, &img.rgba[..4]), (4, 1, &[1u8, 2, 3, 255][..]));
    }

    #[test]
    fn ramp_is_subtracted_except_where_masked() {
        let img = |rgba: Vec<u8>, w| Some(Image { w, h: 1, rgba });
        let mut tex = vec![
            img(vec![255, 255, 255, 0, 255, 255, 255, 255], 2),
            img([90, 90, 90, 0].repeat(4).into_iter().chain([30, 60, 100, 0].repeat(4)).collect(), 8),
        ];
        let material = Material {
            texture: Some(0),
            ramp: Some(1),
            blend: false,
            cutout: false,
            additive: false,
            clamp: (true, true),
            normals: true,
            colors: false,
            tint: [0; 4],
        };
        let part = || Part { material, vertices: vec![], indices: vec![] };
        let mut model = vec![Node {
            name: String::new(),
            parent: None,
            rotation: [0.0; 4],
            position: [0.0; 3],
            scale: [1.0; 3],
            parts: vec![part(), part()],
            skinned: false,
        }];
        bake_ramps(&mut model, &mut tex);
        assert_eq!(model[0].parts[1].material.texture, Some(2));
        assert_eq!(tex.len(), 3);
        assert_eq!(tex[2].as_ref().unwrap().rgba, [225, 195, 155, 0, 255, 255, 255, 255]);
    }

    #[test]
    fn truncated_input_is_rejected_not_a_panic() {
        for magic in [b"#AMB", b"#AMT", b"#AMO", b"#AMM", b"#MDD"] {
            for len in [4, 24, 64, 200] {
                let mut d = vec![0x7fu8; len];
                d[..4].copy_from_slice(magic);
                assert!(amb(&d).is_empty() && amo(&d).is_none() && amm(&d).is_empty() && mdd(&d).is_none());
                assert!(amt(&d).iter().all(|t| t.is_none()));
            }
        }
    }
}
