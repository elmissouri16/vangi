//! Reading out of a ZIP file, as far as apps in several files need it: what is in it, and one entry at a time without
//! unpacking the rest or holding it in memory.

use std::fs::File;
use std::io::{self, Read};
use std::os::unix::fs::FileExt;
use std::path::Path;

use flate2::read::DeflateDecoder;

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    /// Unpacked.
    pub size: u64,
    packed: u64,
    at: u64,
    deflated: bool,
}

pub struct Archive { file: File, pub entries: Vec<Entry> }

/// The list at the end is read whole; no app has one like this.
const LIST: u64 = 64 << 20;

fn bad(why: &str) -> io::Error { io::Error::new(io::ErrorKind::InvalidData, why) }
fn two(b: &[u8], at: usize) -> usize { b.get(at..at + 2).map_or(0, |b| usize::from(u16::from_le_bytes([b[0], b[1]]))) }
fn four(b: &[u8], at: usize) -> u64 { b.get(at..at + 4).map_or(0, |b| u64::from(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))) }

impl Archive {
    /// `None`: it is not a ZIP file.
    pub fn open(path: &Path) -> io::Result<Option<Archive>> {
        let file = File::open(path)?;
        let len = file.metadata()?.len();
        // The last record is 22 bytes, and a comment of up to 64 KB may follow it.
        let mut end = vec![0; len.min(22 + 0xffff) as usize];
        let from = len - end.len() as u64;
        file.read_exact_at(&mut end, from)?;
        let Some(at) = end.windows(4).rposition(|w| w == b"PK\x05\x06").filter(|at| at + 22 <= end.len()) else { return Ok(None) };
        let (size, start) = (four(&end, at + 12), four(&end, at + 16));
        if start == 0xffff_ffff || two(&end, at + 10) == 0xffff { return Err(bad("it is larger than this app can read (4 GB)")); }
        if size > LIST || start + size > from + at as u64 { return Err(bad("it is damaged")); }
        let mut list = vec![0; size as usize];
        file.read_exact_at(&mut list, start)?;
        let (mut entries, mut b) = (vec![], &list[..]);
        while b.starts_with(b"PK\x01\x02") {
            let name = b.get(46..46 + two(b, 28)).ok_or_else(|| bad("it is damaged"))?;
            let (packed, size, method) = (four(b, 20), four(b, 24), two(b, 10));
            if two(b, 8) & 1 != 0 { return Err(bad("it is locked with a password")); }
            if packed == 0xffff_ffff || size == 0xffff_ffff { return Err(bad("it is larger than this app can read (4 GB)")); }
            let name = String::from_utf8_lossy(name).into_owned();
            // Others are not used for apps. One that is asked for would then be missing.
            if matches!(method, 0 | 8) && !name.ends_with('/') { entries.push(Entry { name, size, packed, at: four(b, 42), deflated: method == 8 }); }
            b = b.get(46 + two(b, 28) + two(b, 30) + two(b, 32)..).unwrap_or_default();
        }
        Ok(Some(Archive { file, entries }))
    }

    pub fn find(&self, name: &str) -> Option<&Entry> { self.entries.iter().find(|e| e.name == name) }

    pub fn read(&self, e: &Entry) -> io::Result<Box<dyn Read + '_>> {
        let mut head = [0; 30];
        self.file.read_exact_at(&mut head, e.at)?;
        if !head.starts_with(b"PK\x03\x04") { return Err(bad("it is damaged")); }
        let part = Part { file: &self.file, at: e.at + 30 + (two(&head, 26) + two(&head, 28)) as u64, left: e.packed };
        Ok(if e.deflated { Box::new(Whole { from: DeflateDecoder::new(part), left: e.size }) } else { Box::new(Whole { from: part, left: e.size }) })
    }
}

/// So much of what is read, and an error when it ends before that: whoever was told the size would wait for the rest.
struct Whole<R> { from: R, left: u64 }

impl<R: Read> Read for Whole<R> {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        let want = b.len().min(usize::try_from(self.left).unwrap_or(usize::MAX));
        if want == 0 { return Ok(0); }
        let n = self.from.read(&mut b[..want])?;
        if n == 0 { return Err(bad("it is damaged")); }
        self.left -= n as u64;
        Ok(n)
    }
}

/// A stretch of a file, for which the file's own place does not matter.
struct Part<'a> { file: &'a File, at: u64, left: u64 }

impl Read for Part<'_> {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        let want = b.len().min(usize::try_from(self.left).unwrap_or(usize::MAX));
        let n = self.file.read_at(&mut b[..want], self.at)?;
        (self.at, self.left) = (self.at + n as u64, self.left - n as u64);
        Ok(n)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A ZIP file of these entries, every other one packed.
    pub fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let (mut out, mut list) = (vec![], vec![]);
        for (n, (name, data)) in entries.iter().enumerate() {
            let packed = if n % 2 == 0 { data.to_vec() } else {
                let mut b = vec![];
                flate2::read::DeflateEncoder::new(*data, flate2::Compression::fast()).read_to_end(&mut b).unwrap();
                b
            };
            let at = out.len() as u32;
            let mut both = vec![20, 0, 0, 0, if n % 2 == 0 { 0 } else { 8 }, 0, 0, 0, 0, 0, 0, 0, 0, 0]; // version to CRC, which nobody here reads
            for x in [packed.len() as u32, data.len() as u32] { both.extend(x.to_le_bytes()); }
            both.extend((name.len() as u16).to_le_bytes());
            out.extend([&b"PK\x03\x04"[..], &both, &3u16.to_le_bytes(), name.as_bytes(), b"xyz", &packed].concat());
            list.extend([&b"PK\x01\x02\x14\0"[..], &both, &[0; 12], &at.to_le_bytes(), name.as_bytes()].concat());
        }
        let (at, n) = (out.len() as u32, entries.len() as u16);
        out.extend_from_slice(&list);
        out.extend([&b"PK\x05\x06\0\0\0\0"[..], &n.to_le_bytes(), &n.to_le_bytes(), &(list.len() as u32).to_le_bytes(), &at.to_le_bytes(), &2u16.to_le_bytes(), b"hi"].concat());
        out
    }

    /// The same file, whose list says that this entry is packed into half of what it is.
    pub fn cut(mut zip: Vec<u8>, entry: usize) -> Vec<u8> {
        let at = zip.windows(4).enumerate().filter(|(_, w)| w == b"PK\x01\x02").nth(entry).unwrap().0 + 20;
        let half = u32::try_from(four(&zip, at) / 2).unwrap();
        zip[at..at + 4].copy_from_slice(&half.to_le_bytes());
        zip
    }

    #[test]
    fn an_entry_that_ends_early_is_damaged() {
        let file = crate::tests::scratch("zip-cut").join("a.apks");
        let long: Vec<u8> = (0..50_000u32).flat_map(|i| i.wrapping_mul(2_654_435_761).to_le_bytes()).collect();
        for (n, name) in ["stored.apk", "packed.apk"].iter().enumerate() {
            std::fs::write(&file, cut(zip(&[("stored.apk", &long), ("packed.apk", &long)]), n)).unwrap();
            let a = Archive::open(&file).unwrap().unwrap();
            assert!(a.read(a.find(name).unwrap()).unwrap().read_to_end(&mut vec![]).is_err(), "{name}");
        }
    }

    #[test]
    fn entries_come_out_as_they_went_in() {
        let file = crate::tests::scratch("zip").join("a.apks");
        let long = b"split ".repeat(50_000);
        std::fs::write(&file, zip(&[("base.apk", b"stored"), ("splits/b.apk", &long), ("c/", b""), ("empty", b"")])).unwrap();
        let a = Archive::open(&file).unwrap().unwrap();
        assert_eq!(a.entries.iter().map(|e| (&*e.name, e.size)).collect::<Vec<_>>(), [("base.apk", 6), ("splits/b.apk", 300_000), ("empty", 0)]);
        for (name, want) in [("splits/b.apk", &long[..]), ("base.apk", b"stored"), ("empty", b"")] {
            let mut got = vec![];
            a.read(a.find(name).unwrap()).unwrap().read_to_end(&mut got).unwrap();
            assert!(got == want, "{name}");
        }
        // Not one, or not all of one.
        let whole = std::fs::read(&file).unwrap();
        std::fs::write(&file, "hello").unwrap();
        assert!(Archive::open(&file).unwrap().is_none());
        std::fs::write(&file, "").unwrap();
        assert!(Archive::open(&file).unwrap().is_none());
        std::fs::write(&file, &whole[100..]).unwrap();
        assert!(Archive::open(&file).is_err());
    }
}
