//! Safe, read-only classification of GTA VI clothing item hashes into
//! granular removable [`ClothingSlot`] categories, with:
//! - O(1) on-demand live `PIECES` Swiss-table lookup for dynamically streamed NPC outfits,
//! - permanent exclusion of all Appearance Menu / `bbc-mods` resident anchor hashes
//!   and custom `pieces.txt` hashes so outfit/body swaps never break,
//! - optional adult-only gender-matched native RAGE9 `bodynipples` / `bodygenitals`
//!   catalog lookup (inherits each NPC's own native `skintone` shader material).

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec::Vec;

use viper::appearance::Item;

use crate::config::{ClothingSlot, TargetProfile};

/// GTA VI's standard base variant hash (`USUAL_VARIANT` in Appearance Menu).
pub const USUAL_VARIANT: u32 = 0x44E2_1C90;

/// Verified Appearance Menu v2.1.0 / `bbc-mods` resident anchor accessory hashes.
/// Permanently excluded from combat clothing damage so we NEVER strip another mod's
/// (or our own) anti-outfit-reset anchor — even when `Jewelry` is enabled.
#[cfg(test)]
pub const KNOWN_ANCHOR_HASHES: [u32; 5] = [
    0xBD78_0BCC, // braceletbangle_mr1_002_large_ws00_full (Jason, bbc-safe)
    0x3C0C_BB33, // ringssignet_mr1_002_regular_ws00_full (Jason)
    0x82F4_0164, // ringsassort_mr1_009_regular_ws00_full (Jason)
    0x71FA_0D78, // ankletsprison_fr1_000_large_ws00_full (Lucia, bbc-safe)
    0x2416_B112, // ringsassort_fr1_004_regular_ws00_full (Lucia)
];

/// Returns `true` if `hash` is one of the verified Appearance Menu / `bbc-mods` anchor accessories.
#[inline]
pub const fn is_known_anchor_hash(hash: u32) -> bool {
    matches!(
        hash,
        0xBD78_0BCC | 0x3C0C_BB33 | 0x82F4_0164 | 0x71FA_0D78 | 0x2416_B112
    )
}

/// Returns the gender-matched `bbc-mods`-safe resident anchor accessory for a protagonist
/// (`None` for NPCs). Keeps RAGE9 from triggering its 0-clothing default-outfit reset when
/// equipping an armored vest or adjusting Hat / Glasses / Mask after clothes are stripped.
pub const fn resident_anchor_for(profile: TargetProfile) -> Option<Item> {
    match profile {
        TargetProfile::Jason => Some(Item {
            hash: 0xBD78_0BCC,
            variant: USUAL_VARIANT,
        }),
        TargetProfile::Lucia => Some(Item {
            hash: 0x71FA_0D78,
            variant: USUAL_VARIANT,
        }),
        TargetProfile::Npc => None,
    }
}

/// Native RAGE9 adult anatomical detail kind hashes.
pub const KIND_BODY_GENITALS: u32 = 0x2A7A_13A4;
pub const KIND_BODY_GENITALS_2: u32 = 0xC8BC_4E01;
pub const KIND_BODY_NIPPLES: u32 = 0x560B_FB65;
pub const KIND_BODY_NIPPLES_2: u32 = 0xDC6B_933B;

/// Style hash that hides body details with a blank placeholder mesh (never picked).
pub const DETAIL_HIDE_STYLE: u32 = 0x6E40_CCF6;

// Outerwear / Jackets
const KIND_JACKETS: u32 = 0xB82D_0DBA;
const KIND_GILETS: u32 = 0xAC64_1C9A;
const KIND_HOODIES: u32 = 0x70D4_BE6A;
const KIND_SWEATSHIRTS: u32 = 0x690F_FEE0;
const KIND_VESTS: u32 = 0x485E_E834;
const KIND_COATS: u32 = 0xE06D_30CE;
const KIND_CAPE: u32 = 0xD26C_92CC;

// Tops / Shirts / Full-body
const KIND_SHIRTS: u32 = 0x1B3E_549C;
const KIND_TSHIRTS: u32 = 0xB717_4333;
const KIND_TSHIRT: u32 = 0xC2F6_269A;
const KIND_TANKTOPS: u32 = 0x3F50_F104;
const KIND_BASETOPS: u32 = 0x3459_6CE1;
const KIND_BODICE: u32 = 0x96B7_9275;
const KIND_DRESS: u32 = 0xE067_789F;
const KIND_FULLBODY: u32 = 0xAC82_AD6B;
const KIND_BODYSUIT: u32 = 0x9088_52AF;
const KIND_COSTUME: u32 = 0x596D_BAB8;
const KIND_SWIMSUIT: u32 = 0x1FA3_2872;
const KIND_APRONS: u32 = 0x76F0_E272;
const KIND_TOWEL: u32 = 0x93D8_D754;

// Headwear / Hats
const KIND_HATS: u32 = 0x9925_C067;
const KIND_HELMETS: u32 = 0x119F_1244;
const KIND_BANDANAS: u32 = 0xB8F8_D0AE;
const KIND_WIGS: u32 = 0x50FA_3613;

// Masks / Face wear
const KIND_MASKS: u32 = 0x7505_EF42;
const KIND_WRAPS: u32 = 0xBF71_8B3A;

// Eyewear / Glasses
const KIND_SHADES: u32 = 0xD49A_5421;
const KIND_SPECS: u32 = 0xAA76_2282;
const KIND_GOGGLES: u32 = 0x7A4C_DFC3;

// Gloves
const KIND_GLOVES: u32 = 0xEABE_0032;

// Jewelry
const KIND_WATCHES: u32 = 0x7FE8_4E9E;
const KIND_BRACELETS: u32 = 0xE42F_A6F7;
const KIND_BRACELETLEFT: u32 = 0x192E_2C0B;
const KIND_NECKLACES: u32 = 0x284F_1925;
const KIND_RINGS: u32 = 0x7939_AA29;
const KIND_BODYCHAINS: u32 = 0x30A1_9102;
const KIND_ANKLETS: u32 = 0xC612_EE21;

// Bags
const KIND_BACKPACKS: u32 = 0xA0D2_7180;
const KIND_LOOT_BAG: u32 = 0x9EE0_C21A;
const KIND_LOOT_PARACHUTE: u32 = 0x5138_5A91;
const KIND_BAGSTRAPS: u32 = 0x36F7_8B53;

// Accessories / Gear
const KIND_HEADPHONES: u32 = 0xBCC9_A791;
const KIND_BELTBUCKLES: u32 = 0x2BBA_24D3;
const KIND_BELTATTACHMENTS: u32 = 0xCB93_90D3;
const KIND_NECKWEAR: u32 = 0x5FC2_9285;
const KIND_SUSPENDERS: u32 = 0x877A_2CF7;
const KIND_HOLSTERSLEG: u32 = 0xE193_801E;
const KIND_HOLSTERSSHOULDER: u32 = 0x9BD3_32FB;
const KIND_SLINGS: u32 = 0xBC87_A0F7;
const KIND_GUNSTRAPS: u32 = 0xE6D5_B700;
const KIND_LIGHTS: u32 = 0xA478_703E;
const KIND_CAMERA: u32 = 0x2558_4DB6;
const KIND_BADGES: u32 = 0x3F7F_3587;

// Bottoms / Pants
const KIND_PANTS: u32 = 0x1D4C_528A;
const KIND_SHORTS: u32 = 0x9173_11A8;
const KIND_SKIRTS: u32 = 0xA0E3_AB7F;
const KIND_BASEBOTTOMS: u32 = 0x4E34_7DC1;

// Shoes / Footwear
const KIND_SHOES: u32 = 0xD7C6_BADD;
const KIND_BOOTS: u32 = 0x777E_C6EF;
const KIND_SOCKS: u32 = 0x7B42_0F92;

// Underwear (OFF by default)
const KIND_BRAS: u32 = 0xA997_270C;
const KIND_LINGERIE: u32 = 0xB26E_035D;
const KIND_UNDIES: u32 = 0x768B_C00A;

/// Permanently excluded anchor/technical/identity kind hashes (never damaged or stripped).
pub const fn is_permanently_excluded_kind(kind_hash: u32) -> bool {
    matches!(
        kind_hash,
        0xF833_735A // pins
        | 0xF964_BFB7 // tags
        | 0xB448_9362 // tapes
        | 0x5374_A87E // patches
        | 0xA618_C5C9 // medical
        | 0x5438_003C // hairaccs
        | 0xD3B8_0D0F // specialcase
        | 0xB0BE_5649 // fitted
        | 0xD8A1_F180 // glassesposition
        | 0xF987_293B // hatpresets
        | 0x005C_3AC7 // hoodiepresets
        | 0x7689_01BC // hempresets
        | 0xEC4B_0EE5 // garmentlayerpresets
        | 0xEE2D_EA2B // collarsizepresets
        | 0xA445_64F4 // heelpresets
        | 0xBF71_443E // hairpresets
        // Piercings
        | 0x1B2A_E76C
        | 0x8009_30D2
        | 0xCC22_98F7
        | 0x3F69_BB8E
        | 0x93D0_787E
        | 0x0F32_7CC6
        | 0xDF1E_409B
        | 0x5C24_26FA
        | 0xC003_799B
        // Core body parts
        | 0x378A_D10C // heads
        | 0x3817_131D // bodyuppers
        | 0x4492_5BFD // bodylowers
    )
}

/// Maps a GTA VI clothing kind hash + `kept` (body/identity) flag to a removable
/// [`ClothingSlot`]. Returns `None` for any body part, hair, skin, tattoo, makeup,
/// piercing, nail, anchor/technical kind, or unknown kind.
pub const fn slot_for_kind(kind_hash: u32, kept: bool) -> Option<ClothingSlot> {
    if kept || is_permanently_excluded_kind(kind_hash) {
        return None;
    }
    match kind_hash {
        KIND_JACKETS
        | KIND_GILETS
        | KIND_HOODIES
        | KIND_SWEATSHIRTS
        | KIND_VESTS
        | KIND_COATS
        | KIND_CAPE => Some(ClothingSlot::Outerwear),

        KIND_SHIRTS
        | KIND_TSHIRTS
        | KIND_TSHIRT
        | KIND_TANKTOPS
        | KIND_BASETOPS
        | KIND_BODICE
        | KIND_DRESS
        | KIND_FULLBODY
        | KIND_BODYSUIT
        | KIND_COSTUME
        | KIND_SWIMSUIT
        | KIND_APRONS
        | KIND_TOWEL => Some(ClothingSlot::Top),

        KIND_HATS | KIND_HELMETS | KIND_BANDANAS | KIND_WIGS => Some(ClothingSlot::Headwear),

        KIND_MASKS | KIND_WRAPS => Some(ClothingSlot::Masks),

        KIND_SHADES | KIND_SPECS | KIND_GOGGLES => Some(ClothingSlot::Eyewear),

        KIND_GLOVES => Some(ClothingSlot::Gloves),

        KIND_WATCHES
        | KIND_BRACELETS
        | KIND_BRACELETLEFT
        | KIND_NECKLACES
        | KIND_RINGS
        | KIND_BODYCHAINS
        | KIND_ANKLETS => Some(ClothingSlot::Jewelry),

        KIND_BACKPACKS | KIND_LOOT_BAG | KIND_LOOT_PARACHUTE | KIND_BAGSTRAPS => {
            Some(ClothingSlot::Bags)
        }

        KIND_HEADPHONES
        | KIND_BELTBUCKLES
        | KIND_BELTATTACHMENTS
        | KIND_NECKWEAR
        | KIND_SUSPENDERS
        | KIND_HOLSTERSLEG
        | KIND_HOLSTERSSHOULDER
        | KIND_SLINGS
        | KIND_GUNSTRAPS
        | KIND_LIGHTS
        | KIND_CAMERA
        | KIND_BADGES => Some(ClothingSlot::Accessories),

        KIND_PANTS | KIND_SHORTS | KIND_SKIRTS | KIND_BASEBOTTOMS => Some(ClothingSlot::Bottoms),

        KIND_SHOES | KIND_BOOTS | KIND_SOCKS => Some(ClothingSlot::Shoes),

        KIND_BRAS | KIND_LINGERIE | KIND_UNDIES => Some(ClothingSlot::Underwear),

        _ => None,
    }
}

/// Infers skeleton gender (`Some(true)` = female `_fr1_`, `Some(false)` = male `_mr1_`)
/// from a GTA VI piece name.
pub fn parse_piece_gender(name: &str) -> Option<bool> {
    let lower = name.to_ascii_lowercase();
    if lower.contains("_fr1_") || lower.contains("_f_") || lower.starts_with("f_") {
        Some(true)
    } else if lower.contains("_mr1_") || lower.contains("_m_") || lower.starts_with("m_") {
        Some(false)
    } else {
        None
    }
}

/// Parses `mods\viper_appearance_menu\pieces.txt` (`<custom_hash> <base_hash>` per line)
/// and returns all custom/cloned piece hashes so they are permanently protected.
pub fn parse_appearance_menu_pieces(text: &str) -> BTreeSet<u32> {
    let mut out = BTreeSet::new();
    for line in text.lines() {
        let mut iter = line
            .split_whitespace()
            .filter_map(|tok| u32::from_str_radix(tok.trim_start_matches("0x").trim_start_matches("0X"), 16).ok());
        if let Some(custom_hash) = iter.next() {
            if custom_hash != 0 {
                out.insert(custom_hash);
            }
        }
    }
    out
}

/// Native RAGE9 gender-sorted anatomical detail pieces (`bodynipples` / `bodygenitals`)
/// discovered from the live game catalog (zero external assets; inherits NPC's own `skintone`).
#[derive(Default)]
pub struct AnatomicalPool {
    pub female_nipples: Vec<Item>,
    pub male_nipples: Vec<Item>,
    pub female_genitals: Vec<Item>,
    pub male_genitals: Vec<Item>,
    pub nipple_hashes: BTreeSet<u32>,
    pub genital_hashes: BTreeSet<u32>,
}

/// Cached mapping of clothing item hash -> `Option<ClothingSlot>`,
/// plus permanently excluded anchor/custom piece hashes, cached `KINDS` table
/// for O(1) on-demand resolution of dynamically streamed NPC clothing items,
/// and the native adult anatomical detail pool.
#[derive(Default)]
pub struct ClothingIndex {
    slots: BTreeMap<u32, Option<ClothingSlot>>,
    kinds: BTreeMap<u32, bool>,
    protected_hashes: BTreeSet<u32>,
    pub anatomical: AnatomicalPool,
    anatomical_loaded: bool,
    loaded: bool,
}

impl ClothingIndex {
    /// Looks up the removable [`ClothingSlot`] for `item_hash`.
    /// Permanently excludes all known Appearance Menu / `bbc-mods` anchor hashes,
    /// custom `pieces.txt` hashes, and user `excluded_hashes`.
    /// On a cache miss (e.g. a newly streamed NPC outfit piece), probes the live
    /// RAGE9 `PIECES` Swiss-table in O(1) and caches the result.
    pub fn slot_of(&mut self, item_hash: u32, extra_excluded: &BTreeSet<u32>) -> Option<ClothingSlot> {
        if is_known_anchor_hash(item_hash)
            || self.protected_hashes.contains(&item_hash)
            || extra_excluded.contains(&item_hash)
        {
            return None;
        }
        if let Some(&cached) = self.slots.get(&item_hash) {
            return cached;
        }
        #[cfg(not(test))]
        if self.loaded {
            let resolved = game_tables::lookup_live_piece_slot(&self.kinds, item_hash);
            if resolved.is_some() || self.slots.len() < 32_768 {
                self.slots.insert(item_hash, resolved);
            }
            return resolved;
        }
        None
    }

    /// Reads the game's clothing piece & kind tables once (exact minimal 2-site startup:
    /// `PIECES` + `KINDS` only — zero `NAMES`/`VARIANTS`/`ARCHETYPE` reads at startup!)
    /// and loads any Appearance Menu custom/anchor pieces from `mods\viper_appearance_menu\pieces.txt`.
    #[cfg(not(test))]
    pub fn ensure_loaded(&mut self) -> bool {
        if self.loaded {
            return true;
        }
        if let Some((kinds, map)) = game_tables::read_game_clothing_slots() {
            let protected = read_appearance_menu_protected_hashes();
            viper::log!(
                "combat-clothing-damage: indexed {} removable items ({} kinds, {} protected hashes)",
                map.len(),
                kinds.len(),
                protected.len(),
            );
            self.kinds = kinds;
            self.slots = map.into_iter().map(|(h, s)| (h, Some(s))).collect();
            self.protected_hashes = protected;
            self.loaded = true;
            return true;
        }
        false
    }

    /// Lazily populates `anatomical` ONLY when `npc_anatomical_details` is enabled and needed.
    #[cfg(not(test))]
    pub fn ensure_anatomical_loaded(&mut self) {
        if self.anatomical_loaded || !self.loaded {
            return;
        }
        self.anatomical_loaded = true;
        if let Some(pool) = game_tables::read_anatomical_pool(&self.kinds) {
            viper::log!(
                "combat-clothing-damage: loaded native anatomical pool F:{}/{} M:{}/{}",
                pool.female_nipples.len(),
                pool.female_genitals.len(),
                pool.male_nipples.len(),
                pool.male_genitals.len(),
            );
            self.anatomical = pool;
        }
    }

    #[cfg(test)]
    pub fn ensure_anatomical_loaded(&mut self) {
        self.anatomical_loaded = true;
    }

    #[cfg(test)]
    pub fn ensure_loaded(&mut self) -> bool {
        self.loaded
    }
}

/// Returns `Some(true)` for a verified adult female ped model, `Some(false)` for a verified
/// adult male ped model, and `None` for any child, animal, or unrecognized rig.
#[cfg(not(test))]
pub fn ped_adult_gender(model: viper::Model) -> Option<bool> {
    game_tables::ped_adult_gender(model.hash())
}

#[cfg(test)]
pub fn ped_adult_gender(_model: viper::Model) -> Option<bool> {
    None
}

#[cfg(not(test))]
fn read_appearance_menu_protected_hashes() -> BTreeSet<u32> {
    use alloc::string::String;
    use viper_rt::sys;

    let dir = sys::exe_dir();
    let path = sys::WidePath::join(&[&dir], "mods\\viper_appearance_menu\\pieces.txt");
    match sys::read_file(&path, 1 << 16) {
        Some(bytes) => parse_appearance_menu_pieces(&String::from_utf8_lossy(&bytes)),
        None => BTreeSet::new(),
    }
}

#[cfg(not(test))]
mod game_tables {
    use alloc::collections::BTreeMap;
    use alloc::string::String;
    use viper::appearance::Item;
    use viper_rt::engine::rd;
    use viper_rt::link::game_addr;
    use viper_rt::sys;

    use super::{
        parse_piece_gender, slot_for_kind, AnatomicalPool, ClothingSlot, DETAIL_HIDE_STYLE,
        KIND_BODY_GENITALS, KIND_BODY_GENITALS_2, KIND_BODY_NIPPLES, KIND_BODY_NIPPLES_2,
        USUAL_VARIANT,
    };

    const NAMES: u32 = 0x099F_ED10;
    const PIECES: u32 = 0x0AB5_66C0;
    const KINDS: u32 = 0x0AB5_67F8;
    const KIND_SIZE: usize = 40;
    const KIND_KEPT: usize = 0x20;
    const PIECE_SIZE: usize = 0x58;
    const PIECE_KIND: usize = 0x18;
    const PARENT: usize = 0x04;
    const VARIANT_COUNT: usize = 0x0C;
    const VARIANTS: usize = 0x10;
    const VARIANT_SIZE: usize = 0xB8;
    const EMPTY: u8 = 0x80;

    /// Verified `Archetype* (u64 model, u32* id, u8 0)` function site.
    const ARCHETYPE: (u32, [u8; 16]) = (
        0x000B_F810,
        [
            0x56, 0x57, 0x55, 0x53, 0x48, 0x85, 0xc9, 0x74, 0x4b, 0x44, 0x8b, 0x15, 0xb4, 0x64,
            0x61, 0x07,
        ],
    );
    const MODEL_RIG: usize = 0x128;
    const MODEL_FLAGS: usize = 0x296;
    const ADULT_RIGS: [u32; 4] = [0xB0EC_E884, 0x3AB4_ABB3, 0xDF83_B9AF, 0xB8BD_4666];
    const TEMPLATES: [u32; 2] = [0x8D68_149D, 0xDC0F_0754];

    /// Verified `mov reg, [rip+table]` instruction sites for `PIECES` & `KINDS` (minimal startup).
    const SITES: [(u32, [u8; 7]); 2] = [
        (0x03E4_6589, [0x48, 0x8b, 0x35, 0x30, 0x01, 0xd1, 0x06]),
        (0x011D_6061, [0x0f, 0xb7, 0x15, 0x98, 0x07, 0x98, 0x09]),
    ];
    /// Verified `mov reg, [rip+NAMES]` site (checked lazily only if `npc_anatomical_details` is enabled).
    const NAMES_SITE: (u32, [u8; 7]) = (0x041A_8CA2, [0x48, 0x8b, 0x0d, 0x67, 0x60, 0x85, 0x05]);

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

        fn text(&mut self, at: usize) -> Option<String> {
            let mut s = String::new();
            for i in 0..96 {
                match self.get::<u8>(at + i)? {
                    0 => return (!s.is_empty()).then_some(s),
                    c @ 0x20..=0x7e => s.push(c as char),
                    _ => return None,
                }
            }
            None
        }
    }

    fn sites_match(m: &mut Mem) -> bool {
        SITES
            .iter()
            .all(|&(rva, want)| m.get::<[u8; 7]>(game_addr(rva)) == Some(want))
    }

    pub fn ped_adult_gender(model_hash: u64) -> Option<bool> {
        let mut m = Mem::default();
        if m.get::<[u8; 16]>(game_addr(ARCHETYPE.0)) != Some(ARCHETYPE.1) {
            return None;
        }
        let mut id = 0u32;
        // SAFETY: function prologue verified; read-only hash lookup.
        let f: extern "C" fn(u64, *mut u32, u8) -> usize =
            unsafe { core::mem::transmute(game_addr(ARCHETYPE.0)) };
        let arch = f(model_hash, &mut id, 0);
        if arch == 0 {
            return None;
        }
        let rig = m.get::<u32>(arch + MODEL_RIG)?;
        let flags = m.get::<u8>(arch + MODEL_FLAGS)?;
        if !ADULT_RIGS.contains(&rig) || (flags & 1) != 0 {
            return None;
        }
        match rig {
            0x3AB4_ABB3 | 0xDF83_B9AF => Some(true),
            0xB0EC_E884 | 0xB8BD_4666 => Some(false),
            _ => None,
        }
    }

    /// O(1) Swiss-table probe in `NAMES` dictionary for a single piece's name string.
    fn lookup_name(m: &mut Mem, hash: u32) -> Option<String> {
        let dict: usize = m.get(game_addr(NAMES))?;
        let n = (m.get::<u32>(dict + 0x10)? & 0x0FFF_FFFF) as usize;
        let groups: usize = m.get(dict + 0x18)?;
        if !n.is_power_of_two() || n > 0x10_0000 {
            return None;
        }
        let mut g = (hash as usize >> 7) & (n - 1);
        for _ in 0..n.min(64) {
            let base = groups + g * 0x110;
            let ctrl: [u8; 16] = m.get(base)?;
            let mut saw_empty = false;
            for (i, &c) in ctrl.iter().enumerate() {
                if c == EMPTY {
                    saw_empty = true;
                } else if c < EMPTY {
                    let slot = base + 0x10 + 16 * i;
                    if m.get::<u32>(slot) == Some(hash) {
                        let ptr: usize = m.get(slot + 8)?;
                        return m.text(ptr);
                    }
                }
            }
            if saw_empty {
                return None;
            }
            g = (g + 1) & (n - 1);
        }
        None
    }

    fn first_valid_variant(m: &mut Mem, rec: usize) -> Option<u32> {
        let n = m.get::<u32>(rec + VARIANT_COUNT)? as usize;
        let p = m.get::<usize>(rec + VARIANTS)?;
        if n == 0 || n > 256 || p == 0 {
            return None;
        }
        let mut fallback = None;
        for i in 0..n {
            let Some(v) = m.get::<u32>(p + i * VARIANT_SIZE) else { break };
            if v == 0 || v == DETAIL_HIDE_STYLE {
                continue;
            }
            if v == USUAL_VARIANT {
                return Some(v);
            }
            if fallback.is_none() {
                fallback = Some(v);
            }
        }
        fallback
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
                if *c >= EMPTY {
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

    fn find_live_piece(m: &mut Mem, records: usize, groups: usize, n: usize, hash: u32) -> Option<usize> {
        let mut g = (hash as usize >> 7) & (n - 1);
        for _ in 0..n.min(64) {
            let base = groups + g * 0xD0;
            let ctrl: [u8; 16] = m.get(base)?;
            let mut saw_empty = false;
            for (i, &c) in ctrl.iter().enumerate() {
                if c == EMPTY {
                    saw_empty = true;
                } else if c < EMPTY {
                    let [k, index]: [u32; 2] = m.get(base + 0x10 + 12 * i)?;
                    if k == hash {
                        let rec = records + index as usize * PIECE_SIZE;
                        if (index as usize) < n * 16 && m.get::<u32>(rec) == Some(hash) {
                            return Some(rec);
                        }
                    }
                }
            }
            if saw_empty {
                return None;
            }
            g = (g + 1) & (n - 1);
        }
        None
    }

    pub fn lookup_live_piece_slot(kinds: &BTreeMap<u32, bool>, mut hash: u32) -> Option<ClothingSlot> {
        let mut m = Mem::default();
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
        for _ in 0..8 {
            let rec = find_live_piece(&mut m, records, groups, n, hash)?;
            if let Some(kind) = m.get::<u32>(rec + PIECE_KIND).filter(|&k| k != 0) {
                let kept = kinds.get(&kind).copied().unwrap_or(true);
                return slot_for_kind(kind, kept);
            }
            hash = m.get::<u32>(rec + PARENT).filter(|&h| h != 0)?;
        }
        None
    }

    pub fn read_game_clothing_slots() -> Option<(BTreeMap<u32, bool>, BTreeMap<u32, ClothingSlot>)> {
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
        (!out.is_empty()).then_some((kinds, out))
    }

    pub fn read_anatomical_pool(_kinds: &BTreeMap<u32, bool>) -> Option<AnatomicalPool> {
        let mut m = Mem::default();
        if !sites_match(&mut m) || m.get::<[u8; 7]>(game_addr(NAMES_SITE.0)) != Some(NAMES_SITE.1) {
            return None;
        }
        let pieces = read_pieces(&mut m)?;
        let mut anatomical = AnatomicalPool::default();
        for (&hash, &rec) in &pieces {
            if TEMPLATES.contains(&hash) {
                continue;
            }
            let kind = kind_of(&mut m, &pieces, rec);
            let is_nipple = matches!(kind, KIND_BODY_NIPPLES | KIND_BODY_NIPPLES_2);
            let is_genital = matches!(kind, KIND_BODY_GENITALS | KIND_BODY_GENITALS_2);
            if is_nipple || is_genital {
                if is_nipple {
                    anatomical.nipple_hashes.insert(hash);
                } else {
                    anatomical.genital_hashes.insert(hash);
                }
                if let Some(variant) = first_valid_variant(&mut m, rec) {
                    if let Some(name) = lookup_name(&mut m, hash) {
                        let item = Item { hash, variant };
                        match (is_nipple, parse_piece_gender(&name)) {
                            (true, Some(true)) => anatomical.female_nipples.push(item),
                            (true, Some(false)) => anatomical.male_nipples.push(item),
                            (false, Some(true)) => anatomical.female_genitals.push(item),
                            (false, Some(false)) => anatomical.male_genitals.push(item),
                            _ => {}
                        }
                    }
                }
            }
        }
        Some(anatomical)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_classification_granular_and_excludes_body_and_anchors() {
        assert_eq!(slot_for_kind(KIND_JACKETS, false), Some(ClothingSlot::Outerwear));
        assert_eq!(slot_for_kind(KIND_COATS, false), Some(ClothingSlot::Outerwear));
        assert_eq!(slot_for_kind(KIND_SHIRTS, false), Some(ClothingSlot::Top));
        assert_eq!(slot_for_kind(KIND_HATS, false), Some(ClothingSlot::Headwear));
        assert_eq!(slot_for_kind(KIND_MASKS, false), Some(ClothingSlot::Masks));
        assert_eq!(slot_for_kind(KIND_SHADES, false), Some(ClothingSlot::Eyewear));
        assert_eq!(slot_for_kind(KIND_GLOVES, false), Some(ClothingSlot::Gloves));
        assert_eq!(slot_for_kind(KIND_NECKLACES, false), Some(ClothingSlot::Jewelry));
        assert_eq!(slot_for_kind(KIND_BACKPACKS, false), Some(ClothingSlot::Bags));
        assert_eq!(slot_for_kind(KIND_HEADPHONES, false), Some(ClothingSlot::Accessories));
        assert_eq!(slot_for_kind(KIND_PANTS, false), Some(ClothingSlot::Bottoms));
        assert_eq!(slot_for_kind(KIND_SHOES, false), Some(ClothingSlot::Shoes));
        assert_eq!(slot_for_kind(KIND_UNDIES, false), Some(ClothingSlot::Underwear));

        assert_eq!(slot_for_kind(KIND_JACKETS, true), None);
        assert_eq!(slot_for_kind(0xF833_735A, false), None); // pins
        assert_eq!(slot_for_kind(0x1B2A_E76C, false), None); // piercings
        assert_eq!(slot_for_kind(0x378A_D10C, false), None); // heads
        assert_eq!(slot_for_kind(0xDEAD_BEEF, false), None);
    }

    #[test]
    fn known_appearance_menu_anchor_hashes_are_permanently_excluded() {
        let mut idx = ClothingIndex::default();
        for &h in &KNOWN_ANCHOR_HASHES {
            idx.slots.insert(h, Some(ClothingSlot::Jewelry));
            assert_eq!(idx.slot_of(h, &BTreeSet::new()), None, "anchor {h:#x} must never be strippable");
        }
        assert_eq!(resident_anchor_for(TargetProfile::Jason).unwrap().hash, 0xBD78_0BCC);
        assert_eq!(resident_anchor_for(TargetProfile::Lucia).unwrap().hash, 0x71FA_0D78);
        assert_eq!(resident_anchor_for(TargetProfile::Npc), None);
    }

    #[test]
    fn piece_gender_parsing_handles_mr1_and_fr1() {
        assert_eq!(parse_piece_gender("bodygenitals_fr1_001_regular"), Some(true));
        assert_eq!(parse_piece_gender("bodygenitals_mr1_002_regular"), Some(false));
        assert_eq!(parse_piece_gender("bodynipples_generic"), None);
    }

    #[test]
    fn appearance_menu_custom_pieces_are_permanently_protected() {
        let txt = "AABBCCDD 11223344\n0xDEADBEEF 55667788\n# comment\n";
        let protected = parse_appearance_menu_pieces(txt);
        assert!(protected.contains(&0xAABB_CCDD));
        assert!(protected.contains(&0xDEAD_BEEF));

        let mut idx = ClothingIndex::default();
        idx.slots.insert(0xAABB_CCDD, Some(ClothingSlot::Accessories));
        idx.slots.insert(0x1122_3344, Some(ClothingSlot::Top));
        idx.protected_hashes = protected;

        let extra = BTreeSet::from([0x1122_3344]);
        assert_eq!(idx.slot_of(0xAABB_CCDD, &BTreeSet::new()), None);
        assert_eq!(idx.slot_of(0x1122_3344, &BTreeSet::new()), Some(ClothingSlot::Top));
        assert_eq!(idx.slot_of(0x1122_3344, &extra), None);
    }
}
