//! The disc's files and the AFS archives in them, read in place through the common crate's disc formats.
//! AFS: "AFS\0", entry count, then (offset, size) pairs; the entries are stored plain and have no names.
use anyhow::{Context, Result, bail, ensure};
use ok_converter_common::disc::{Disc as Image, Iso, Track};
use std::sync::Mutex;

pub fn u32le(d: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(o..o.checked_add(4)?)?.try_into().ok()?))
}
pub fn at(d: &[u8], o: usize) -> Option<usize> {
    u32le(d, o).map(|v| v as usize)
}

pub struct Disc {
    track: Track,
    /// path, first sector, size
    pub files: Vec<(String, u32, u32)>,
    idle: Mutex<Vec<Iso>>, // one for each thread that reads
}
impl Disc {
    pub fn open(image: &Image) -> Result<Self> {
        let track = image.data()?.clone();
        let iso = Iso::open(&track)?;
        Ok(Disc { files: iso.files.clone(), track, idle: Mutex::new(vec![iso]) })
    }

    /// `size` bytes from byte `skip` of the file that starts at sector `lba`.
    pub fn read(&self, lba: u32, skip: u32, size: u32) -> Result<Vec<u8>> {
        let idle = || self.idle.lock().unwrap_or_else(|e| e.into_inner());
        let kept = idle().pop();
        let mut iso = kept.map_or_else(|| Iso::open(&self.track), Ok)?;
        let lead = skip % 2048;
        let mut data = iso.read_file(lba + skip / 2048, lead + size)?;
        idle().push(iso);
        ensure!(data.len() == (lead + size) as usize, "the disc image is cut short");
        data.drain(..lead as usize);
        Ok(data)
    }

    pub fn afs(&self, name: &str) -> Result<Afs<'_>> {
        let &(_, lba, _) = self
            .files
            .iter()
            .find(|f| f.0 == name)
            .with_context(|| format!("no {name} on this disc: is it the European Budokai 3 (SLES-52730)?"))?;
        let head = self.read(lba, 0, 8)?;
        if !head.starts_with(b"AFS\0") {
            bail!("{name} is not an AFS archive");
        }
        let n = u32le(&head, 4).unwrap_or(0).min(1 << 20);
        let table = self.read(lba, 8, n * 8)?;
        let entries = table.as_chunks::<8>().0.iter().filter_map(|e| Some((u32le(e, 0)?, u32le(e, 4)?))).collect();
        Ok(Afs { disc: self, lba, entries })
    }
}

pub struct Afs<'a> {
    disc: &'a Disc,
    lba: u32,
    /// offset, size
    pub entries: Vec<(u32, u32)>,
}
impl Afs<'_> {
    pub fn get(&self, i: usize) -> Result<Vec<u8>> {
        let &(offset, size) = self.entries.get(i).context("AFS index out of range")?;
        self.disc.read(self.lba, offset, size)
    }
}
