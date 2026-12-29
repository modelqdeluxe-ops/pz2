//! What travels between the computers of a game, as bytes.

/// Something that travels. [`Wire::get`] gives `None` for bytes that are
/// not one: whoever sent them may be anybody.
pub trait Wire: Sized {
    fn put(&self, out: &mut Vec<u8>);
    fn get(from: &mut &[u8]) -> Option<Self>;

    fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.put(&mut out);
        out
    }

    fn from_bytes(mut from: &[u8]) -> Option<Self> {
        let it = Self::get(&mut from)?;
        from.is_empty().then_some(it)
    }
}

fn take<'a>(from: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    if from.len() < n {
        return None;
    }
    let (now, rest) = from.split_at(n);
    *from = rest;
    Some(now)
}

macro_rules! numbers {
    ($($t:ty),*) => {$(
        impl Wire for $t {
            fn put(&self, out: &mut Vec<u8>) {
                out.extend_from_slice(&self.to_le_bytes());
            }
            fn get(from: &mut &[u8]) -> Option<Self> {
                Some(<$t>::from_le_bytes(take(from, std::mem::size_of::<$t>())?.try_into().ok()?))
            }
        }
    )*};
}
numbers!(u8, i8, u16, i16, u32, i32, u64, i64, f32, f64);

/// An angle in 16 bits.
pub(super) fn put_angle(a: f32, out: &mut Vec<u8>) {
    let turns = a / std::f32::consts::TAU;
    (((turns - turns.floor()) * 65536.0) as u32 as u16).put(out);
}

pub(super) fn get_angle(from: &mut &[u8]) -> Option<f32> {
    let a = f32::from(u16::get(from)?) / 65536.0 * std::f32::consts::TAU;
    Some(if a > std::f32::consts::PI { a - std::f32::consts::TAU } else { a })
}

impl Wire for bool {
    fn put(&self, out: &mut Vec<u8>) {
        out.push(u8::from(*self));
    }
    fn get(from: &mut &[u8]) -> Option<Self> {
        Some(u8::get(from)? != 0)
    }
}

/// A length, short when it is small.
fn put_len(n: usize, out: &mut Vec<u8>) {
    match u8::try_from(n) {
        Ok(n) if n < 255 => out.push(n),
        _ => {
            out.push(255);
            (n as u32).put(out);
        }
    }
}

fn get_len(from: &mut &[u8]) -> Option<usize> {
    match u8::get(from)? {
        255 => Some(u32::get(from)? as usize),
        n => Some(usize::from(n)),
    }
}

/// Bytes as they are.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bytes(pub Vec<u8>);

impl Wire for Bytes {
    fn put(&self, out: &mut Vec<u8>) {
        put_len(self.0.len(), out);
        out.extend_from_slice(&self.0);
    }
    fn get(from: &mut &[u8]) -> Option<Self> {
        let n = get_len(from)?;
        Some(Bytes(take(from, n)?.to_vec()))
    }
}

impl Bytes {
    /// `data`, small.
    pub fn packed(data: &[u8]) -> Self {
        Bytes(miniz_oxide::deflate::compress_to_vec(data, 3))
    }

    /// What [`Self::packed`] was given, if it is no more than `most` bytes.
    pub fn unpacked(&self, most: usize) -> Option<Vec<u8>> {
        miniz_oxide::inflate::decompress_to_vec_with_limit(&self.0, most).ok()
    }
}

impl Wire for String {
    fn put(&self, out: &mut Vec<u8>) {
        put_len(self.len(), out);
        out.extend_from_slice(self.as_bytes());
    }
    fn get(from: &mut &[u8]) -> Option<Self> {
        let n = get_len(from)?;
        String::from_utf8(take(from, n)?.to_vec()).ok()
    }
}

impl<T: Wire> Wire for Vec<T> {
    fn put(&self, out: &mut Vec<u8>) {
        put_len(self.len(), out);
        self.iter().for_each(|t| t.put(out));
    }
    fn get(from: &mut &[u8]) -> Option<Self> {
        let n = get_len(from)?;
        // Each takes a byte at least: no more are made room for than come.
        let mut all = Vec::with_capacity(n.min(from.len()));
        for _ in 0..n {
            all.push(T::get(from)?);
        }
        Some(all)
    }
}

impl<T: Wire> Wire for Option<T> {
    fn put(&self, out: &mut Vec<u8>) {
        out.push(u8::from(self.is_some()));
        if let Some(t) = self {
            t.put(out);
        }
    }
    fn get(from: &mut &[u8]) -> Option<Self> {
        Some(match u8::get(from)? {
            0 => None,
            _ => Some(T::get(from)?),
        })
    }
}

macro_rules! tuples {
    ($($name:ident $i:tt),*) => {
        impl<$($name: Wire),*> Wire for ($($name,)*) {
            fn put(&self, out: &mut Vec<u8>) {
                $(self.$i.put(out);)*
            }
            fn get(from: &mut &[u8]) -> Option<Self> {
                Some(($($name::get(from)?,)*))
            }
        }
    };
}
tuples!(A 0, B 1);
tuples!(A 0, B 1, C 2);

/// A struct whose fields travel in order.
macro_rules! wire_struct {
    ($(#[$meta:meta])* pub struct $name:ident { $($(#[$fmeta:meta])* pub $field:ident: $t:ty,)* }) => {
        $(#[$meta])*
        pub struct $name { $($(#[$fmeta])* pub $field: $t,)* }
        impl $crate::net::wire::Wire for $name {
            fn put(&self, out: &mut Vec<u8>) {
                $($crate::net::wire::Wire::put(&self.$field, out);)*
            }
            fn get(from: &mut &[u8]) -> Option<Self> {
                Some($name { $($field: $crate::net::wire::Wire::get(from)?,)* })
            }
        }
    };
}

/// An enum of messages: a byte says which.
macro_rules! wire_enum {
    ($(#[$meta:meta])* pub enum $name:ident { $($(#[$vmeta:meta])* $n:literal $variant:ident { $($field:ident: $t:ty),* $(,)? },)* }) => {
        $(#[$meta])*
        pub enum $name { $($(#[$vmeta])* $variant { $($field: $t),* },)* }
        impl $crate::net::wire::Wire for $name {
            fn put(&self, out: &mut Vec<u8>) {
                match self {
                    $($name::$variant { $($field),* } => {
                        out.push($n);
                        $($crate::net::wire::Wire::put($field, out);)*
                    })*
                }
            }
            fn get(from: &mut &[u8]) -> Option<Self> {
                Some(match <u8 as $crate::net::wire::Wire>::get(from)? {
                    $($n => $name::$variant { $($field: $crate::net::wire::Wire::get(from)?),* },)*
                    _ => return None,
                })
            }
        }
    };
}
pub(crate) use {wire_enum, wire_struct};

impl Wire for pz_lua_api::shared_world::Blast {
    fn put(&self, out: &mut Vec<u8>) {
        (self.at, self.item.clone(), (self.lies, self.by)).put(out);
    }
    fn get(from: &mut &[u8]) -> Option<Self> {
        let (at, item, (lies, by)) = Wire::get(from)?;
        Some(Self { at, item, lies, by })
    }
}
