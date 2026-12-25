//! Safe, read-only classification of GTA VI clothing item hashes into
//! removable [`ClothingSlot`] categories.
//!
//! Reads the game's verified clothing piece and kind tables (same verified
//! sites used by Appearance Menu) with OS-checked memory reads and strict
//! exclusion of all `kept`/body/hair/skin/tattoo/makeup/piercing/nail kinds so
//! combat clothing damage never strips body parts or fights external outfit
//! menus (Appearance Menu, Modmee, Outfit Tools, VISF, CBBE).

use alloc::collections::BTreeMap;

use crate::config::ClothingSlot;

// Verified GTA VI clothing kind hashes (from RAGE9 clothing kind table).
const KIND_JACKETS: u32 = 0xB82D_0DBA;
const KIND_GILETS: u32 = 0xAC64_1C9A;
const KIND_HOODIES: u32 = 0x70D4_BE6A;
const KIND_SWEATSHIRTS: u32 = 0x690F_FEE0;

const KIND_SHIRTS: u32 = 0x1B3E_549C;
const KIND_TSHIRTS: u32 = 0xB717_4333;
const KIND_TSHIRT: u32 = 0xC2F6_269A;
const KIND_TANKTOPS: u32 = 0x3F50_F104;
const KIND_BASETOPS: u32 = 0x3459_6CE1;
const KIND_BODICE: u32 = 0x96B7_9275;
const KIND_DRESS: u32 = 0xE067_789F;
const KIND_FULLBODY: u32 = 0xAC82_AD6B;
const KIND_COSTUME: u32 = 0x596D_BAB8;
const KIND_SWIMSUIT: u32 = 0x1FA3_2872;
const KIND_TOWEL: u32 = 0x93D8_D754;

const KIND_HATS: u32 = 0x9925_C067;
const KIND_HELMETS: u32 = 0x119F_1244;
const KIND_BANDANAS: u32 = 0xB8F8_D0AE;
const KIND_SHADES: u32 = 0xD49A_5421;
const KIND_SPECS: u32 = 0xAA76_2282;
const KIND_GOGGLES: u32 = 0x7A4C_DFC3;
const KIND_MASKS: u32 = 0x7505_EF42;
const KIND_WRAPS: u32 = 0xBF71_8B3A;
const KIND_HEADPHONES: u32 = 0xBCC9_A791;
const KIND_GLOVES: u32 = 0xEABE_0032;
const KIND_WATCHES: u32 = 0x7FE8_4E9E;
const KIND_BRACELETS: u32 = 0xE42F_A6F7;
const KIND_BRACELETLEFT: u32 = 0x192E_2C0B;
const KIND_NECKLACES: u32 = 0x284F_1925;
const KIND_RINGS: u32 = 0x7939_AA29;

const KIND_PANTS: u32 = 0x1D4C_528A;
const KIND_SHORTS: u32 = 0x9173_11A8;
const KIND_SKIRTS: u32 = 0xA0E3_AB7F;
const KIND_BASEBOTTOMS: u32 = 0x4E34_7DC1;

const KIND_SHOES: u32 = 0xD7C6_BADD;
const KIND_BOOTS: u32 = 0x777E_C6EF;
const KIND_SOCKS: u32 = 0x7B42_0F92;

const KIND_BRAS: u32 = 0xA997_270C;
const KIND_LINGERIE: u32 = 0xB26E_035D;
const KIND_UNDIES: u32 = 0x768B_C00A;

/// Maps a GTA VI clothing kind hash + `kept` (body/identity) flag to a removable
/// [`ClothingSlot`]. Returns `None` for any body part, hair, skin, tattoo, makeup,
/// piercing, nail, or unknown kind.
pub const fn slot_for_kind(kind_hash: u32, kept: bool) -> Option<ClothingSlot> {
    if kept {
        return None;
    }
    match kind_hash {
        KIND_JACKETS | KIND_GILETS | KIND_HOODIES | KIND_SWEATSHIRTS => Some(ClothingSlot::Outerwear),
        KIND_SHIRTS
        | KIND_TSHIRTS
        | KIND_TSHIRT
        | KIND_TANKTOPS
        | KIND_BASETOPS
        | KIND_BODICE
        | KIND_DRESS
        | KIND_FULLBODY
        | KIND_COSTUME
        | KIND_SWIMSUIT
        | KIND_TOWEL => Some(ClothingSlot::Top),
        KIND_HATS
        | KIND_HELMETS
        | KIND_BANDANAS
        | KIND_SHADES
        | KIND_SPECS
        | KIND_GOGGLES
        | KIND_MASKS
        | KIND_WRAPS
        | KIND_HEADPHONES
        | KIND_GLOVES
        | KIND_WATCHES
        | KIND_BRACELETS
        | KIND_BRACELETLEFT
        | KIND_NECKLACES
        | KIND_RINGS => Some(ClothingSlot::Accessories),
        KIND_PANTS | KIND_SHORTS | KIND_SKIRTS | KIND_BASEBOTTOMS => Some(ClothingSlot::Bottoms),
        KIND_SHOES | KIND_BOOTS | KIND_SOCKS => Some(ClothingSlot::Shoes),
        KIND_BRAS | KIND_LINGERIE | KIND_UNDIES => Some(ClothingSlot::Underwear),
        _ => None,
    }
}

/// Cached mapping of removable clothing item hash -> [`ClothingSlot`].
#[derive(Default)]
pub struct ClothingIndex {
    slots: BTreeMap<u32, ClothingSlot>,
    loaded: bool,
}

impl ClothingIndex {
    pub fn slot_of(&self, item_hash: u32) -> Option<ClothingSlot> {
        self.slots.get(&item_hash).copied()
    }

    /// Reads the game's clothing piece & kind tables once. Safe no-op if signatures
    /// do not match or memory isn't ready yet.
    #[cfg(not(test))]
    pub fn ensure_loaded(&mut self) -> bool {
        if self.loaded {
            return true;
        }
        if let Some(map) = read_game_clothing_slots() {
            viper::log!("combat-clothing-damage: indexed {} removable clothing items", map.len());
            self.slots = map;
            self.loaded = true;
            return true;
        }
        false
    }

    #[cfg(test)]
    pub fn ensure_loaded(&mut self) -> bool {
        self.loaded
    }
}

#[cfg(not(test))]
mod game_tables {
    use alloc::collections::BTreeMap;
    use viper_rt::engine::rd;
    use viper_rt::link::game_addr;
    use viper_rt::sys;

    use super::{slot_for_kind, ClothingSlot};

    const PIECES: u32 = 0x0AB5_66C0;
    const KINDS: u32 = 0x0AB5_67F8;
    const KIND_SIZE: usize = 40;
    const KIND_KEPT: usize = 0x20;
    const PIECE_SIZE: usize = 0x58;
    const PIECE_KIND: usize = 0x18;
    const PARENT: usize = 0x04;

    /// Verified `mov reg, [rip+table]` instruction sites for `PIECES` & `KINDS`.
    const SITES: [(u32, [u8; 7]); 2] = [
        (0x03E4_6589, [0x48, 0x8b, 0x35, 0x30, 0x01, 0xd1, 0x06]),
        (0x011D_6061, [0x0f, 0xb7, 0x15, 0x98, 0x07, 0x98, 0x09]),
    ];

    #[derive(Default)]
    struct Mem {
        lo: usize,
        hi: usize,
    }

    impl Mem {
        fn ok(&mut self, at: usize, len: usize) -> bool {
            if !(0x1_0000..0x7FFF_FFFE_0000).contains(&at) {
                return false;
            }
            let end = at + len;
            let mut p = at;
            while p < end {
                if !(self.lo..self.hi).contains(&p) {
                    match sys::query(p) {
                        Some(r) if r.readable() => (self.lo, self.hi) = (r.base, r.base + r.size),
                        _ => return false,
                    }
                }
                if self.hi <= p {
                    return false;
                }
                p = self.hi;
            }
            true
        }

        fn get<T: Copy>(&mut self, at: usize) -> Option<T> {
            // SAFETY: range verified committed and readable by `ok`.
            self.ok(at, core::mem::size_of::<T>()).then(|| unsafe { rd(at) })
        }
    }

    fn sites_match(m: &mut Mem) -> bool {
        SITES
            .iter()
            .all(|&(rva, want)| m.get::<[u8; 7]>(game_addr(rva)) == Some(want))
    }

    fn read_kinds(m: &mut Mem) -> Option<BTreeMap<u32, bool>> {
        let list: usize = m.get(game_addr(KINDS))?;
        let n = m.get::<u16>(game_addr(KINDS) + 8)? as usize;
        if n == 0 || n > 0x4000 {
            return None;
        }
        let mut out = BTreeMap::new();
        for i in 0..n {
            let hash = m.get::<u32>(list + i * KIND_SIZE)?;
            let kept = m.get::<u8>(list + i * KIND_SIZE + KIND_KEPT)? != 0;
            out.insert(hash, kept);
        }
        Some(out)
    }

    fn read_pieces(m: &mut Mem) -> Option<BTreeMap<u32, usize>> {
        let t: usize = m.get(game_addr(PIECES))?;
        if m.get::<u8>(t + 0x28)? != 1 {
            return None;
        }
        let records: usize = m.get(t + 0x10)?;
        let n = (m.get::<u32>(t + 0x18)? & 0x0FFF_FFFF) as usize;
        let groups: usize = m.get(t + 0x20)?;
        if !n.is_power_of_two() || n > 0x1_0000 {
            return None;
        }
        let mut out = BTreeMap::new();
        for g in 0..n {
            let base = groups + g * 0xD0;
            let ctrl: [u8; 16] = m.get(base)?;
            for (i, c) in ctrl.iter().enumerate() {
                if *c >= 0x80 {
                    continue;
                }
                let [hash, index]: [u32; 2] = m.get(base + 0x10 + 12 * i)?;
                let rec = records + index as usize * PIECE_SIZE;
                if (index as usize) < n * 16 && m.get::<u32>(rec) == Some(hash) {
                    out.insert(hash, rec);
                }
            }
        }
        (!out.is_empty()).then_some(out)
    }

    fn kind_of(m: &mut Mem, pieces: &BTreeMap<u32, usize>, rec: usize) -> u32 {
        let mut at = Some(rec);
        for _ in 0..8 {
            let Some(r) = at else { break };
            match m.get::<u32>(r + PIECE_KIND) {
                Some(k) if k != 0 => return k,
                _ => {}
            }
            at = m
                .get::<u32>(r + PARENT)
                .filter(|h| *h != 0)
                .and_then(|h| pieces.get(&h).copied());
        }
        0
    }

    pub fn read_game_clothing_slots() -> Option<BTreeMap<u32, ClothingSlot>> {
        let mut m = Mem::default();
        if !sites_match(&mut m) {
            return None;
        }
        let kinds = read_kinds(&mut m)?;
        let pieces = read_pieces(&mut m)?;
        let mut out = BTreeMap::new();
        for (&hash, &rec) in &pieces {
            let kind = kind_of(&mut m, &pieces, rec);
            let kept = kinds.get(&kind).copied().unwrap_or(true);
            if let Some(slot) = slot_for_kind(kind, kept) {
                out.insert(hash, slot);
            }
        }
        (!out.is_empty()).then_some(out)
    }
}

#[cfg(not(test))]
use game_tables::read_game_clothing_slots;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_classification_excludes_body_and_unknown_kinds() {
        assert_eq!(slot_for_kind(KIND_JACKETS, false), Some(ClothingSlot::Outerwear));
        assert_eq!(slot_for_kind(KIND_SHIRTS, false), Some(ClothingSlot::Top));
        assert_eq!(slot_for_kind(KIND_HATS, false), Some(ClothingSlot::Accessories));
        assert_eq!(slot_for_kind(KIND_PANTS, false), Some(ClothingSlot::Bottoms));
        assert_eq!(slot_for_kind(KIND_SHOES, false), Some(ClothingSlot::Shoes));
        assert_eq!(slot_for_kind(KIND_UNDIES, false), Some(ClothingSlot::Underwear));

        // Kept / body items are ALWAYS excluded even if hash matched.
        assert_eq!(slot_for_kind(KIND_JACKETS, true), None);
        // Heads / body uppers / hair / piercings / unknown hashes are excluded.
        assert_eq!(slot_for_kind(0x378A_D10C, false), None); // heads
        assert_eq!(slot_for_kind(0x3817_131D, false), None); // bodyuppers
        assert_eq!(slot_for_kind(0x1B2A_E76C, false), None); // piercings
        assert_eq!(slot_for_kind(0xDEAD_BEEF, false), None);
    }
}
