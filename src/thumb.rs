//! Small software renderer for gallery thumbnails (rest pose).
use crate::formats::{Image, Model, Vertex, cross, dot, sub};
use crate::glb::{apply, world};

const SIZE: usize = 320;

#[derive(Clone, Copy, PartialEq)]
pub enum View {
    Front,
    Above,
    /// Perspective from the middle of a stage, the only place where its sky dome does not hide it.
    Inside,
}
const NEAR: f32 = 5.0;

pub fn render(models: &[&Model], textures: &[Option<Image>], camera: View) -> Image {
    let (yaw, pitch) = match camera {
        View::Front => (0.45f32, 0.12f32),
        View::Above => (0.6, 0.6),
        View::Inside => (0.6, 0.12),
    };
    let view = |p: [f32; 3]| {
        let p = if camera == View::Inside { [p[0], p[1] - 40.0, p[2]] } else { p };
        let (x, z) = (p[0] * yaw.cos() - p[2] * yaw.sin(), p[0] * yaw.sin() + p[2] * yaw.cos());
        [x, p[1] * pitch.cos() - z * pitch.sin(), p[1] * pitch.sin() + z * pitch.cos()]
    };
    let mut tris = vec![];
    for model in models {
        let w = world(model);
        for (i, n) in model.iter().enumerate() {
            for p in &n.parts {
                let pos: Vec<_> =
                    p.vertices.iter().map(|v| view(if n.skinned { v.pos } else { apply(&w[i], v.pos) })).collect();
                for t in p.indices.as_chunks::<3>().0 {
                    let t = [t[0] as usize, t[1] as usize, t[2] as usize];
                    let (tp, tv) = (t.map(|k| pos[k]), t.map(|k| p.vertices[k]));
                    if camera == View::Inside {
                        tris.extend(project(tp, tv).into_iter().map(|(a, b)| (a, b, p.material)));
                    } else {
                        tris.push((tp, tv, p.material));
                    }
                }
            }
        }
    }
    // opaque first, so that blended surfaces have something behind them
    tris.sort_by_key(|t| t.2.blend);
    // frame the middle 96% of the points so that one stray polygon does not shrink the rest
    let range = |axis: usize| {
        let mut v: Vec<f32> = tris.iter().flat_map(|t| t.0.map(|p| p[axis])).filter(|f| f.is_finite()).collect();
        v.sort_by(f32::total_cmp);
        let cut = if camera == View::Above { v.len() / 50 } else { 0 };
        if v.is_empty() { (0.0, 1.0) } else { (v[cut], v[v.len() - 1 - cut]) }
    };
    let ((x0, x1), (y0, y1)) = if camera == View::Inside { ((-0.7, 0.7), (-0.7, 0.7)) } else { (range(0), range(1)) };
    let scale = SIZE as f32 * 0.94 / (x1 - x0).max(y1 - y0).max(1e-6);
    let (cx, cy, half) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0, SIZE as f32 / 2.0);
    let mut out = Image { w: SIZE, h: SIZE, rgba: vec![0; SIZE * SIZE * 4] };
    let mut depth = vec![f32::MIN; SIZE * SIZE];
    for (pos, vert, mat) in &tris {
        let img = mat.texture.and_then(|t| textures.get(t as usize)?.as_ref());
        let s = pos.map(|p| [half + (p[0] - cx) * scale, half - (p[1] - cy) * scale]);
        let area = (s[1][0] - s[0][0]) * (s[2][1] - s[0][1]) - (s[2][0] - s[0][0]) * (s[1][1] - s[0][1]);
        if area.abs() < 1e-9 || !area.is_finite() {
            continue;
        }
        let face = cross(sub(pos[1], pos[0]), sub(pos[2], pos[0]));
        let light = if mat.normals { 0.65 + 0.35 * (face[2].abs() / dot(face, face).sqrt()) } else { 1.0 };
        let span = |a: usize| {
            let v = s.map(|p| p[a]);
            let lo = v[0].min(v[1]).min(v[2]).max(0.0) as usize;
            lo..(v[0].max(v[1]).max(v[2]).clamp(0.0, SIZE as f32 - 1.0) as usize + 1).min(SIZE)
        };
        for y in span(1) {
            for x in span(0) {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let edge =
                    |a: [f32; 2], b: [f32; 2]| ((b[0] - a[0]) * (py - a[1]) - (b[1] - a[1]) * (px - a[0])) / area;
                let k = [edge(s[1], s[2]), edge(s[2], s[0]), edge(s[0], s[1])];
                if k.iter().any(|v| *v < 0.0) {
                    continue;
                }
                let z = k[0] * pos[0][2] + k[1] * pos[1][2] + k[2] * pos[2][2];
                // in perspective z is 1/depth, which corrects the interpolation
                let k = if camera == View::Inside { [0, 1, 2].map(|i| k[i] * pos[i][2] / z) } else { k };
                let mix = |f: &dyn Fn(usize) -> f32| k[0] * f(0) + k[1] * f(1) + k[2] * f(2);
                let o = y * SIZE + x;
                if z <= depth[o] {
                    continue;
                }
                let mut c = [0, 1, 2, 3].map(|j| mix(&|i| vert[i].color[j]) * f32::from_bits(mat.tint[j]) * 255.0);
                if let Some(img) = img {
                    let pick = |v: f32, n: usize, clamp: bool| {
                        let v = if clamp { v.clamp(0.0, 0.9999) } else { v - v.floor() };
                        ((v * n as f32) as usize).min(n - 1)
                    };
                    let (u, v) = (
                        pick(mix(&|i| vert[i].uv[0]), img.w, mat.clamp.0),
                        pick(mix(&|i| vert[i].uv[1]), img.h, mat.clamp.1),
                    );
                    for j in 0..4 {
                        c[j] *= img.rgba[(v * img.w + u) * 4 + j] as f32 / 255.0;
                    }
                }
                let a = if mat.blend || mat.cutout { c[3] / 255.0 } else { 1.0 };
                if a < 0.1 {
                    continue;
                }
                let dst = &mut out.rgba[o * 4..o * 4 + 4];
                for j in 0..3 {
                    let base = if mat.additive { dst[j] as f32 } else { dst[j] as f32 * (1.0 - a) };
                    dst[j] = (base + c[j] * light * a).min(255.0) as u8;
                }
                dst[3] = dst[3].max((a * 255.0) as u8);
                if a > 0.5 && !mat.additive {
                    depth[o] = z;
                }
            }
        }
    }
    out
}

type Tri = ([[f32; 3]; 3], [Vertex; 3]);
/// Clips against the near plane and divides by depth; the result keeps "bigger z is closer".
fn project(p: [[f32; 3]; 3], v: [Vertex; 3]) -> Vec<Tri> {
    let mut poly: Vec<([f32; 3], Vertex)> = vec![];
    for i in 0..3 {
        let ((a, va), (b, vb)) = ((p[i], v[i]), (p[(i + 1) % 3], v[(i + 1) % 3]));
        let (da, db) = (-a[2] - NEAR, -b[2] - NEAR);
        if da >= 0.0 {
            poly.push((a, va));
        }
        if (da >= 0.0) != (db >= 0.0) {
            let t = da / (da - db);
            let mix = |x: f32, y: f32| x + (y - x) * t;
            let mut m = va;
            m.uv = [0, 1].map(|k| mix(va.uv[k], vb.uv[k]));
            m.color = [0, 1, 2, 3].map(|k| mix(va.color[k], vb.color[k]));
            poly.push(([0, 1, 2].map(|k| mix(a[k], b[k])), m));
        }
    }
    let flat: Vec<_> = poly.into_iter().map(|(p, v)| ([p[0] / -p[2], p[1] / -p[2], 1.0 / -p[2]], v)).collect();
    (1..flat.len().max(2) - 1)
        .map(|i| ([flat[0].0, flat[i].0, flat[i + 1].0], [flat[0].1, flat[i].1, flat[i + 1].1]))
        .collect()
}
