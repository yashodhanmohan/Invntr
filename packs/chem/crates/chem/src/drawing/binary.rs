//! The binary format: a 22-byte header, then tagged objects (tag with the high bit set, a 4-byte
//! id, contents, two zero bytes) holding tagged properties (tag, length, data). Little-endian;
//! coordinates are 1/65536 point.

use super::{BINARY_MAGIC, Kind, MAX_DEPTH, MAX_OBJECTS, Obj, coord};
use crate::ChemError;

/// Eight magic bytes, then 14 reserved (files carry 14, not the 20 the published layout lists).
const HEADER: usize = 22;
const UNIT: f64 = 65536.0;

pub(super) fn read(bytes: &[u8]) -> Result<Obj, ChemError> {
    if !bytes.starts_with(BINARY_MAGIC) || bytes.len() < HEADER {
        return Err(ChemError::Parse("the drawing's header is cut short".into()));
    }
    let mut r = Reader { b: bytes, i: HEADER, count: 0 };
    match r.u16()? {
        DOCUMENT => r.object(DOCUMENT, 0),
        // Older files leave the document's tag and id zero and start its properties after them.
        0 => r.object(DOCUMENT, 0),
        _ => Err(ChemError::Parse("the drawing has no document object".into())),
    }
}

const DOCUMENT: u16 = 0x8000;

struct Reader<'a> {
    b: &'a [u8],
    i: usize,
    count: usize,
}

fn cut() -> ChemError {
    ChemError::Parse("the drawing is cut short".into())
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], ChemError> {
        let end = self.i.checked_add(n).ok_or_else(cut)?;
        let s = self.b.get(self.i..end).ok_or_else(cut)?;
        self.i = end;
        Ok(s)
    }

    fn u16(&mut self) -> Result<u16, ChemError> {
        let s = self.take(2)?;
        Ok(u16::from_le_bytes([s[0], s[1]]))
    }

    fn u32(&mut self) -> Result<u32, ChemError> {
        let s = self.take(4)?;
        Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }

    fn object(&mut self, tag: u16, depth: usize) -> Result<Obj, ChemError> {
        if depth > MAX_DEPTH {
            return Err(ChemError::Parse(format!("the drawing nests objects more than {MAX_DEPTH} deep")));
        }
        self.count += 1;
        if self.count > MAX_OBJECTS {
            return Err(ChemError::Parse(format!("the drawing has more than {MAX_OBJECTS} objects")));
        }
        let id = self.u32()?;
        let mut o = Obj::new(kind(tag), id);
        loop {
            let t = self.u16()?;
            if t == 0 {
                return Ok(o);
            }
            if t & 0x8000 != 0 {
                let child = self.object(t, depth + 1)?;
                o.children.push(child);
                continue;
            }
            let mut len = usize::from(self.u16()?);
            if len == 0xFFFF {
                len = usize::try_from(self.u32()?).map_err(|_| cut())?;
            }
            let data = self.take(len)?;
            property(&mut o, t, data);
        }
    }
}

fn kind(tag: u16) -> Kind {
    match tag {
        DOCUMENT => Kind::Document,
        0x8003 => Kind::Fragment,
        0x8004 => Kind::Node,
        0x8005 => Kind::Bond,
        0x8006 => Kind::Text,
        0x8007 => Kind::Graphic,
        0x8008 => Kind::Curve,
        0x8021 => Kind::Arrow,
        _ => Kind::Other,
    }
}

/// A signed integer of whatever width was written (some versions wrote the wrong width).
fn int(d: &[u8]) -> Option<i64> {
    match *d {
        [a] => Some(i64::from(a as i8)),
        [a, b] => Some(i64::from(i16::from_le_bytes([a, b]))),
        [a, b, c, e] => Some(i64::from(i32::from_le_bytes([a, b, c, e]))),
        _ => None,
    }
}

fn uint(d: &[u8]) -> Option<u32> {
    match *d {
        [a] => Some(u32::from(a)),
        [a, b] => Some(u32::from(u16::from_le_bytes([a, b]))),
        [a, b, c, e] => Some(u32::from_le_bytes([a, b, c, e])),
        _ => None,
    }
}

fn small(d: &[u8]) -> Option<u16> {
    int(d).and_then(|v| u16::try_from(v).ok())
}

fn coords<const N: usize>(d: &[u8]) -> Option<[f64; N]> {
    let mut out = [0.0; N];
    for (k, slot) in out.iter_mut().enumerate() {
        let s = d.get(k * 4..k * 4 + 4)?;
        *slot = coord(f64::from(i32::from_le_bytes([s[0], s[1], s[2], s[3]])) / UNIT)?;
    }
    Some(out)
}

/// A string: a count of 10-byte style runs, the runs, then Latin-1 text.
fn string(d: &[u8]) -> Option<String> {
    let runs = usize::from(u16::from_le_bytes([*d.first()?, *d.get(1)?]));
    let text = d.get(2 + runs.checked_mul(10)?..)?;
    Some(text.iter().map(|b| if *b == b'\r' { '\n' } else { char::from(*b) }).collect())
}

fn property(o: &mut Obj, tag: u16, d: &[u8]) {
    let p = &mut o.p;
    match tag {
        0x0008 => p.name = string(d),
        0x0013 => p.superseded_by = uint(d),
        // Stored y first.
        0x0200 => p.pos = coords::<2>(d).map(|[y, x]| [x, y]),
        // Stored top, left, bottom, right.
        0x0204 => p.bbox = coords::<4>(d).map(|[t, l, b, r]| [l, t, r, b]),
        // 3D points are stored x first (the files disagree with the published order).
        0x0207 => p.head = coords::<3>(d).map(|[x, y, _]| [x, y]),
        0x0208 => p.tail = coords::<3>(d).map(|[x, y, _]| [x, y]),
        0x0400 => p.node_type = small(d),
        0x0402 => p.element = int(d).and_then(|v| u8::try_from(v).ok()),
        0x0420 => p.isotope = small(d),
        0x0421 => {
            p.charge = match d.len() {
                4 => int(d).map(|v| (v >> 24) as i32),
                _ => int(d).and_then(|v| i32::try_from(v).ok()),
            }
        }
        0x042B => p.num_h = small(d),
        0x0437 => p.cip = small(d),
        0x0448 => p.needs_clean = true,
        0x0431 => p.bond_ordering = d.as_chunks::<4>().0.iter().map(|s| u32::from_le_bytes(*s)).collect(),
        0x0600 => p.order = uint(d).and_then(|v| u16::try_from(v).ok()),
        0x0601 => p.display = small(d),
        0x0604 => p.begin = uint(d),
        0x0605 => p.end = uint(d),
        0x0700 if o.kind == Kind::Text => p.text = string(d),
        0x0805 => p.bond_length = int(d).and_then(|v| coord(v as f64 / UNIT)),
        0x0A00 => p.graphic_type = small(d),
        0x0A02 => p.arrow_type = small(d),
        0x0A07 => p.symbol_type = small(d),
        0x0A21 => p.angular_size = int(d).and_then(|v| i32::try_from(v).ok()),
        0x0A2F => p.head_shape = small(d),
        0x0A35 => p.head_style = small(d),
        0x0A36 => p.tail_style = small(d),
        _ => {}
    }
}
