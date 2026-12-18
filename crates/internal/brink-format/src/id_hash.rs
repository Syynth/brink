//! The hash every [`DefinitionId`] is minted from.
//!
//! A `DefinitionId`'s low 56 bits are this hash of the definition's
//! qualified name or path. Those ids are the linker's address keys and the
//! keys a [`SaveState`](crate::SaveState) stores visit and turn counts
//! under, so **the hash is part of the `.inkb` and save contract**:
//! changing a single output re-keys every definition and orphans every
//! existing save. It must never change.
//!
//! The algorithm is SipHash-1-3 with an all-zero key, fed an explicit byte
//! encoding:
//!
//! | write          | bytes fed                       |
//! |----------------|---------------------------------|
//! | [`write_tag`]  | the tag's `u8` value            |
//! | [`write_u64`]  | 8 bytes, little-endian          |
//! | [`write_id`]   | the raw id, as [`write_u64`]    |
//! | [`write_str`]  | the UTF-8 bytes, then `0xFF`    |
//!
//! The `0xFF` terminator makes string writes prefix-free (`0xFF` never
//! occurs in UTF-8), so `("ab", "c")` and `("a", "bc")` hash apart.
//!
//! This is exactly what `std`'s `DefaultHasher::new()` computed for these
//! writes when ids were first minted with it, so pinning it here changed no
//! id. It is written out by hand, like [`content_hash`](crate::content_hash),
//! because `DefaultHasher`'s algorithm is documented as free to change
//! between Rust releases and a crate dependency could revise it too. The
//! fixed test vectors below are the guard.
//!
//! [`write_tag`]: IdHasher::write_tag
//! [`write_u64`]: IdHasher::write_u64
//! [`write_id`]: IdHasher::write_id
//! [`write_str`]: IdHasher::write_str

use crate::id::{DefinitionId, DefinitionTag};

/// Builds the hash a [`DefinitionId`] is minted from. See the
/// [module docs](self) for the algorithm and why it is fixed.
#[derive(Debug, Clone)]
pub struct IdHasher {
    v0: u64,
    v1: u64,
    v2: u64,
    v3: u64,
    /// Bytes written but not yet compressed, little-endian, low byte first.
    tail: u64,
    /// How many bytes `tail` holds (0..8).
    ntail: u32,
    /// Total bytes written; only its low byte reaches the output.
    length: u64,
}

impl Default for IdHasher {
    fn default() -> Self {
        Self::new()
    }
}

impl IdHasher {
    /// A hasher with nothing written.
    #[must_use]
    pub fn new() -> Self {
        // SipHash's initialisation constants, xored with a zero key.
        Self {
            v0: 0x736f_6d65_7073_6575,
            v1: 0x646f_7261_6e64_6f6d,
            v2: 0x6c79_6765_6e65_7261,
            v3: 0x7465_6462_7974_6573,
            tail: 0,
            ntail: 0,
            length: 0,
        }
    }

    /// Feed a definition tag: its one-byte value.
    pub fn write_tag(&mut self, tag: DefinitionTag) -> &mut Self {
        self.write_bytes(&[tag as u8]);
        self
    }

    /// Feed a `u64`: 8 bytes, little-endian.
    pub fn write_u64(&mut self, value: u64) -> &mut Self {
        self.write_bytes(&value.to_le_bytes());
        self
    }

    /// Feed a definition id: its raw `u64`, tag byte included.
    pub fn write_id(&mut self, id: DefinitionId) -> &mut Self {
        self.write_u64(id.to_raw())
    }

    /// Feed a string: its UTF-8 bytes, then a `0xFF` terminator.
    pub fn write_str(&mut self, s: &str) -> &mut Self {
        self.write_bytes(s.as_bytes());
        self.write_bytes(&[0xFF]);
        self
    }

    /// The 64-bit hash of everything written so far.
    #[must_use]
    pub fn finish(&self) -> u64 {
        let mut s = self.clone();
        let b = ((s.length & 0xff) << 56) | s.tail;
        s.v3 ^= b;
        s.round();
        s.v0 ^= b;
        s.v2 ^= 0xff;
        s.round();
        s.round();
        s.round();
        s.v0 ^ s.v1 ^ s.v2 ^ s.v3
    }

    fn write_bytes(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.tail |= u64::from(byte) << (8 * self.ntail);
            self.ntail += 1;
            if self.ntail == 8 {
                let m = self.tail;
                self.v3 ^= m;
                self.round();
                self.v0 ^= m;
                self.tail = 0;
                self.ntail = 0;
            }
        }
        self.length = self.length.wrapping_add(bytes.len() as u64);
    }

    fn round(&mut self) {
        self.v0 = self.v0.wrapping_add(self.v1);
        self.v1 = self.v1.rotate_left(13);
        self.v1 ^= self.v0;
        self.v0 = self.v0.rotate_left(32);
        self.v2 = self.v2.wrapping_add(self.v3);
        self.v3 = self.v3.rotate_left(16);
        self.v3 ^= self.v2;
        self.v0 = self.v0.wrapping_add(self.v3);
        self.v3 = self.v3.rotate_left(21);
        self.v3 ^= self.v0;
        self.v2 = self.v2.wrapping_add(self.v1);
        self.v1 = self.v1.rotate_left(17);
        self.v1 ^= self.v2;
        self.v2 = self.v2.rotate_left(32);
    }
}

impl DefinitionId {
    /// The id of a definition known by a path string alone, such as a
    /// synthetic container's scope path (`"knot.c-0"`): the tag plus the
    /// [`IdHasher`] hash of the path. The tag is not hashed; it only fills
    /// the id's top byte.
    #[must_use]
    pub fn from_path(tag: DefinitionTag, path: &str) -> Self {
        Self::new(tag, IdHasher::new().write_str(path).finish())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Every value below is what `std`'s `DefaultHasher` produced for the
    // same writes when this module replaced it (checked across ~600
    // inputs on Rust 1.100). They are literals on purpose: if one of these
    // fails, existing `.inkb` files and saves no longer match, whatever the
    // reason.

    fn str_hash(s: &str) -> u64 {
        IdHasher::new().write_str(s).finish()
    }

    #[test]
    fn nothing_written() {
        assert_eq!(IdHasher::new().finish(), 0xd1fb_a762_150c_532c);
        assert_eq!(IdHasher::default().finish(), 0xd1fb_a762_150c_532c);
    }

    #[test]
    fn strings_across_block_boundaries() {
        // With the 0xFF terminator, 7 bytes of text fill a block exactly.
        assert_eq!(str_hash(""), 0x3040_6ea5_23c5_3def);
        assert_eq!(str_hash("a"), 0x719b_50b9_a4f0_e9f3);
        assert_eq!(str_hash("abcdefg"), 0x2295_ef44_bd07_8ae9);
        assert_eq!(str_hash("abcdefgh"), 0x5cd7_657f_a7f9_6c16);
        assert_eq!(str_hash("abcdefghi"), 0xc8eb_c5ef_cb27_092d);
        assert_eq!(str_hash("abcdefghijklmno"), 0x3f01_6393_f7fd_4069);
        assert_eq!(str_hash("abcdefghijklmnop"), 0x3285_423a_7a07_b06e);
        assert_eq!(str_hash("abcdefghijklmnopq"), 0x9a75_c0ff_4f43_3dba);
        assert_eq!(str_hash("ünïcödé — 名前 🎲"), 0xf45b_e5ac_51d1_eed8);
        assert_eq!(str_hash(&"x".repeat(131)), 0x386c_5b04_a9cf_b909);
    }

    #[test]
    fn every_tag_then_a_name() {
        let cases = [
            (DefinitionTag::Address, 0x590a_fdda_51f2_7917),
            (DefinitionTag::GlobalVar, 0x7c44_addf_92cd_58dd),
            (DefinitionTag::ListDef, 0xd100_b910_78e8_3e08),
            (DefinitionTag::ListItem, 0xbb07_ec5a_de23_e0eb),
            (DefinitionTag::ExternalFn, 0x7a9b_0f39_07ed_957f),
            (DefinitionTag::StructDef, 0x8be2_baa1_0375_d8ef),
            (DefinitionTag::LocalVar, 0xb461_23bd_c8db_1836),
        ];
        for (tag, expected) in cases {
            let got = IdHasher::new().write_tag(tag).write_str("knot").finish();
            assert_eq!(got, expected, "{tag:?}");
        }
    }

    #[test]
    fn string_writes_are_prefix_free() {
        let split = IdHasher::new()
            .write_tag(DefinitionTag::GlobalVar)
            .write_str("mod_a")
            .write_str("x")
            .finish();
        let joined = IdHasher::new()
            .write_tag(DefinitionTag::GlobalVar)
            .write_str("mod_ax")
            .finish();
        assert_eq!(split, 0x289a_b565_ccc6_9b30);
        assert_eq!(joined, 0x7834_821c_bd33_9c17);
    }

    #[test]
    fn ids_and_integers() {
        let base = DefinitionId::new(DefinitionTag::Address, 0x00ab_cdef_0123_4567);
        let derived = |salt| {
            IdHasher::new()
                .write_id(base)
                .write_str("clone")
                .write_u64(salt)
                .finish()
        };
        assert_eq!(derived(1), 0x1278_b339_166b_b26c);
        assert_eq!(derived(u64::MAX), 0xb75a_67af_036a_0e1d);
        assert_eq!(
            IdHasher::new().write_u64(3).write_u64(2).finish(),
            0xc7f4_6d45_b1e0_9e1d
        );
    }

    #[test]
    fn from_path_keeps_the_tag_out_of_the_hash() {
        let id = DefinitionId::from_path(DefinitionTag::Address, "knot.c-0");
        assert_eq!(id.to_raw(), 0x011b_1bf3_e986_1ea8);
        assert_eq!(id.hash(), str_hash("knot.c-0") & ((1 << 56) - 1));
    }
}
