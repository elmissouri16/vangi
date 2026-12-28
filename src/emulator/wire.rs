//! The few of the emulator's messages (`emulator_controller.proto`) that are used here, in protobuf's wire format.

/// A message being written. A field left at its default is not sent, as protobuf has it.
#[derive(Default)]
pub struct Out(pub Vec<u8>);

impl Out {
    fn raw(&mut self, mut n: u64) { while n >= 128 { self.0.push(n as u8 | 128); n >>= 7; } self.0.push(n as u8); }
    pub fn int(mut self, field: u32, n: i64) -> Self {
        if n != 0 { self.raw(u64::from(field << 3)); self.raw(n as u64); }
        self
    }
    pub fn bytes(mut self, field: u32, b: &[u8]) -> Self {
        self.raw(u64::from(field << 3 | 2));
        self.raw(b.len() as u64);
        self.0.extend_from_slice(b);
        self
    }
    pub fn double(mut self, field: u32, x: f64) -> Self {
        if x != 0.0 { self.raw(u64::from(field << 3 | 1)); self.0.extend(x.to_le_bytes()); }
        self
    }
    pub fn floats(self, field: u32, all: &[f32]) -> Self { self.bytes(field, &all.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<_>>()) }
    pub fn text(self, field: u32, s: &str) -> Self { if s.is_empty() { self } else { self.bytes(field, s.as_bytes()) } }
    pub fn message(self, field: u32, m: Out) -> Self { self.bytes(field, &m.0) }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value<'a> { Int(u64), Bytes(&'a [u8]) }

/// The fields of a message, as far as it can be read.
pub struct In<'a>(pub &'a [u8]);

impl<'a> In<'a> {
    fn raw(&mut self) -> Option<u64> {
        let mut n = 0;
        for shift in (0..64).step_by(7) {
            let (b, rest) = self.0.split_first()?;
            self.0 = rest;
            n |= u64::from(b & 127) << shift;
            if b & 128 == 0 { return Some(n); }
        }
        None
    }
    fn cut(&mut self, n: usize) -> Option<&'a [u8]> { let (a, rest) = self.0.split_at_checked(n)?; self.0 = rest; Some(a) }

    /// The last field with this number, as protobuf has it.
    pub fn find(b: &'a [u8], field: u32) -> Option<Value<'a>> { In(b).filter(|(f, _)| *f == field).last().map(|(_, v)| v) }
    pub fn int(b: &'a [u8], field: u32) -> u64 { match Self::find(b, field) { Some(Value::Int(n)) => n, _ => 0 } }
    pub fn bytes(b: &'a [u8], field: u32) -> &'a [u8] { match Self::find(b, field) { Some(Value::Bytes(b)) => b, _ => &[] } }
    pub fn double(b: &'a [u8], field: u32) -> f64 { Self::bytes(b, field).try_into().map_or(0.0, f64::from_le_bytes) }
}

impl<'a> Iterator for In<'a> {
    type Item = (u32, Value<'a>);
    fn next(&mut self) -> Option<Self::Item> {
        let tag = self.raw()?;
        let v = match tag & 7 {
            0 => Value::Int(self.raw()?),
            1 => { Value::Bytes(self.cut(8)?) }
            2 => { let n = usize::try_from(self.raw()?).ok()?; Value::Bytes(self.cut(n)?) }
            5 => Value::Bytes(self.cut(4)?),
            _ => return None,
        };
        Some((u32::try_from(tag >> 3).ok()?, v))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_go_out_and_come_back() {
        let m = Out::default().int(1, 300).int(2, 0).message(3, Out::default().int(1, 7).text(5, "é")).text(4, "").int(9, -1);
        assert_eq!(m.0[..3], [8, 172, 2]);
        assert_eq!(In(&m.0).count(), 3);
        assert_eq!((In::int(&m.0, 1), In::int(&m.0, 2), In::int(&m.0, 9) as i64), (300, 0, -1));
        let inner = In::bytes(&m.0, 3);
        assert_eq!((In::int(inner, 1), In::bytes(inner, 5)), (7, "é".as_bytes()));
        let place = Out::default().double(2, -48.5).double(3, 0.0).floats(4, &[1.0, 2.0]);
        assert_eq!((In::double(&place.0, 2), In::double(&place.0, 3), In::bytes(&place.0, 4)), (-48.5, 0.0, &[0, 0, 128, 63, 0, 0, 0, 64][..]));
        // Cut short, it says what it had until there.
        assert_eq!(In(&m.0[..5]).collect::<Vec<_>>(), [(1, Value::Int(300))]);
        assert_eq!(In(&[0xff; 12]).next(), None);
    }
}
