//! Name hashing. Facts store the hash and position of a name, never a copy.
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};

const A: u64 = 0x9E37_79B9_7F4A_7C15;
const B: u64 = 0xD6E8_FEB8_6659_FD93;

fn mix(value: u64) -> u64 {
    let product = u128::from(value ^ A) * u128::from(B);
    (product as u64) ^ ((product >> 64) as u64)
}

pub fn hash(bytes: &[u8]) -> u64 {
    let mut state = (bytes.len() as u64).wrapping_mul(B);
    let (words, rest) = bytes.as_chunks::<8>();
    for word in words {
        state = mix(state ^ u64::from_le_bytes(*word));
    }
    let mut last = [0; 8];
    last[..rest.len()].copy_from_slice(rest);
    mix(state ^ u64::from_le_bytes(last))
}

/// Keys are already hashes, so the table uses them unchanged.
#[derive(Default)]
pub struct Identity(u64);

impl Hasher for Identity {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, _: &[u8]) {
        unreachable!("only u64 keys")
    }
    fn write_u64(&mut self, value: u64) {
        self.0 = value;
    }
}

pub type HashedMap<V> = HashMap<u64, V, BuildHasherDefault<Identity>>;

/// The same for the first half of hashes.
#[derive(Default)]
pub struct Short(u64);

impl Hasher for Short {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, _: &[u8]) {
        unreachable!("only u32 keys")
    }
    fn write_u32(&mut self, value: u32) {
        // The table takes its groups from the upper bits.
        self.0 = u64::from(value) << 32 | u64::from(value);
    }
}

pub type ShortSet = HashSet<u32, BuildHasherDefault<Short>>;
