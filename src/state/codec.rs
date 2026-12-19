//! Private, bounded little-endian state codec. No host pointers or Rust layouts.
use super::{MAX_STATE_BYTES, StateError};

#[derive(Default)]
pub struct Writer {
    pub(crate) bytes: Vec<u8>,
}
impl Writer {
    pub fn new() -> Self {
        Self { bytes: Vec::new() }
    }
    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }
    pub fn raw(&mut self, bytes: &[u8]) -> Result<(), StateError> {
        if bytes.len() > MAX_STATE_BYTES.saturating_sub(self.bytes.len()) {
            return Err(StateError::Invalid("state exceeds size limit"));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }
}
pub struct Reader<'a> {
    bytes: &'a [u8],
    offset: usize,
    allocation: usize,
}
impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            offset: 0,
            allocation: 0,
        }
    }
    pub fn raw(&mut self, len: usize) -> Result<&'a [u8], StateError> {
        let end = self
            .offset
            .checked_add(len)
            .filter(|end| *end <= self.bytes.len())
            .ok_or(StateError::Invalid("truncated state"))?;
        let bytes = &self.bytes[self.offset..end];
        self.offset = end;
        Ok(bytes)
    }
    pub fn reserve<T>(&mut self, count: usize) -> Result<(), StateError> {
        let bytes = count
            .checked_mul(std::mem::size_of::<T>().max(1))
            .ok_or(StateError::Invalid("state allocation overflow"))?;
        self.allocation = self
            .allocation
            .checked_add(bytes)
            .filter(|bytes| *bytes <= MAX_STATE_BYTES)
            .ok_or(StateError::Invalid("state allocation limit"))?;
        Ok(())
    }
    pub fn finish(self) -> Result<(), StateError> {
        if self.offset == self.bytes.len() {
            Ok(())
        } else {
            Err(StateError::Invalid("trailing state data"))
        }
    }
}
pub trait StateCodec {
    fn encode(&self, out: &mut Writer) -> Result<(), StateError>;
    fn decode(&mut self, input: &mut Reader<'_>) -> Result<(), StateError>;
}
macro_rules! number {
    ($($ty:ty),*) => { $(impl StateCodec for $ty {
        fn encode(&self, out: &mut Writer) -> Result<(), StateError> { out.raw(&self.to_le_bytes()) }
        fn decode(&mut self, input: &mut Reader<'_>) -> Result<(), StateError> { *self = <$ty>::from_le_bytes(input.raw(std::mem::size_of::<$ty>())?.try_into().expect("fixed width")); Ok(()) }
    })* };
}
number!(u8, i8, u16, i16, u32, i32, u64, i64);
impl StateCodec for bool {
    fn encode(&self, out: &mut Writer) -> Result<(), StateError> {
        u8::from(*self).encode(out)
    }
    fn decode(&mut self, input: &mut Reader<'_>) -> Result<(), StateError> {
        let mut v = 0u8;
        v.decode(input)?;
        *self = match v {
            0 => false,
            1 => true,
            _ => return Err(StateError::Invalid("invalid boolean")),
        };
        Ok(())
    }
}
impl StateCodec for usize {
    fn encode(&self, out: &mut Writer) -> Result<(), StateError> {
        u32::try_from(*self)
            .map_err(|_| StateError::Invalid("state length overflow"))?
            .encode(out)
    }
    fn decode(&mut self, input: &mut Reader<'_>) -> Result<(), StateError> {
        let mut value = 0u32;
        value.decode(input)?;
        *self = value as usize;
        Ok(())
    }
}
impl<T: StateCodec, const N: usize> StateCodec for [T; N] {
    fn encode(&self, out: &mut Writer) -> Result<(), StateError> {
        for value in self {
            value.encode(out)?;
        }
        Ok(())
    }
    fn decode(&mut self, input: &mut Reader<'_>) -> Result<(), StateError> {
        for value in self {
            value.decode(input)?;
        }
        Ok(())
    }
}
impl<T: StateCodec + Default> StateCodec for Vec<T> {
    fn encode(&self, out: &mut Writer) -> Result<(), StateError> {
        self.len().encode(out)?;
        for value in self {
            value.encode(out)?;
        }
        Ok(())
    }
    fn decode(&mut self, input: &mut Reader<'_>) -> Result<(), StateError> {
        let mut len = 0usize;
        len.decode(input)?;
        input.reserve::<T>(len)?;
        let mut values = Vec::new();
        values
            .try_reserve_exact(len)
            .map_err(|_| StateError::Invalid("state allocation failed"))?;
        for _ in 0..len {
            let mut value = T::default();
            value.decode(input)?;
            values.push(value);
        }
        *self = values;
        Ok(())
    }
}
impl<T: StateCodec + Default> StateCodec for Option<T> {
    fn encode(&self, out: &mut Writer) -> Result<(), StateError> {
        self.is_some().encode(out)?;
        if let Some(value) = self {
            value.encode(out)?;
        }
        Ok(())
    }
    fn decode(&mut self, input: &mut Reader<'_>) -> Result<(), StateError> {
        let mut present = false;
        present.decode(input)?;
        if present {
            let value = self.get_or_insert_with(T::default);
            value.decode(input)?;
        } else {
            *self = None;
        }
        Ok(())
    }
}
impl<T: StateCodec + ?Sized> StateCodec for Box<T> {
    fn encode(&self, out: &mut Writer) -> Result<(), StateError> {
        (**self).encode(out)
    }
    fn decode(&mut self, input: &mut Reader<'_>) -> Result<(), StateError> {
        (**self).decode(input)
    }
}
impl StateCodec for [u8] {
    fn encode(&self, out: &mut Writer) -> Result<(), StateError> {
        self.len().encode(out)?;
        out.raw(self)
    }
    fn decode(&mut self, input: &mut Reader<'_>) -> Result<(), StateError> {
        let mut len = 0usize;
        len.decode(input)?;
        if len != self.len() {
            return Err(StateError::Invalid("state buffer size mismatch"));
        }
        self.copy_from_slice(input.raw(len)?);
        Ok(())
    }
}
impl<A: StateCodec, B: StateCodec> StateCodec for (A, B) {
    fn encode(&self, out: &mut Writer) -> Result<(), StateError> {
        self.0.encode(out)?;
        self.1.encode(out)
    }
    fn decode(&mut self, input: &mut Reader<'_>) -> Result<(), StateError> {
        self.0.decode(input)?;
        self.1.decode(input)
    }
}
impl<T: StateCodec + Default> StateCodec for std::collections::VecDeque<T> {
    fn encode(&self, out: &mut Writer) -> Result<(), StateError> {
        self.len().encode(out)?;
        for value in self {
            value.encode(out)?;
        }
        Ok(())
    }
    fn decode(&mut self, input: &mut Reader<'_>) -> Result<(), StateError> {
        let mut values = Vec::<T>::new();
        values.decode(input)?;
        *self = values.into();
        Ok(())
    }
}
macro_rules! state_fields {
    ($ty:ty { $($field:ident),* $(,)? } $(skip { $($skip:ident),* $(,)? })?) => { impl $crate::state::codec::StateCodec for $ty {
        fn encode(&self,out:&mut $crate::state::codec::Writer)->Result<(),$crate::state::StateError>{
            // Exhaustive destructuring makes future hardware fields a compile
            // error until their state policy is explicitly decided.
            let Self { $($field: _,)* $($($skip: _,)*)? } = self;
            $(self.$field.encode(out)?;)* Ok(()) }
        fn decode(&mut self,input:&mut $crate::state::codec::Reader<'_>)->Result<(),$crate::state::StateError>{ $(self.$field.decode(input)?;)* self.validate_state() }
    } };
}
pub(crate) use state_fields;
macro_rules! state_enum {
    ($ty:ty { $($variant:ident = $tag:literal),* $(,)? }) => {impl $crate::state::codec::StateCodec for $ty {
        fn encode(&self,out:&mut $crate::state::codec::Writer)->Result<(),$crate::state::StateError>{let value:u8=match self {$(Self::$variant=>$tag,)*};value.encode(out)}
        fn decode(&mut self,input:&mut $crate::state::codec::Reader<'_>)->Result<(),$crate::state::StateError>{let mut value=0u8;value.decode(input)?;*self=match value {$($tag=>Self::$variant,)*_=>return Err($crate::state::StateError::Invalid("unknown state enum tag"))};Ok(())}
    }};
}
pub(crate) use state_enum;
impl StateCodec for String {
    fn encode(&self, out: &mut Writer) -> Result<(), StateError> {
        self.len().encode(out)?;
        out.raw(self.as_bytes())
    }
    fn decode(&mut self, input: &mut Reader<'_>) -> Result<(), StateError> {
        let mut len = 0usize;
        len.decode(input)?;
        if len > 32768 {
            return Err(StateError::Invalid("state string limit"));
        }
        input.reserve::<u8>(len)?;
        *self = std::str::from_utf8(input.raw(len)?)
            .map_err(|_| StateError::Invalid("invalid state UTF-8"))?
            .to_owned();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn forged_lengths_and_boolean_tags_fail_before_unbounded_allocation() {
        for count in [u32::MAX, (MAX_STATE_BYTES as u32) + 1] {
            let bytes = count.to_le_bytes();
            let mut input = Reader::new(&bytes);
            let mut values = Vec::<u64>::new();
            assert!(values.decode(&mut input).is_err());
            assert!(values.is_empty());
        }
        let bytes = 32769u32.to_le_bytes();
        assert!(String::new().decode(&mut Reader::new(&bytes)).is_err());
        assert!(false.decode(&mut Reader::new(&[2])).is_err());
        let mut input = Reader::new(&[1, 2]);
        let mut value = 0u8;
        value.decode(&mut input).unwrap();
        assert!(input.finish().is_err());
    }
}
