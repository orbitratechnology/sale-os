//! The shop setup file on disk (ADR-044, `docs/setup-file.md`): a ZIP with `setup.json` and the
//! products' photos, `photos/<place>.jpg`. What is in it is `pos_application::shop_setup`.
//!
//! A file comes from anywhere, so reading trusts nothing in it: not the sizes it gives, nor how many
//! things it holds.

use crate::StoreError;
use crate::full_export::Zip;
use pos_application::shop_setup::{At, MOST_PRODUCTS, SetupFile, SetupFileError, ShopSetup};
use std::collections::BTreeMap;
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const SETUP: &str = "setup.json";
/// 50,000 products with their barcodes are about 30 MB.
const MOST_JSON: u64 = 128 * 1024 * 1024;
/// A photo of ours is about 20 KB.
const MOST_PHOTO: u64 = 512 * 1024;
/// All of a file: it is held in memory until the shop is made.
const MOST: u64 = 1024 * 1024 * 1024;

fn io(e: std::io::Error) -> StoreError {
    StoreError::io("setup file", e)
}

/// Writes a setup file under a name of its own, and gives it its name once it is whole.
pub struct Writer {
    /// `None` once it is whole.
    zip: Option<Zip<BufWriter<std::fs::File>>>,
    partial: PathBuf,
    path: PathBuf,
    photos: u32,
}

impl Writer {
    pub fn create(path: &Path, setup: &ShopSetup) -> Result<Self, StoreError> {
        let partial = path.with_extension("zip.partial");
        let file = std::fs::File::create(&partial).map_err(io)?;
        let mut this = Self {
            zip: Some(Zip::new(BufWriter::new(file))),
            partial,
            path: path.to_owned(),
            photos: 0,
        };
        let json = serde_json::to_vec_pretty(setup).map_err(|e| StoreError::io("setup file", e))?;
        this.entry(SETUP, &json)?;
        Ok(this)
    }

    fn entry(&mut self, name: &str, bytes: &[u8]) -> Result<(), StoreError> {
        let Some(zip) = &mut self.zip else {
            return Ok(());
        };
        zip.start(name)?;
        zip.write_all(bytes).map_err(io)?;
        zip.finish_entry()
    }

    /// The photo of the product at `at`.
    pub fn photo(&mut self, at: At, jpeg: &[u8]) -> Result<(), StoreError> {
        self.entry(&photo_name(at), jpeg)?;
        self.photos += 1;
        Ok(())
    }

    /// How many photos are in it.
    pub fn finish(mut self) -> Result<u32, StoreError> {
        if let Some(zip) = self.zip.take() {
            let whole = zip.close().and_then(|mut out| {
                out.flush().map_err(io)?;
                out.get_ref().sync_all().map_err(io)
            });
            let named = whole.and_then(|()| crate::replace_file(&self.partial, &self.path).map_err(io));
            if let Err(e) = named {
                let _ = std::fs::remove_file(&self.partial);
                return Err(e);
            }
        }
        Ok(self.photos)
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        if let Some(zip) = self.zip.take() {
            // Closed first: Windows takes no open file away.
            drop(zip);
            let _ = std::fs::remove_file(&self.partial);
        }
    }
}

fn photo_name(at: At) -> String {
    format!("photos/{at}.jpg")
}

fn damaged(why: &str) -> SetupFileError {
    SetupFileError::Damaged(why.to_owned())
}

/// Reads a setup file. What is in it still has to be checked ([`SetupFile::check`]).
pub fn read(path: &Path) -> Result<SetupFile, SetupFileError> {
    let file = std::fs::File::open(path).map_err(|e| damaged(&e.to_string()))?;
    let whole = file.metadata().map_err(|e| damaged(&e.to_string()))?.len();
    if whole > MOST {
        return Err(SetupFileError::TooLarge);
    }
    read_from(file, whole)
}

/// What the directory at the end of a ZIP says of one file in it.
struct Listed {
    name: String,
    method: u16,
    crc: u32,
    packed: u64,
    size: u64,
    at: u64,
}

struct Bytes<'a>(&'a [u8]);

impl Bytes<'_> {
    fn u16(&self, at: usize) -> Result<u16, SetupFileError> {
        let b = self.0.get(at..at + 2).ok_or_else(|| damaged("cut short"))?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn u32(&self, at: usize) -> Result<u32, SetupFileError> {
        let b = self.0.get(at..at + 4).ok_or_else(|| damaged("cut short"))?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
}

fn read_from<R: Read + Seek>(mut file: R, whole: u64) -> Result<SetupFile, SetupFileError> {
    let listed = directory(&mut file, whole)?;
    let setup = listed
        .iter()
        .find(|l| l.name == SETUP)
        .ok_or(SetupFileError::NotOurs)?;
    let json = entry(&mut file, setup, MOST_JSON)?;
    let setup = ShopSetup::from_json(&json)?;
    drop(json);
    let mut photos = BTreeMap::new();
    let mut held = 0;
    for l in &listed {
        // Anything else in it is none of ours, such as what a Mac adds when it packs it again.
        let Some(at) = l
            .name
            .strip_prefix("photos/")
            .and_then(|n| n.strip_suffix(".jpg"))
            .and_then(|n| n.parse::<At>().ok())
        else {
            continue;
        };
        let jpeg = entry(&mut file, l, MOST_PHOTO)?;
        if !jpeg.starts_with(&[0xff, 0xd8, 0xff]) {
            return Err(damaged("a photo is none"));
        }
        held += jpeg.len() as u64;
        if held > MOST {
            return Err(SetupFileError::TooLarge);
        }
        photos.insert(at, jpeg);
    }
    Ok(SetupFile { setup, photos })
}

/// Reads `n` bytes from `at`.
fn part<R: Read + Seek>(file: &mut R, at: u64, n: u64) -> Result<Vec<u8>, SetupFileError> {
    let cut = |_| damaged("cut short");
    file.seek(SeekFrom::Start(at)).map_err(cut)?;
    let mut out = Vec::new();
    file.take(n).read_to_end(&mut out).map_err(cut)?;
    if out.len() as u64 == n {
        Ok(out)
    } else {
        Err(damaged("cut short"))
    }
}

fn directory<R: Read + Seek>(file: &mut R, whole: u64) -> Result<Vec<Listed>, SetupFileError> {
    /// The end record, and the longest comment after it.
    const TAIL: u64 = 22 + 65_535;
    let start = whole.saturating_sub(TAIL);
    let tail = part(file, start, whole - start)?;
    let end = tail
        .windows(4)
        .rposition(|w| w == b"PK\x05\x06")
        .ok_or(SetupFileError::NotOurs)?;
    let end = Bytes(&tail[end..]);
    let (count, length, at) = (end.u16(10)?, u64::from(end.u32(12)?), u64::from(end.u32(16)?));
    if at + length > whole {
        return Err(damaged("cut short"));
    }
    if usize::from(count) > MOST_PRODUCTS + 100 {
        return Err(SetupFileError::TooLarge);
    }
    let all = part(file, at, length)?;
    let mut rest = all.as_slice();
    let mut out = Vec::new();
    for _ in 0..count {
        if !rest.starts_with(b"PK\x01\x02") {
            return Err(damaged("its directory"));
        }
        let b = Bytes(rest);
        let name = usize::from(b.u16(28)?);
        let length = 46 + name + usize::from(b.u16(30)?) + usize::from(b.u16(32)?);
        let text = rest.get(46..46 + name).ok_or_else(|| damaged("cut short"))?;
        out.push(Listed {
            name: String::from_utf8_lossy(text).into_owned(),
            method: b.u16(10)?,
            crc: b.u32(16)?,
            packed: b.u32(20)?.into(),
            size: b.u32(24)?.into(),
            at: b.u32(42)?.into(),
        });
        rest = rest.get(length..).ok_or_else(|| damaged("cut short"))?;
    }
    Ok(out)
}

fn entry<R: Read + Seek>(file: &mut R, l: &Listed, most: u64) -> Result<Vec<u8>, SetupFileError> {
    if l.size > most || l.packed > most {
        return Err(SetupFileError::TooLarge);
    }
    let head = part(file, l.at, 30)?;
    let head = Bytes(&head);
    let data = l.at + 30 + u64::from(head.u16(26)?) + u64::from(head.u16(28)?);
    let packed = part(file, data, l.packed)?;
    let bytes = match l.method {
        0 => packed,
        8 => {
            let mut out = Vec::new();
            // No more than it says, however much is packed in it.
            flate2::read::DeflateDecoder::new(packed.as_slice())
                .take(l.size + 1)
                .read_to_end(&mut out)
                .map_err(|_| damaged(&l.name))?;
            out
        }
        // Locked, or packed by something else.
        _ => return Err(SetupFileError::NotOurs),
    };
    if bytes.len() as u64 != l.size || crc32fast::hash(&bytes) != l.crc {
        return Err(damaged(&l.name));
    }
    Ok(bytes)
}
