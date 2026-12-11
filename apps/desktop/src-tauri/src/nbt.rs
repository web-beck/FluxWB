//! Minecraft's NBT format, for `level.dat` (gzipped) and `servers.dat` (plain). Compounds keep
//! their order and unknown tags, so a file read and written back changes only what was edited.

use std::io::{Read, Write};

use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;

use crate::error::{AppError, AppResult};

/// Most a gzipped NBT file may unpack to; level.dat and servers.dat are a few KB.
const MAX_BYTES: u64 = 16 * 1024 * 1024;
/// Most tags one file may hold, so a small file can't expand into a huge tree in memory.
const MAX_TAGS: usize = 1_000_000;
// Vanilla allows 512, but real level.dat and servers.dat are a few levels deep; this keeps
// recursion well inside a small thread stack.
const MAX_DEPTH: usize = 128;

#[derive(Debug, Clone, PartialEq)]
pub enum Tag {
    Byte(i8),
    Short(i16),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    ByteArray(Vec<i8>),
    String(String),
    /// The element type id, then the elements.
    List(u8, Vec<Tag>),
    Compound(Vec<(String, Tag)>),
    IntArray(Vec<i32>),
    LongArray(Vec<i64>),
}

impl Tag {
    fn id(&self) -> u8 {
        match self {
            Tag::Byte(_) => 1,
            Tag::Short(_) => 2,
            Tag::Int(_) => 3,
            Tag::Long(_) => 4,
            Tag::Float(_) => 5,
            Tag::Double(_) => 6,
            Tag::ByteArray(_) => 7,
            Tag::String(_) => 8,
            Tag::List(..) => 9,
            Tag::Compound(_) => 10,
            Tag::IntArray(_) => 11,
            Tag::LongArray(_) => 12,
        }
    }

    pub fn get(&self, key: &str) -> Option<&Tag> {
        match self {
            Tag::Compound(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// Follows compound keys, e.g. `["Data", "Version", "Name"]`.
    pub fn at(&self, path: &[&str]) -> Option<&Tag> {
        path.iter().try_fold(self, |t, k| t.get(k))
    }

    /// Sets or adds a compound entry.
    pub fn set(&mut self, key: &str, value: Tag) {
        if let Tag::Compound(entries) = self {
            match entries.iter_mut().find(|(k, _)| k == key) {
                Some(e) => e.1 = value,
                None => entries.push((key.to_string(), value)),
            }
        }
    }

    pub fn get_mut(&mut self, key: &str) -> Option<&mut Tag> {
        match self {
            Tag::Compound(entries) => entries.iter_mut().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Tag::String(s) => Some(s),
            _ => None,
        }
    }

    /// Any whole-number tag.
    pub fn as_i64(&self) -> Option<i64> {
        match *self {
            Tag::Byte(v) => Some(v.into()),
            Tag::Short(v) => Some(v.into()),
            Tag::Int(v) => Some(v.into()),
            Tag::Long(v) => Some(v),
            _ => None,
        }
    }

    pub fn as_list(&self) -> Option<&[Tag]> {
        match self {
            Tag::List(_, items) => Some(items),
            _ => None,
        }
    }
}

fn bad() -> AppError {
    AppError::Invalid("That NBT file is damaged".into())
}

struct Reader<'a> {
    buf: &'a [u8],
    tags: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> AppResult<&[u8]> {
        if n > self.buf.len() {
            return Err(bad());
        }
        let (head, rest) = self.buf.split_at(n);
        self.buf = rest;
        Ok(head)
    }
    fn u8(&mut self) -> AppResult<u8> {
        Ok(self.take(1)?[0])
    }
    fn arr<const N: usize>(&mut self) -> AppResult<[u8; N]> {
        Ok(self.take(N)?.try_into().expect("length checked"))
    }
    /// A length, refused when the rest of the file can't hold that many items of `size` bytes.
    fn len(&mut self, size: usize) -> AppResult<usize> {
        let n = i32::from_be_bytes(self.arr()?);
        let n = usize::try_from(n).map_err(|_| bad())?;
        if n.saturating_mul(size) > self.buf.len() {
            return Err(bad());
        }
        Ok(n)
    }
    fn string(&mut self) -> AppResult<String> {
        let n = u16::from_be_bytes(self.arr()?) as usize;
        Ok(decode_mutf8(self.take(n)?))
    }

    fn payload(&mut self, id: u8, depth: usize) -> AppResult<Tag> {
        self.tags += 1;
        if depth > MAX_DEPTH || self.tags > MAX_TAGS {
            return Err(bad());
        }
        Ok(match id {
            1 => Tag::Byte(self.u8()? as i8),
            2 => Tag::Short(i16::from_be_bytes(self.arr()?)),
            3 => Tag::Int(i32::from_be_bytes(self.arr()?)),
            4 => Tag::Long(i64::from_be_bytes(self.arr()?)),
            5 => Tag::Float(f32::from_be_bytes(self.arr()?)),
            6 => Tag::Double(f64::from_be_bytes(self.arr()?)),
            7 => {
                let n = self.len(1)?;
                Tag::ByteArray(self.take(n)?.iter().map(|&b| b as i8).collect())
            }
            8 => Tag::String(self.string()?),
            9 => {
                let elem = self.u8()?;
                let n = self.len(if elem == 0 { 0 } else { 1 })?;
                let items = (0..n).map(|_| self.payload(elem, depth + 1)).collect::<AppResult<_>>()?;
                Tag::List(elem, items)
            }
            10 => {
                let mut entries = Vec::new();
                loop {
                    let t = self.u8()?;
                    if t == 0 {
                        break;
                    }
                    let name = self.string()?;
                    entries.push((name, self.payload(t, depth + 1)?));
                }
                Tag::Compound(entries)
            }
            11 => {
                let n = self.len(4)?;
                Tag::IntArray((0..n).map(|_| Ok(i32::from_be_bytes(self.arr()?))).collect::<AppResult<_>>()?)
            }
            12 => {
                let n = self.len(8)?;
                Tag::LongArray((0..n).map(|_| Ok(i64::from_be_bytes(self.arr()?))).collect::<AppResult<_>>()?)
            }
            _ => return Err(bad()),
        })
    }
}

/// Reads an NBT file, gzipped or not. Returns the root compound.
pub fn read(bytes: &[u8]) -> AppResult<Tag> {
    let plain;
    let bytes = if bytes.starts_with(&[0x1f, 0x8b]) {
        let mut out = Vec::new();
        GzDecoder::new(bytes).take(MAX_BYTES).read_to_end(&mut out).map_err(|_| bad())?;
        plain = out;
        &plain[..]
    } else {
        bytes
    };
    let mut r = Reader { buf: bytes, tags: 0 };
    if r.u8()? != 10 {
        return Err(bad());
    }
    r.string()?; // the root's name, always empty in practice
    r.payload(10, 0)
}

fn write_payload(out: &mut Vec<u8>, tag: &Tag) {
    match tag {
        Tag::Byte(v) => out.push(*v as u8),
        Tag::Short(v) => out.extend(v.to_be_bytes()),
        Tag::Int(v) => out.extend(v.to_be_bytes()),
        Tag::Long(v) => out.extend(v.to_be_bytes()),
        Tag::Float(v) => out.extend(v.to_be_bytes()),
        Tag::Double(v) => out.extend(v.to_be_bytes()),
        Tag::ByteArray(v) => {
            out.extend((v.len() as i32).to_be_bytes());
            out.extend(v.iter().map(|&b| b as u8));
        }
        Tag::String(s) => write_string(out, s),
        Tag::List(elem, items) => {
            out.push(if items.is_empty() { *elem } else { items[0].id() });
            out.extend((items.len() as i32).to_be_bytes());
            items.iter().for_each(|t| write_payload(out, t));
        }
        Tag::Compound(entries) => {
            for (k, v) in entries {
                out.push(v.id());
                write_string(out, k);
                write_payload(out, v);
            }
            out.push(0);
        }
        Tag::IntArray(v) => {
            out.extend((v.len() as i32).to_be_bytes());
            v.iter().for_each(|x| out.extend(x.to_be_bytes()));
        }
        Tag::LongArray(v) => {
            out.extend((v.len() as i32).to_be_bytes());
            v.iter().for_each(|x| out.extend(x.to_be_bytes()));
        }
    }
}

fn write_string(out: &mut Vec<u8>, s: &str) {
    let mut bytes = encode_mutf8(s);
    bytes.truncate(u16::MAX as usize);
    out.extend((bytes.len() as u16).to_be_bytes());
    out.extend(bytes);
}

/// Writes a root compound as an uncompressed NBT file.
pub fn write(root: &Tag) -> Vec<u8> {
    let mut out = vec![10, 0, 0];
    write_payload(&mut out, root);
    out
}

pub fn write_gzip(root: &Tag) -> AppResult<Vec<u8>> {
    let mut enc = GzEncoder::new(Vec::new(), Compression::default());
    enc.write_all(&write(root))?;
    Ok(enc.finish()?)
}

/// Java's "modified UTF-8": UTF-16 units, each as 1–3 bytes, and NUL as two bytes.
fn encode_mutf8(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    for u in s.encode_utf16() {
        match u {
            1..=0x7f => out.push(u as u8),
            0 | 0x80..=0x7ff => out.extend([0xc0 | (u >> 6) as u8, 0x80 | (u & 0x3f) as u8]),
            _ => {
                out.extend([0xe0 | (u >> 12) as u8, 0x80 | ((u >> 6) & 0x3f) as u8, 0x80 | (u & 0x3f) as u8])
            }
        }
    }
    out
}

fn decode_mutf8(b: &[u8]) -> String {
    let mut units = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let c = b[i] as u16;
        let (unit, n) = if c < 0x80 {
            (c, 1)
        } else if c & 0xe0 == 0xc0 && i + 1 < b.len() {
            (((c & 0x1f) << 6) | (b[i + 1] as u16 & 0x3f), 2)
        } else if c & 0xf0 == 0xe0 && i + 2 < b.len() {
            (((c & 0x0f) << 12) | ((b[i + 1] as u16 & 0x3f) << 6) | (b[i + 2] as u16 & 0x3f), 3)
        } else {
            (0xfffd, 1)
        };
        units.push(unit);
        i += n;
    }
    String::from_utf16_lossy(&units)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_every_tag_and_keeps_order() {
        let root = Tag::Compound(vec![
            ("b".into(), Tag::Byte(-1)),
            ("s".into(), Tag::Short(300)),
            ("i".into(), Tag::Int(-5)),
            ("l".into(), Tag::Long(1_700_000_000_000)),
            ("f".into(), Tag::Float(1.5)),
            ("d".into(), Tag::Double(-2.25)),
            ("ba".into(), Tag::ByteArray(vec![1, -2])),
            ("str".into(), Tag::String("Hé 😀\0".into())),
            ("list".into(), Tag::List(8, vec![Tag::String("a".into()), Tag::String("b".into())])),
            ("empty".into(), Tag::List(0, vec![])),
            ("c".into(), Tag::Compound(vec![("x".into(), Tag::Int(1))])),
            ("ia".into(), Tag::IntArray(vec![1, 2, 3])),
            ("la".into(), Tag::LongArray(vec![-1])),
        ]);
        let bytes = write(&root);
        assert_eq!(read(&bytes).unwrap(), root);
        assert_eq!(read(&write_gzip(&root).unwrap()).unwrap(), root);
        assert_eq!(root.at(&["c", "x"]).and_then(Tag::as_i64), Some(1));
    }

    #[test]
    fn strings_use_java_modified_utf8() {
        // The emoji is a surrogate pair, three bytes each; NUL is C0 80.
        assert_eq!(encode_mutf8("😀"), [0xed, 0xa0, 0xbd, 0xed, 0xb8, 0x80]);
        assert_eq!(encode_mutf8("\0"), [0xc0, 0x80]);
        assert_eq!(decode_mutf8(&[0xed, 0xa0, 0xbd, 0xed, 0xb8, 0x80]), "😀");
    }

    #[test]
    fn damaged_files_are_refused_without_huge_allocations() {
        assert!(read(b"").is_err());
        assert!(
            read(&[10, 0, 0, 7, 0, 1, b'a', 0x7f, 0xff, 0xff, 0xff]).is_err(),
            "byte array longer than the file"
        );
        assert!(
            read(&[10, 0, 0, 9, 0, 1, b'a', 3, 0x7f, 0xff, 0xff, 0xff]).is_err(),
            "list longer than the file"
        );
        assert!(read(&[10, 0, 0, 99, 0, 0]).is_err(), "unknown tag");
        let mut deep = vec![10, 0, 0];
        for _ in 0..200 {
            deep.extend([10, 0, 0]);
        }
        assert!(read(&deep).is_err(), "too deep");
        // A list of 2M bytes is 2 MB on disk but 2M tags in memory.
        let mut wide = vec![10, 0, 0, 9, 0, 1, b'a', 1];
        wide.extend(2_000_000i32.to_be_bytes());
        wide.extend(vec![0u8; 2_000_000]);
        wide.push(0);
        assert!(read(&wide).is_err(), "too many tags");
    }
}
