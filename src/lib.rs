//! The converter as a library: `main.rs` is its command line, ok_budokai3_pak_builder builds OpenKumite's pak with it.
pub mod disc;
pub mod formats;
pub mod glb;
pub mod sound;
mod thumb;

use anyhow::{Context, Result, bail};
use disc::Afs;
use formats::{Image, Model, Motion, amb, amm, amo, amt, is};
use glb::Object;
use ok_converter_common::io::Vfs;
use rayon::prelude::*;
use serde_json::{Value, json};
use std::{
    collections::{HashSet, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
};
use thumb::View;

/// Name, first and last costume entry, motion packs, all as DATA_CMN.AFS entry numbers.
/// The disc has no fighter table that can be read as text; the names come from the models' bone prefixes.
#[rustfmt::skip]
const FIGHTERS: &[(&str, usize, usize, &[usize])] = &[
    ("Android 16", 70, 71, &[74]), ("Android 17", 75, 76, &[79]), ("Android 18", 80, 82, &[85]),
    ("Omega Shenron", 86, 87, &[90]), ("Dr. Gero (Android 20)", 91, 92, &[95]), ("Babidi", 96, 96, &[]),
    ("Bardock", 99, 100, &[103]), ("Super Buu (Gohan absorbed)", 104, 105, &[139, 140]),
    ("Super Buu (Gotenks absorbed)", 107, 108, &[138, 140]), ("Bulma", 110, 110, &[113]), ("Buu ghost", 114, 114, &[]),
    ("Super Buu (Piccolo absorbed)", 116, 117, &[137, 140]), ("Broly", 119, 122, &[127]),
    ("Majin Buu", 128, 129, &[132]), ("Super Buu", 133, 134, &[140]), ("Kid Buu", 141, 142, &[145]),
    ("Cell", 146, 151, &[159]), ("Cell Jr.", 160, 161, &[164]), ("Cooler", 166, 171, &[175]),
    ("Dabura", 176, 177, &[180]), ("Frieza", 181, 193, &[202]), ("Fat Gogeta", 214, 215, &[224]), ("Gogeta", 217, 220, &[224]),
    ("Gohan", 225, 230, &[234]), ("Teen Gohan", 235, 240, &[245]), ("Kid Gohan", 246, 248, &[251]),
    ("Kid Goku", 252, 253, &[256]), ("Captain Ginyu", 258, 259, &[262]), ("Goku", 264, 281, &[286]),
    ("Great Saiyaman", 287, 288, &[291]), ("Goten", 292, 295, &[298]), ("Gotenks", 299, 304, &[314, 318]),
    ("Gotenks ghost", 306, 307, &[]), ("Fat Gotenks", 308, 309, &[314]), ("Kibito", 319, 319, &[]), ("Krillin", 321, 323, &[327]),
    ("Kibito Kai", 328, 329, &[337]), ("Supreme Kai", 333, 334, &[337]), ("Nappa", 339, 340, &[343]),
    ("Piccolo", 344, 346, &[350]), ("Raditz", 352, 353, &[356]), ("Recoome", 358, 359, &[362]),
    ("Saibaman", 363, 364, &[367]), ("Hercule", 369, 370, &[374]), ("Kid Trunks", 375, 378, &[381]),
    ("Trunks", 382, 385, &[389]), ("Tien", 390, 391, &[394]), ("Uub", 395, 396, &[399]), ("Videl", 400, 401, &[404]),
    ("Vegeta", 406, 419, &[425, 427]), ("Vegito", 428, 431, &[434]), ("Yamcha", 435, 437, &[440]),
];
/// Entries 44, 46... of DATA_CMN.AFS. Named by what they show, since the disc keeps the titles as pictures.
const STAGES: &[&str] = &[
    "Red Ribbon Base",
    "World Tournament",
    "Inside Buu",
    "Rocky Plains",
    "Stone Mountains",
    "Supreme Kai's World",
    "Archipelago",
    "Hyperbolic Time Chamber",
    "Planet Namek",
    "Grasslands",
    "Wasteland",
    "Ruined City",
    "City",
];
/// Story-mode maps stored as loose entries: model, textures and maybe motion follow each other.
const MAPS: &[(&str, usize)] = &[
    ("World map: Earth", 3765),
    ("World map: Earth, far terrain", 3767),
    ("World map: Namek", 3800),
    ("World map: Namek, far terrain", 3802),
];
pub const LANGUAGES: &[(&str, &str)] = &[
    ("DATA_CMN.AFS", "Common"),
    ("DATA_ENG.AFS", "English"),
    ("DATA_FRA.AFS", "French"),
    ("DATA_GER.AFS", "German"),
    ("DATA_ITA.AFS", "Italian"),
    ("DATA_SPN.AFS", "Spanish"),
];

/// Writes <dir>/<id>.glb and its thumbnail. Returns None when there is nothing to draw.
fn export(
    out: &dyn Vfs,
    dir: &str,
    id: &str,
    name: &str,
    objects: &[Object],
    tex: &[Option<Image>],
    view: View,
) -> Result<Option<Value>> {
    let w = glb::write(objects, tex)?;
    if w.triangles == 0 {
        return Ok(None);
    }
    let picture = thumb::render(&objects.iter().map(|o| o.model).collect::<Vec<_>>(), tex, view);
    if picture.rgba.iter().all(|c| *c == 0) {
        return Ok(None); // energy streaks that only show while the game scrolls their texture
    }
    let base = format!("{dir}/{id}");
    out.write(&format!("{base}.glb"), &w.glb)?;
    out.write(&format!("{base}.png"), &glb::png(&picture)?)?;
    Ok(Some(json!({"name": name, "file": format!("{base}.glb"), "thumb": format!("{base}.png"),
        "triangles": w.triangles, "clips": w.clips, "bytes": w.glb.len(), "inside": view == View::Inside})))
}

/// The three AMMs of a pack are the fighter's own set, the shared-skeleton set and extras.
fn pack(cmn: &Afs, i: usize) -> Result<Vec<(String, Vec<Motion>)>> {
    let d = cmn.get(i)?;
    Ok(amb(&d)
        .into_iter()
        .filter(|b| is(b, b"#AMM"))
        .zip(["Main", "Shared", "Extra"])
        .map(|(b, n)| (n.to_string(), amm(b)))
        .collect())
}

/// Who has a part of the head in the entry before their first: Hercule's hair, the glass of the others' scouters.
/// (Goku's and Vegeta's scouters are there too, but are things to equip.)
const WORN: [&str; 6] = ["Bardock", "Captain Ginyu", "Nappa", "Raditz", "Recoome", "Hercule"];

/// Puts the piece in `d` on the model's head.
fn wear(model: &mut Model, tex: &mut Vec<Option<Image>>, d: &[u8]) -> Result<()> {
    let [m, t] = amb(d)[..] else { bail!("not a model with its textures") };
    let [mut piece] = <[_; 1]>::try_from(amo(m).context("no model")?).ok().context("more than one bone")?;
    piece.parent = Some(model.iter().position(|n| n.name.ends_with("_HEAD")).context("no head")?);
    for p in &mut piece.parts {
        p.material.texture = p.material.texture.map(|t| t + tex.len() as u32);
        p.material.ramp = p.material.ramp.map(|t| t + tex.len() as u32);
    }
    tex.extend(amt(t));
    model.push(piece);
    Ok(())
}

pub fn fighters(cmn: &Afs, out: &dyn Vfs) -> Result<Vec<Value>> {
    let per: Vec<Vec<Value>> = FIGHTERS
        .par_iter()
        .map(|&(name, from, to, packs)| {
            let mut sets = vec![];
            for (n, p) in packs.iter().enumerate() {
                for (label, m) in pack(cmn, *p)? {
                    sets.push((if n == 0 { label } else { format!("{label} {}", n + 1) }, m));
                }
            }
            if name == "Goku" {
                // entry 165: moves every fighter shares; kept on one fighter to avoid 130 copies
                sets.extend(pack(cmn, 165)?.into_iter().map(|(l, m)| (format!("Common {l}"), m)));
            }
            let mut items = vec![];
            for i in from..=to {
                let d = cmn.get(i)?;
                let [m, t] = amb(&d)[..] else { bail!("entry {i} is not a fighter") };
                let (mut model, mut tex) = (amo(m).with_context(|| format!("fighter model {i}"))?, amt(t));
                if WORN.contains(&name) {
                    wear(&mut model, &mut tex, &cmn.get(from - 1)?)
                        .with_context(|| format!("head piece {}", from - 1))?;
                }
                // a camera on its stand and a handheld game, for his scenes alone
                for n in model.iter_mut().filter(|n| ["STN_CAMERA", "XSTN_GAME"].contains(&&*n.name)) {
                    n.parts.clear();
                }
                formats::bake_ramps(&mut model, &mut tex);
                let motions = sets.iter().map(|(l, m)| (l.clone(), &m[..])).collect();
                let label = if from == to { name.to_string() } else { format!("{name}, model {}", i - from + 1) };
                if let Some(mut v) = export(
                    out,
                    "fighters",
                    &i.to_string(),
                    &label,
                    &[Object { model: &model, motions }],
                    &tex,
                    View::Front,
                )? {
                    v["group"] = json!(name);
                    items.push(v);
                }
            }
            Ok(items)
        })
        .collect::<Result<_>>()?;
    Ok(per.into_iter().flatten().collect())
}

pub fn arenas(cmn: &Afs, out: &dyn Vfs) -> Result<Vec<Value>> {
    let stages: Vec<Vec<Value>> = STAGES
        .par_iter()
        .enumerate()
        .map(|(n, name)| {
            let entry = 44 + n * 2;
            let d = cmn.get(entry)?;
            let (areas, loose) =
                amb(&d).first().and_then(|m| formats::mdd(m)).with_context(|| format!("stage {entry}"))?;
            let mut items = vec![];
            let several = areas.len() > 1;
            let named = areas
                .iter()
                .enumerate()
                .map(|(k, a)| (if several { format!("{name}, area {}", k + 1) } else { name.to_string() }, a));
            for (k, (label, area)) in named.chain([(format!("{name}, objects"), &loose)]).enumerate() {
                let parsed = area
                    .models
                    .iter()
                    .map(|(m, a)| Some((amo(m)?, a.map(amm).unwrap_or_default())))
                    .collect::<Option<Vec<_>>>()
                    .with_context(|| format!("models of stage {entry}"))?;
                let objects: Vec<Object> =
                    parsed.iter().map(|(model, m)| Object { model, motions: vec![("Stage".into(), &m[..])] }).collect();
                items.extend(export(
                    out,
                    "arenas",
                    &format!("{entry}_{k}"),
                    &label,
                    &objects,
                    &amt(area.textures),
                    if k < areas.len() { View::Inside } else { View::Above },
                )?);
            }
            Ok(items)
        })
        .collect::<Result<_>>()?;
    let maps: Vec<Option<Value>> = MAPS
        .par_iter()
        .map(|&(name, i)| {
            let model = amo(&cmn.get(i)?).with_context(|| format!("map {i}"))?;
            let motions = amm(&cmn.get(i + 2)?);
            export(
                out,
                "arenas",
                &i.to_string(),
                name,
                &[Object { model: &model, motions: vec![("Map".into(), &motions)] }],
                &amt(&cmn.get(i + 1)?),
                View::Above,
            )
        })
        .collect::<Result<_>>()?;
    Ok(stages.into_iter().flatten().chain(maps.into_iter().flatten()).collect())
}

/// A model outside the fighter and arena lists, with the textures and motion stored beside it.
struct Prop {
    id: String,
    model: Vec<u8>,
    textures: Vec<u8>,
    motion: Vec<u8>,
}

fn highest_texture(m: &Model) -> usize {
    m.iter().flat_map(|n| &n.parts).filter_map(|p| p.material.texture).map(|t| t as usize + 1).max().unwrap_or(0)
}

fn collect(id: String, blocks: &[&[u8]], found: &mut Vec<Prop>) {
    for (i, b) in blocks.iter().enumerate() {
        if is(b, b"#AMB") {
            collect(format!("{id}_{i}"), &amb(b), found);
        }
        let Some(model) = amo(b) else { continue };
        let need = highest_texture(&model);
        // own textures and motion come right after a model; effects fall back to the archive's main block
        let own = blocks[i + 1..].iter().take(3).take_while(|b| !is(b, b"#AMO"));
        let fits = |b: &&&[u8]| is(b, b"#AMT") && disc::at(b, 16).unwrap_or(0) >= need;
        let textures =
            own.clone().find(fits).or_else(|| blocks[..i].iter().rev().find(fits)).or_else(|| blocks.iter().find(fits));
        found.push(Prop {
            id: format!("{id}_{i}"),
            model: b.to_vec(),
            textures: textures.map_or(vec![], |t| t.to_vec()),
            motion: own.clone().find(|b| is(b, b"#AMM")).map_or(vec![], |m| m.to_vec()),
        });
    }
}

fn hash(d: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    d.hash(&mut h);
    h.finish()
}

pub fn props(cmn: &Afs, out: &dyn Vfs) -> Result<Vec<Value>> {
    let mut found = vec![];
    let n = cmn.entries.len();
    for i in (0..70).chain(441..n) {
        let d = cmn.get(i)?;
        if is(&d, b"#AMB") {
            collect(i.to_string(), &amb(&d), &mut found);
        } else if is(&d, b"#AMO") && !MAPS.iter().any(|m| m.1 == i) {
            let next: Vec<Vec<u8>> = (i + 1..(i + 3).min(n)).map(|k| cmn.get(k)).collect::<Result<_>>()?;
            let pick = |m| next.iter().take_while(|d| !is(d, b"#AMO")).find(|d| is(d, m)).cloned().unwrap_or_default();
            found.push(Prop { id: i.to_string(), textures: pick(b"#AMT"), motion: pick(b"#AMM"), model: d });
        }
    }
    let mut seen = HashSet::new();
    found.retain(|p| seen.insert(hash((&p.model, &p.textures)))); // stages and moves reuse many effects
    let per: Vec<Vec<Value>> = found
        .par_iter()
        .map(|p| {
            let motion = amm(&p.motion);
            let mut items = vec![];
            for (k, mut model) in amo(&p.model).into_iter().chain(formats::alternates(&p.model)).enumerate() {
                let mut tex = amt(&p.textures);
                formats::bake_ramps(&mut model, &mut tex);
                let motions = if k == 0 { vec![("Motion".into(), &motion[..])] } else { vec![] };
                let title = model
                    .first()
                    .map(|n| n.name.trim_start_matches('X'))
                    .filter(|n| !n.starts_with("node") && *n != "ROOT" && *n != "MODEL_L00_EFT");
                let id = if k == 0 { p.id.clone() } else { format!("{}v{k}", p.id) };
                let name = title.map_or(format!("Effect {id}"), |t| format!("{t} ({id})"));
                items.extend(export(
                    out,
                    "props",
                    &id,
                    &name,
                    &[Object { model: &model, motions }],
                    &tex,
                    View::Front,
                )?);
            }
            Ok(items)
        })
        .collect::<Result<_>>()?;
    Ok(per.into_iter().flatten().collect())
}

fn texture_blocks(d: &[u8], id: String, found: &mut Vec<(String, Vec<Option<Image>>)>) {
    if is(d, b"#AMT") {
        found.push((id, amt(d)));
    } else {
        for (k, b) in amb(d).into_iter().enumerate() {
            texture_blocks(b, format!("{id}_{k}"), found);
        }
    }
}

/// 2D art. Fighter and map textures are already inside their GLBs. Art that a language shares with an
/// earlier set (most of it) is written once.
pub fn images(sets: &[(&str, Afs)], out: &dyn Vfs) -> Result<Vec<Value>> {
    let (mut seen, mut items) = (HashSet::new(), vec![]);
    for (language, afs) in sets {
        let common = *language == "Common";
        let in_glb = |i: usize| common && ((70..441).contains(&i) || MAPS.iter().any(|m| m.1 + 1 == i));
        let decoded: Vec<Vec<(String, Vec<Option<Image>>)>> = (0..afs.entries.len())
            .into_par_iter()
            .filter(|i| !in_glb(*i))
            .map(|i| {
                let mut found = vec![];
                texture_blocks(&afs.get(i)?, format!("{i:04}"), &mut found);
                Ok(found)
            })
            .collect::<Result<_>>()?;
        let mut jobs = vec![];
        for (id, block) in decoded.into_iter().flatten() {
            let kind = if common && id.contains('_') { "Effects" } else { "Interface" };
            for (k, mut img) in block.into_iter().enumerate().filter_map(|(k, i)| Some((k, i?))) {
                if img.rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 0) {
                    img.rgba.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255); // drawn without alpha by the game
                }
                let blank = img.rgba.as_chunks::<4>().0.iter().all(|p| p[..] == img.rgba[..4]);
                if !blank && seen.insert(hash((img.w, img.h, &img.rgba))) {
                    jobs.push((format!("images/{}/{id}-{k:02}.png", language.to_lowercase()), kind, img));
                }
            }
        }
        jobs.par_iter().try_for_each(|(f, _, img)| out.write(f, &glb::png(img)?))?;
        items.extend(
            jobs.iter()
                .map(|(f, kind, img)| json!({"file": f, "group": language, "kind": kind, "w": img.w, "h": img.h})),
        );
    }
    Ok(items)
}
