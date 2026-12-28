//! `budokai3_convert DISC OUT [PARTS]` (README.md).
mod disc;
mod formats;
mod glb;
mod thumb;

use anyhow::{Context, Result, bail};
use disc::{Afs, Disc};
use formats::{Image, Model, Motion, amb, amm, amo, amt, is};
use glb::Object;
use ok_converter_common::{disc::Disc as DiscImage, io::print_line};
use rayon::prelude::*;
use serde_json::{Value, json};
use std::{
    collections::{HashSet, hash_map::DefaultHasher},
    fs,
    hash::{Hash, Hasher},
    io::Write,
    path::Path,
    process::{Command, Stdio},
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
    ("Kid Gohan", 225, 230, &[234]), ("Teen Gohan", 235, 240, &[245]), ("Gohan", 246, 248, &[251]),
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
const LANGUAGES: &[(&str, &str)] = &[
    ("DATA_CMN.AFS", "Common"),
    ("DATA_ENG.AFS", "English"),
    ("DATA_FRA.AFS", "French"),
    ("DATA_GER.AFS", "German"),
    ("DATA_ITA.AFS", "Italian"),
    ("DATA_SPN.AFS", "Spanish"),
];

const PARTS: [&str; 4] = ["models", "audio", "video", "images"];

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let [_, image, out, parts @ ..] = &args[..] else {
        bail!("usage: budokai3_convert <disc image> <output folder> [{}]", PARTS.join(" "));
    };
    if let Some(p) = parts.iter().find(|p| !PARTS.contains(&p.as_str())) {
        bail!("unknown part {p}; there are {}", PARTS.join(", "));
    }
    let go = |p: &str| parts.is_empty() || parts.iter().any(|x| x == p);
    if (go("audio") || go("video"))
        && !Command::new("ffmpeg").arg("-version").stdout(Stdio::null()).status().is_ok_and(|s| s.success())
    {
        bail!("music, voices and video need ffmpeg on the PATH");
    }
    let out = Path::new(out);
    fs::create_dir_all(out)?;
    let disc = &Disc::open(&DiscImage::open_path_in(image.as_ref(), out, &print_line)?)?;
    let open = |name: &str| disc.afs(&format!("USR/{name}"));
    let cmn = open("DATA_CMN.AFS")?;
    if go("models") {
        save(out, "fighters", fighters(&cmn, out)?)?;
        save(out, "arenas", arenas(&cmn, out)?)?;
        save(out, "props", props(&cmn, out)?)?;
    }
    if go("video") {
        save(out, "video", video(disc, &cmn, out)?)?;
    }
    if go("images") {
        let sets = LANGUAGES.iter().map(|(f, l)| Ok((*l, open(f)?))).collect::<Result<Vec<_>>>()?;
        save(out, "images", images(&sets, out)?)?;
    }
    if go("audio") {
        let (music, voices) = audio(&open("ADX_USA.AFS")?, out)?;
        save(out, "ost", music)?;
        save(out, "voices", voices)?;
    }
    gallery(out)
}

/// One JSON list per tab.
fn save(out: &Path, tab: &str, items: Vec<Value>) -> Result<()> {
    println!("{tab}: {} items", items.len());
    fs::create_dir_all(out.join("data"))?;
    Ok(fs::write(out.join(format!("data/{tab}.json")), serde_json::to_vec(&items)?)?)
}

fn gallery(out: &Path) -> Result<()> {
    macro_rules! copy {
        ($($f:literal)*) => { $(
            let p = out.join($f);
            fs::create_dir_all(p.parent().unwrap_or(out))?;
            fs::write(p, include_bytes!(concat!("../viewer/", $f)))?;
        )* };
    }
    copy!("index.html" "vendor/LICENSE" "vendor/three.module.js" "vendor/three.core.js" "vendor/loaders/GLTFLoader.js"
        "vendor/controls/OrbitControls.js" "vendor/utils/BufferGeometryUtils.js" "vendor/utils/SkeletonUtils.js");
    println!("Done. View it with: serve 8931 {}", out.display());
    Ok(())
}

/// Writes <dir>/<id>.glb and its thumbnail. Returns None when there is nothing to draw.
fn export(
    out: &Path,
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
    fs::create_dir_all(out.join(dir))?;
    fs::write(out.join(format!("{base}.glb")), &w.glb)?;
    fs::write(out.join(format!("{base}.png")), glb::png(&picture)?)?;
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

fn fighters(cmn: &Afs, out: &Path) -> Result<Vec<Value>> {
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

fn arenas(cmn: &Afs, out: &Path) -> Result<Vec<Value>> {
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

fn props(cmn: &Afs, out: &Path) -> Result<Vec<Value>> {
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

fn ffmpeg(input: &[u8], args: &[&str], to: &Path) -> Result<()> {
    let mut c = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-i", "pipe:0"])
        .args(args)
        .arg(to)
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    // ffmpeg may stop reading before the padding at the end; its exit status decides
    let _ = c.stdin.take().map(|mut i| i.write_all(input));
    let r = c.wait_with_output()?;
    if !r.status.success() {
        bail!("ffmpeg failed on {}: {}", to.display(), String::from_utf8_lossy(&r.stderr));
    }
    Ok(())
}

fn video(disc: &Disc, cmn: &Afs, out: &Path) -> Result<Vec<Value>> {
    fs::create_dir_all(out.join("video"))?;
    let mut jobs: Vec<(String, String, Vec<u8>)> = vec![];
    for (path, lba, size) in disc.files.iter().filter(|f| f.0.ends_with(".SFD")) {
        let f = path.trim_start_matches("USR/");
        let name = match f {
            "OPENING.SFD" => "Budokai 3 opening",
            "ENDING00.SFD" => "Ending",
            "DBZ2OPEU.SFD" => "Budokai 2 opening (Europe)",
            "DBZ2OPUS.SFD" => "Budokai 2 opening (USA)",
            other => other,
        };
        jobs.push((f.trim_end_matches(".SFD").to_lowercase(), name.into(), disc.read(*lba, 0, *size)?));
    }
    for i in 0..cmn.entries.len() {
        if cmn.entries[i].1 > 100_000 {
            let d = cmn.get(i)?;
            if is(&d, &[0, 0, 1, 0xba]) {
                jobs.push((format!("clip{i}"), format!("Clip {i}"), d));
            }
        }
    }
    jobs.iter()
        .map(|(id, name, d)| {
            let file = format!("video/{id}.mp4");
            // 512x448 is shown as 4:3 on a TV; the square clips are used as textures and stay square
            ffmpeg(
                d,
                &[
                    "-vf",
                    "scale=w='if(gt(iw,ih),640,iw)':h='if(gt(iw,ih),480,ih)':flags=lanczos,setsar=1",
                    "-c:v",
                    "libx264",
                    "-crf",
                    "18",
                    "-preset",
                    "medium",
                    "-pix_fmt",
                    "yuv420p",
                    "-c:a",
                    "aac",
                    "-b:a",
                    "192k",
                    "-movflags",
                    "+faststart",
                ],
                &out.join(&file),
            )?;
            Ok(json!({"name": name, "file": file}))
        })
        .collect()
}

/// ADX header: channels at 7, sample rate at 8, sample count at 12, all big-endian.
fn adx_seconds(d: &[u8]) -> Option<(u8, f64)> {
    let be = |o: usize| Some(u32::from_be_bytes(d.get(o..o + 4)?.try_into().ok()?));
    if d.first() != Some(&0x80) || be(8)? == 0 {
        return None;
    }
    Some((d[7], be(12)? as f64 / be(8)? as f64))
}

fn audio(afs: &Afs, out: &Path) -> Result<(Vec<Value>, Vec<Value>)> {
    for d in ["ost", "voices"] {
        fs::create_dir_all(out.join(d))?;
    }
    let done: Vec<Option<(bool, Value)>> = (0..afs.entries.len())
        .into_par_iter()
        .map(|i| {
            let d = afs.get(i)?;
            let Some((channels, seconds)) = adx_seconds(&d) else { return Ok(None) };
            let music = channels == 2; // every music track is stereo and every voice clip is mono
            let (dir, rate, name) =
                if music { ("ost", "192k", format!("Track {i}")) } else { ("voices", "80k", format!("Voice {i:04}")) };
            let file = format!("{dir}/{i:04}.m4a");
            ffmpeg(&d, &["-c:a", "aac", "-b:a", rate, "-movflags", "+faststart"], &out.join(&file))?;
            Ok(Some((music, json!({"name": name, "file": file, "seconds": (seconds * 10.0).round() / 10.0}))))
        })
        .collect::<Result<_>>()?;
    let (music, voices): (Vec<_>, Vec<_>) = done.into_iter().flatten().partition(|t| t.0);
    let numbered = music.into_iter().enumerate().map(|(n, (_, mut v))| {
        v["name"] = json!(format!("Track {:02}", n + 1));
        v
    });
    Ok((numbered.collect(), voices.into_iter().map(|v| v.1).collect()))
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
fn images(sets: &[(&str, Afs)], out: &Path) -> Result<Vec<Value>> {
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
        fs::create_dir_all(out.join("images").join(language.to_lowercase()))?;
        jobs.par_iter().try_for_each(|(f, _, img)| Ok::<_, anyhow::Error>(fs::write(out.join(f), glb::png(img)?)?))?;
        items.extend(
            jobs.iter()
                .map(|(f, kind, img)| json!({"file": f, "group": language, "kind": kind, "w": img.w, "h": img.h})),
        );
    }
    Ok(items)
}
