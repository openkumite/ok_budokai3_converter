# ok_budokai3_converter

Converts your own Dragon Ball Z: Budokai 3 disc (PlayStation 2, Europe, SLES-52730) into standard files: fighters with
their motions, arenas, effects, music, voices, pictures and movies, with an HTML5 gallery to look through them. It is one
of the converters of [OpenKumite](https://github.com/openkumite/openkumite), an open-source 3D fighting game engine, and
reads discs through [ok_converter_common](https://github.com/openkumite/ok_converter_common).

> **Unofficial.** ok_budokai3_converter is not affiliated with, endorsed or sponsored by the makers or publishers of
> Dragon Ball Z: Budokai 3. All trademarks belong to their owners. This repository contains no game data: you need your
> own legally obtained disc, which the converter reads on your computer. Do not ask for, or share, disc images or
> converted files.

To play the game in OpenKumite, use the [pak builder](https://github.com/openkumite/ok_budokai3_pak_builder), which is
made on this converter.

## Usage

    cargo run --release -- "Dragon Ball Z - Budokai 3 (Europe).iso" converted
    cargo install --git https://github.com/openkumite/ok_converter_common --bin serve
    serve 8931 converted                        # then open http://127.0.0.1:8931/

The disc may be in any format ok_converter_common reads (.iso, .chd, .bin/.cue...), also inside a .zip or .7z (unpacked
into a temporary file of 4.7 GB in the output folder). Add any of `models audio video images` to convert only those again.
Music, voices and movies need `ffmpeg`. The whole output is about 2 GB.

| Folder | What |
|---|---|
| `fighters/` | 176 fighter models (every costume and form) as GLB: mesh, skeleton, motions |
| `arenas/` | 34 GLB: the arenas, their loose objects and the story mode's maps |
| `props/` | 187 effect and object models, GLB |
| `ost/` | 65 songs, M4A |
| `voices/` | 4475 voice clips, M4A |
| `video/` | the openings, the ending and 14 short clips, MP4 |
| `images/` | 42611 textures and menu pictures by language, PNG |
| `data/*.json` | the lists the gallery reads |

Clips are named after their set and slot (`Main 084`); the disc has no names for motions, songs or voices. The motions
every fighter shares are in Goku's files only (`Common ...`).

## Limits

- Some fighters and all arenas are named by what they show, so a name may be wrong.
- Motions are taken to run at 60 frames per second.
- The game shades fighters with a second, subtracted texture pass. Its lit colour is baked into the textures.
- glTF has no additive blending: those materials carry `extras.additive`, which the gallery reads.
- Not converted: texture scrolling, effect scripts, menu layouts, sound effect banks, the songs' loop points, and other
  faces and hand poses. Effects that only show while their texture scrolls are left out.

## Development

`sh check.sh` runs formatting, clippy, the tests and cargo deny. The formats are described in `src/formats.rs`,
`src/disc.rs` and `src/sound.rs`.

## License

MIT ([LICENSE](LICENSE)). The gallery includes [three.js](https://threejs.org) (MIT, `viewer/vendor/LICENSE`).
