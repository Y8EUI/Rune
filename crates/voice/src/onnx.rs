//! Reads the weights out of an ONNX file: only its named float tensors, wherever in the graph they are.
use std::collections::HashMap;
use std::io::{Error, Result};

pub struct Tensors { bytes: Vec<u8>, at: HashMap<String, (Vec<usize>, std::ops::Range<usize>)> }

fn bad() -> Error { Error::new(std::io::ErrorKind::InvalidData, "a damaged model file") }

/// One protobuf message's fields: number, wire type, value (or the range of its bytes).
struct Fields<'a> { b: &'a [u8], i: usize, end: usize }
enum Value { Int(u64), Bytes(std::ops::Range<usize>), Other }
impl Fields<'_> {
    fn varint(&mut self) -> Result<u64> {
        let mut r = 0u64;
        for s in (0..64).step_by(7) {
            if self.i >= self.end { return Err(bad()); }
            let c = self.b[self.i];
            self.i += 1;
            r |= ((c & 127) as u64) << s;
            if c < 128 { return Ok(r); }
        }
        Err(bad())
    }
    fn next(&mut self) -> Result<Option<(u64, Value)>> {
        if self.i >= self.end { return Ok(None); }
        let key = self.varint()?;
        let skip = |me: &mut Self, n: u64| -> Result<std::ops::Range<usize>> {
            let to = usize::try_from(n).ok().and_then(|n| me.i.checked_add(n)).filter(|&t| t <= me.end).ok_or_else(bad)?;
            Ok(std::mem::replace(&mut me.i, to)..to)
        };
        let v = match key & 7 {
            0 => Value::Int(self.varint()?),
            2 => { let n = self.varint()?; Value::Bytes(skip(self, n)?) }
            1 => { skip(self, 8)?; Value::Other }
            5 => { skip(self, 4)?; Value::Other }
            _ => return Err(bad()),
        };
        Ok(Some((key >> 3, v)))
    }
}

impl Tensors {
    pub fn read(path: &std::path::Path) -> Result<Tensors> { Self::parse(std::fs::read(path)?) }

    pub fn parse(bytes: Vec<u8>) -> Result<Tensors> {
        let mut at = HashMap::new();
        let mut model = Fields { b: &bytes, i: 0, end: bytes.len() };
        while let Some((n, v)) = model.next()? {
            if let (7, Value::Bytes(r)) = (n, v) { graph(&bytes, r, &mut at, 0)?; }
        }
        Ok(Tensors { bytes, at })
    }

    /// A tensor's numbers, when it is there with exactly this many.
    pub fn get(&self, name: &str, count: usize) -> Result<Vec<f32>> {
        let (dims, r) = self.at.get(name).ok_or_else(bad)?;
        if r.len() != count * 4 || dims.iter().product::<usize>() != count { return Err(bad()); }
        Ok(self.bytes[r.clone()].chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect())
    }
}

type Found = HashMap<String, (Vec<usize>, std::ops::Range<usize>)>;

fn graph(b: &[u8], r: std::ops::Range<usize>, found: &mut Found, depth: u32) -> Result<()> {
    if depth > 8 { return Err(bad()); }
    let mut f = Fields { b, i: r.start, end: r.end };
    while let Some((n, v)) = f.next()? {
        match (n, v) {
            // A node: its attributes may hold graphs of their own (the branches of an If).
            (1, Value::Bytes(r)) => {
                let mut node = Fields { b, i: r.start, end: r.end };
                while let Some((n, v)) = node.next()? {
                    let (5, Value::Bytes(r)) = (n, v) else { continue };
                    let mut a = Fields { b, i: r.start, end: r.end };
                    while let Some((n, v)) = a.next()? {
                        if let (6, Value::Bytes(r)) = (n, v) { graph(b, r, found, depth + 1)?; }
                    }
                }
            }
            (5, Value::Bytes(r)) => {
                let (mut dims, mut name, mut kind, mut raw) = (vec![], String::new(), 0, 0..0);
                let mut t = Fields { b, i: r.start, end: r.end };
                while let Some((n, v)) = t.next()? {
                    match (n, v) {
                        (1, Value::Int(d)) => dims.push(d as usize),
                        (1, Value::Bytes(r)) => {
                            let mut p = Fields { b, i: r.start, end: r.end };
                            while p.i < p.end { dims.push(p.varint()? as usize); }
                        }
                        (2, Value::Int(k)) => kind = k,
                        (8, Value::Bytes(r)) => name = String::from_utf8_lossy(&b[r]).into_owned(),
                        (9, Value::Bytes(r)) => raw = r,
                        _ => {}
                    }
                }
                // A size out of any reason would only overflow the count above.
                if kind == 1 && dims.iter().try_fold(1usize, |a, &d| a.checked_mul(d)).is_some() { found.insert(name, (dims, raw)); }
            }
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_damaged_model_is_refused_never_a_panic() {
        let whole = std::fs::read(crate::tests::models().join("silero_vad.onnx")).unwrap();
        assert!(Tensors::parse(whole.clone()).unwrap().get("model.adaptive_normalization.filter_", 7).is_ok());
        for cut in [1, 100, 5000, whole.len() / 2, whole.len() - 3] {
            if let Ok(t) = Tensors::parse(whole[..cut].to_vec()) { assert!(t.get("nothing", 7).is_err()); }
        }
        let mut seed = 7u32;
        for _ in 0..40 {
            let mut b = whole.clone();
            for _ in 0..20 { seed = seed.wrapping_mul(1664525).wrapping_add(1013904223); let n = b.len(); b[(seed >> 4) as usize % n.min(60_000)] = seed as u8; }
            let _ = crate::models::Vad::from(b);
        }
    }
}
