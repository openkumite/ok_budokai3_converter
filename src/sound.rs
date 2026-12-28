//! The disc's sound as PCM: CRI ADX (music and voices) and Sony's sound banks (effects).
use crate::disc::at;
use anyhow::{Context, Result, ensure};

fn be16(d: &[u8], o: usize) -> Option<i32> {
    Some(i32::from(u16::from_be_bytes(d.get(o..o + 2)?.try_into().ok()?)))
}
fn nibble(b: u8, high: bool) -> i32 {
    i32::from(if high { b as i8 >> 4 } else { (b << 4) as i8 >> 4 })
}
fn clip(v: i32) -> i32 {
    v.clamp(-32768, 32767)
}

/// Channels, sample rate and interleaved samples of an ADX file.
pub fn adx(d: &[u8]) -> Result<(usize, u32, Vec<i16>)> {
    let head =
        || Some((be16(d, 2)? as usize + 4, usize::from(*d.get(7)?), be16(d, 8)? << 16 | be16(d, 10)?, be16(d, 16)?));
    let (start, channels, rate, cutoff) = head().context("ADX header")?;
    ensure!(d.starts_with(&[0x80, 0]) && d[4..7] == [3, 18, 4] && (1..=2).contains(&channels) && rate > 0, "not ADX");
    let count = (be16(d, 12).unwrap_or(0) as usize) << 16 | be16(d, 14).unwrap_or(0) as usize;
    let a = 2f64.sqrt() - (std::f64::consts::TAU * f64::from(cutoff) / f64::from(rate)).cos();
    let b = 2f64.sqrt() - 1.;
    let c = (a - ((a + b) * (a - b)).sqrt()) / b;
    let (k1, k2) = ((c * 8192.).round() as i32, (-c * c * 4096.).round() as i32);
    let mut last = [[0; 2]; 2];
    let mut out = vec![];
    for frame in d.get(start..).unwrap_or_default().chunks_exact(18 * channels).take(count.div_ceil(32)) {
        let mut block = [[0i16; 32]; 2];
        for (ch, part) in frame.as_chunks::<18>().0.iter().enumerate() {
            let scale = be16(part, 0).unwrap_or(0);
            for (i, s) in block[ch].iter_mut().enumerate() {
                let [one, two] = last[ch];
                let v = clip(nibble(part[2 + i / 2], i % 2 == 0) * scale + ((k1 * one + k2 * two) >> 12));
                last[ch] = [v, one];
                *s = v as i16;
            }
        }
        out.extend((0..32).flat_map(|i| block[..channels].iter().map(move |b| b[i])));
    }
    out.truncate(count * channels);
    Ok((channels, rate as u32, out))
}

/// Sample rate and mono samples of each sound in a bank: its IECS head, and the ADPCM body stored beside it.
pub fn bank(head: &[u8], body: &[u8]) -> Result<Vec<(u32, Vec<i16>)>> {
    let read = || -> Option<Vec<_>> {
        let h = head.windows(8).position(|w| w == b"IECSdaeH")?;
        let list = at(head, h + 32)?;
        (0..=at(head, list + 12)?.min(head.len() / 8))
            .map(|i| {
                let v = list + at(head, list + 16 + i * 4)?;
                let rate = u32::from(u16::from_le_bytes(head.get(v + 4..v + 6)?.try_into().ok()?));
                Some((rate, vag(body.get(at(head, v)?..)?)))
            })
            .collect()
    };
    read().context("not a sound bank")
}

fn vag(d: &[u8]) -> Vec<i16> {
    const K: [(i32, i32); 5] = [(0, 0), (60, 0), (115, -52), (98, -55), (122, -60)];
    let (mut out, mut one, mut two) = (vec![], 0, 0);
    for block in d.as_chunks::<16>().0 {
        let ((a, b), shift) = (K[usize::from(block[0] >> 4).min(4)], (block[0] & 15).min(12));
        for i in 0..28 {
            let v = clip(((nibble(block[2 + i / 2], i % 2 == 1) << 12) >> shift) + ((a * one + b * two + 32) >> 6));
            (one, two) = (v, one);
            out.push(v as i16);
        }
        if block[1] & 1 != 0 {
            break;
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn adx_and_banks_decode_or_say_no() {
        // One block with no cutoff's prediction to speak of: the first sample is nibble times scale.
        let mut d = vec![0x80, 0, 0, 16, 3, 18, 4, 1, 0, 0, 0x56, 0x22, 0, 0, 0, 32, 1, 0xf4, 4, 0];
        d.extend([0, 100, 0x70]);
        d.resize(20 + 18, 0);
        let (channels, rate, pcm) = adx(&d).unwrap();
        assert_eq!((channels, rate, pcm.len(), pcm[0]), (1, 22050, 32, 700));
        assert!(pcm[1] > 600 && pcm[31] < pcm[1], "it dies away");
        assert_eq!(vag(&[0, 1, 0x21, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])[..3], [4096, 8192, 0]);
        assert!(adx(&d[..9]).is_err() && adx(&[0; 40]).is_err() && bank(b"IECSsreV", &[]).is_err());
    }
}
