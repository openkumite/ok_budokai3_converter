//! `budokai3_convert DISC OUT [PARTS]` (README.md).
use anyhow::{Result, bail};
use ok_budokai3_converter::{
    LANGUAGES, arenas,
    disc::{Afs, Disc},
    fighters,
    formats::is,
    images, props,
};
use ok_converter_common::{
    disc::Disc as DiscImage,
    io::{StdFs, print_line},
};
use rayon::prelude::*;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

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
    let files = &StdFs(out.into());
    let disc = &Disc::open(&DiscImage::open_path_in(image.as_ref(), out, &print_line)?)?;
    let open = |name: &str| disc.afs(&format!("USR/{name}"));
    let cmn = open("DATA_CMN.AFS")?;
    if go("models") {
        save(out, "fighters", fighters(&cmn, files)?)?;
        save(out, "arenas", arenas(&cmn, files)?)?;
        save(out, "props", props(&cmn, files)?)?;
    }
    if go("video") {
        save(out, "video", video(disc, &cmn, out)?)?;
    }
    if go("images") {
        let sets = LANGUAGES.iter().map(|(f, l)| Ok((*l, open(f)?))).collect::<Result<Vec<_>>>()?;
        save(out, "images", images(&sets, files)?)?;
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
