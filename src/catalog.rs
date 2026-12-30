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

use crate::config::{ClothingSlot, Rng, TargetProfile};

/// GTA VI's standard base variant hash (`USUAL_VARIANT` in Appearance Menu).
pub const USUAL_VARIANT: u32 = 0x44E2_1C90;

/// Guaranteed resident adult anatomical base items in GTA VI 1.0.2.1:
/// always loaded & whitelisted in base game saves so adult NPC anatomy never
/// fails with an empty pool or unwearable catalog hash.
pub const BASE_FEMALE_NIPPLES: Item = Item {
    hash: 0xC4A5_0FF5, // Lucia / fr1 base nipples (`bodynipples`)
    variant: USUAL_VARIANT,
};
pub const BASE_FEMALE_GENITALS: Item = Item {
    hash: 0x5BA5_864B, // Lucia / fr1 base vulva (`bodygenitals2`)
    variant: USUAL_VARIANT,
};
pub const BASE_MALE_GENITALS: Item = Item {
    hash: 0x7D49_E472, // Jason / mr1 penis (`bodygenitals` — sole retained mr1 shape on 1.0.2.1)
    variant: USUAL_VARIANT,
};

/// Known native adult female nipple hashes (always recognized as existing nipples).
const KNOWN_FEMALE_NIPPLE_HASHES: [u32; 6] = [
    0xC4A5_0FF5, // Lucia
    0x768F_20FB, // Mandy / light
    0xC4F3_ABEA, // Vicki
    0x42D6_759A, // Deep brown
    0xC132_81A0, // Olive
    0x1E03_60B1, // Fair
];

/// Known native adult genital hashes (always recognized as existing genitals).
const KNOWN_GENITAL_HASHES: [u32; 7] = [
    0x5BA5_864B, // Lucia / fr1 vulva
    0x1EE1_EFB2, // Mandy / light vulva
    0x0D0F_4C0D, // Vicki vulva
    0xCDA1_A082, // Deep brown vulva
    0x2B55_A578, // Olive vulva
    0xF4E0_C036, // Fair vulva
    0x7D49_E472, // Jason / mr1 penis
];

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
const KIND_SWEATERS: u32 = 0x1F46_FAEE;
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
const KIND_DRESSES: u32 = 0xA292_6F9B;
const KIND_FULLBODY: u32 = 0xAC82_AD6B;
const KIND_BODYSUIT: u32 = 0x9088_52AF;
const KIND_BODYSUITS: u32 = 0xF2A8_5059;
const KIND_JUMPSUITS: u32 = 0x8024_7D56;
const KIND_OVERALLS: u32 = 0xA90A_E93C;
const KIND_ROMPERS: u32 = 0xBCFE_AD6C;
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
const KIND_GLASSES: u32 = 0x05CB_9F45;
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
const KIND_BAGS_ALT: u32 = 0x6BC9_3976;
const KIND_LOOT_BAG: u32 = 0x9EE0_C21A;
const KIND_LOOT_PARACHUTE: u32 = 0x5138_5A91;
const KIND_BAGSTRAPS: u32 = 0x36F7_8B53;

// Accessories / Gear
const KIND_HEADPHONES: u32 = 0xBCC9_A791;
const KIND_EARBUDS: u32 = 0x45A9_7776;
const KIND_HEADPHONES_OVER: u32 = 0xB2AD_C02D;
const KIND_EARPIECES: u32 = 0xA6AD_4665;
const KIND_SCARVES: u32 = 0x2A22_B906;
const KIND_BELTS: u32 = 0xA6D1_34C6;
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
        | KIND_SWEATERS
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
        | KIND_DRESSES
        | KIND_FULLBODY
        | KIND_BODYSUIT
        | KIND_BODYSUITS
        | KIND_JUMPSUITS
        | KIND_OVERALLS
        | KIND_ROMPERS
        | KIND_COSTUME
        | KIND_SWIMSUIT
        | KIND_APRONS
        | KIND_TOWEL => Some(ClothingSlot::Top),

        KIND_HATS | KIND_HELMETS | KIND_BANDANAS | KIND_WIGS => Some(ClothingSlot::Headwear),

        KIND_MASKS | KIND_WRAPS => Some(ClothingSlot::Masks),

        KIND_SHADES | KIND_SPECS | KIND_GLASSES | KIND_GOGGLES => Some(ClothingSlot::Eyewear),

        KIND_GLOVES => Some(ClothingSlot::Gloves),

        KIND_WATCHES
        | KIND_BRACELETS
        | KIND_BRACELETLEFT
        | KIND_NECKLACES
        | KIND_RINGS
        | KIND_BODYCHAINS
        | KIND_ANKLETS => Some(ClothingSlot::Jewelry),

        KIND_BACKPACKS | KIND_BAGS_ALT | KIND_LOOT_BAG | KIND_LOOT_PARACHUTE | KIND_BAGSTRAPS => {
            Some(ClothingSlot::Bags)
        }

        KIND_HEADPHONES
        | KIND_EARBUDS
        | KIND_HEADPHONES_OVER
        | KIND_EARPIECES
        | KIND_SCARVES
        | KIND_BELTS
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

/// Which body regions a clothing kind covers (used to know accurately when stripping a
/// garment — including jackets, shirts, bras, dresses, jumpsuits, swimsuits, pants, or
/// underwear — actually exposes an adult NPC's chest or lower body).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BodyCoverage {
    pub chest: bool,
    pub lower: bool,
}

impl BodyCoverage {
    pub const fn union(self, other: Self) -> Self {
        Self {
            chest: self.chest || other.chest,
            lower: self.lower || other.lower,
        }
    }
}

/// Returns which body regions `kind_hash` covers.
pub const fn body_coverage_for_kind(kind_hash: u32) -> BodyCoverage {
    let chest = matches!(
        kind_hash,
        KIND_JACKETS
            | KIND_GILETS
            | KIND_HOODIES
            | KIND_SWEATSHIRTS
            | KIND_SWEATERS
            | KIND_VESTS
            | KIND_COATS
            | KIND_CAPE
            | KIND_SHIRTS
            | KIND_TSHIRTS
            | KIND_TSHIRT
            | KIND_TANKTOPS
            | KIND_BASETOPS
            | KIND_BODICE
            | KIND_DRESS
            | KIND_DRESSES
            | KIND_FULLBODY
            | KIND_BODYSUIT
            | KIND_BODYSUITS
            | KIND_JUMPSUITS
            | KIND_OVERALLS
            | KIND_ROMPERS
            | KIND_COSTUME
            | KIND_SWIMSUIT
            | KIND_APRONS
            | KIND_TOWEL
            | KIND_BRAS
            | KIND_LINGERIE
    );
    let lower = matches!(
        kind_hash,
        KIND_PANTS
            | KIND_SHORTS
            | KIND_SKIRTS
            | KIND_BASEBOTTOMS
            | KIND_DRESS
            | KIND_DRESSES
            | KIND_FULLBODY
            | KIND_BODYSUIT
            | KIND_BODYSUITS
            | KIND_JUMPSUITS
            | KIND_OVERALLS
            | KIND_ROMPERS
            | KIND_COSTUME
            | KIND_SWIMSUIT
            | KIND_TOWEL
            | KIND_UNDIES
            | KIND_LINGERIE
    );
    BodyCoverage { chest, lower }
}

/// Infers skeleton gender (`Some(true)` = female `_fr1_`, `Some(false)` = male `_mr1_`)
/// from a GTA VI piece name.
#[cfg(test)]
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

/// Native RAGE9 gender-sorted anatomical detail pieces (`bodynipples` / `bodygenitals` /
/// `bodygenitals2`) discovered directly by kind hash from the live game catalog — zero
/// dependency on the `NAMES` table (where body parts are mostly unnamed) and always seeded
/// with the verified guaranteed-resident 1.0.2.1 base pieces.
#[derive(Clone, Debug, Default)]
pub struct AnatomicalPool {
    pub female_nipples: Vec<Item>,
    pub female_genitals: Vec<Item>,
    pub male_genitals: Vec<Item>,
    pub nipple_hashes: BTreeSet<u32>,
    pub genital_hashes: BTreeSet<u32>,
}

impl AnatomicalPool {
    /// Returns a pool pre-seeded with the verified guaranteed-resident adult base pieces so
    /// NPC anatomy ALWAYS has working candidates even when no extra packs are streamed.
    pub fn with_guaranteed_defaults() -> Self {
        let mut pool = Self::default();
        pool.ensure_guaranteed_defaults();
        pool
    }

    pub fn ensure_guaranteed_defaults(&mut self) {
        for &h in &KNOWN_FEMALE_NIPPLE_HASHES {
            self.nipple_hashes.insert(h);
        }
        for &h in &KNOWN_GENITAL_HASHES {
            self.genital_hashes.insert(h);
        }
        if !self.female_nipples.iter().any(|i| i.hash == BASE_FEMALE_NIPPLES.hash) {
            self.female_nipples.insert(0, BASE_FEMALE_NIPPLES);
        }
        if !self.female_genitals.iter().any(|i| i.hash == BASE_FEMALE_GENITALS.hash) {
            self.female_genitals.insert(0, BASE_FEMALE_GENITALS);
        }
        if !self.male_genitals.iter().any(|i| i.hash == BASE_MALE_GENITALS.hash) {
            self.male_genitals.insert(0, BASE_MALE_GENITALS);
        }
    }
}

/// Planned anatomical adjustments for a newly stripped adult NPC.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AnatomyPlan {
    /// Already-worn anatomical piece hashes currently hidden with `0` or `DETAIL_HIDE_STYLE`
    /// (`0x6E40_CCF6`) that should be switched to `USUAL_VARIANT` (`0x44E2_1C90`).
    pub unhide_hashes: Vec<u32>,
    /// New anatomical items to attach as `(preferred, guaranteed_fallback)` pairs.
    pub add_items: Vec<(Item, Item)>,
}

impl AnatomyPlan {
    pub fn is_empty(&self) -> bool {
        self.unhide_hashes.is_empty() && self.add_items.is_empty()
    }
}

/// Computes which anatomical pieces to unhide or attach when a garment with `removed_cov` is
/// stripped from an adult NPC, leaving `remaining_items` (with aggregate `remaining_cov`).
///
/// - Only acts on regions that just became bare (`removed_cov && !remaining_cov`).
/// - Handles single-region strips (shirt, bra, pants, undies, jacket-only) AND multi-region
///   full-body strips (dress, bodysuit, jumpsuit, swimsuit, lingerie) in one atomic plan.
/// - Unhides already-worn anatomical pieces carrying `0` or `DETAIL_HIDE_STYLE` (`0x6E40_CCF6`).
/// - Always pairs any catalog candidate with the verified guaranteed-resident base fallback.
pub fn plan_npc_anatomy(
    is_female: bool,
    removed_cov: BodyCoverage,
    remaining_cov: BodyCoverage,
    remaining_items: &[Item],
    pool: &AnatomicalPool,
    rng: &mut Rng,
) -> AnatomyPlan {
    let mut plan = AnatomyPlan::default();
    let chest_exposed = removed_cov.chest && !remaining_cov.chest;
    let lower_exposed = removed_cov.lower && !remaining_cov.lower;

    // Female chest exposure -> female nipples (`bodynipples` / `bodynipples2`).
    // Male `bodyuppers` meshes already include native nipples.
    if chest_exposed && is_female {
        let worn_nipple = remaining_items
            .iter()
            .find(|it| pool.nipple_hashes.contains(&it.hash));
        match worn_nipple {
            Some(it) if it.variant == 0 || it.variant == DETAIL_HIDE_STYLE => {
                plan.unhide_hashes.push(it.hash);
            }
            Some(_) => {}
            None => {
                let preferred = if pool.female_nipples.is_empty() {
                    BASE_FEMALE_NIPPLES
                } else {
                    pool.female_nipples[rng.next_usize(pool.female_nipples.len())]
                };
                plan.add_items.push((preferred, BASE_FEMALE_NIPPLES));
            }
        }
    }

    // Lower-body exposure -> gender-matched genitals (`bodygenitals2` female / `bodygenitals` male).
    if lower_exposed {
        let worn_genital = remaining_items
            .iter()
            .find(|it| pool.genital_hashes.contains(&it.hash));
        match worn_genital {
            Some(it) if it.variant == 0 || it.variant == DETAIL_HIDE_STYLE => {
                plan.unhide_hashes.push(it.hash);
            }
            Some(_) => {}
            None => {
                if is_female {
                    let preferred = if pool.female_genitals.is_empty() {
                        BASE_FEMALE_GENITALS
                    } else {
                        pool.female_genitals[rng.next_usize(pool.female_genitals.len())]
                    };
                    plan.add_items.push((preferred, BASE_FEMALE_GENITALS));
                } else {
                    let preferred = if pool.male_genitals.is_empty() {
                        BASE_MALE_GENITALS
                    } else {
                        pool.male_genitals[rng.next_usize(pool.male_genitals.len())]
                    };
                    plan.add_items.push((preferred, BASE_MALE_GENITALS));
                }
            }
        }
    }

    plan
}

/// Cached mapping of clothing item hash -> `Option<(ClothingSlot, kind_hash)>`,
/// plus permanently excluded anchor/custom piece hashes, cached `KINDS` table
/// for O(1) on-demand resolution of dynamically streamed NPC clothing items,
/// and the native adult anatomical detail pool.
#[derive(Default)]
pub struct ClothingIndex {
    slots: BTreeMap<u32, Option<(ClothingSlot, u32)>>,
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
        self.lookup_entry(item_hash).map(|(slot, _)| slot)
    }

    /// Returns which body regions (`chest`, `lower`) `item_hash` covers, even if the item
    /// is disabled/excluded from stripping (so e.g. remaining underwear still registers as
    /// covering the chest or lower body).
    pub fn coverage_of(&mut self, item_hash: u32) -> BodyCoverage {
        match self.lookup_entry(item_hash) {
            Some((_, kind)) => body_coverage_for_kind(kind),
            None => BodyCoverage::default(),
        }
    }

    fn lookup_entry(&mut self, item_hash: u32) -> Option<(ClothingSlot, u32)> {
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
            self.slots = map.into_iter().map(|(h, sk)| (h, Some(sk))).collect();
            self.protected_hashes = protected;
            self.loaded = true;
            return true;
        }
        false
    }

    /// Lazily populates `anatomical` ONLY when `npc_anatomical_details` is enabled and needed.
    /// Always guarantees the verified resident adult base items are available even if no extra
    /// packs are loaded in `PIECES`.
    #[cfg(not(test))]
    pub fn ensure_anatomical_loaded(&mut self) {
        if self.anatomical_loaded {
            return;
        }
        self.anatomical_loaded = true;
        let pool = game_tables::read_anatomical_pool()
            .unwrap_or_else(AnatomicalPool::with_guaranteed_defaults);
        viper::log!(
            "combat-clothing-damage: loaded native anatomical pool F_nip:{} F_gen:{} M_gen:{}",
            pool.female_nipples.len(),
            pool.female_genitals.len(),
            pool.male_genitals.len(),
        );
        self.anatomical = pool;
    }

    #[cfg(test)]
    pub fn ensure_anatomical_loaded(&mut self) {
        if !self.anatomical_loaded {
            self.anatomical_loaded = true;
            self.anatomical.ensure_guaranteed_defaults();
        }
    }

    #[cfg(test)]
    pub fn ensure_loaded(&mut self) -> bool {
        self.loaded
    }
}

/// Returns `Some(true)` for a verified adult female ped, `Some(false)` for a verified
/// adult male ped, and `None` for any child, animal, or unrecognized rig.
/// Reads `entity::ARCHETYPE` (`CPed + 0x20`) directly (hook-proof, zero-call) with
/// `GET_ARCHETYPE_FROM_HASH` fallback.
#[cfg(not(test))]
pub fn ped_adult_gender_of(entity_addr: usize, model: viper::Model) -> Option<bool> {
    game_tables::ped_adult_gender_of(entity_addr, model.hash())
}

#[cfg(test)]
pub fn ped_adult_gender_of(_entity_addr: usize, _model: viper::Model) -> Option<bool> {
    None
}

/// Batch-whitelists any story/nude-tagged items via RAGE9's official `HAS_STYLE` -> `NEEDS` ->
/// `ALLOW` under `OUTFIT_LOCK` (exact same 5-site check as Appearance Menu & Outfit Tools).
/// Zero inline hooks, zero code patching, called lazily only when building an outfit.
#[cfg(not(test))]
pub fn allow_items_batched(items: &[Item]) -> usize {
    game_tables::allow_items_batched(items)
}

#[cfg(test)]
pub fn allow_items_batched(_items: &[Item]) -> usize {
    0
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
    use alloc::vec::Vec;
    use viper::appearance::Item;
    use viper_rt::engine::rd;
    use viper_rt::layout::game as cmd;
    use viper_rt::link::game_addr;
    use viper_rt::sys;

    use super::{
        slot_for_kind, AnatomicalPool, ClothingSlot, BASE_MALE_GENITALS, DETAIL_HIDE_STYLE,
        KIND_BODY_GENITALS, KIND_BODY_GENITALS_2, KIND_BODY_NIPPLES, KIND_BODY_NIPPLES_2,
        USUAL_VARIANT,
    };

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

    /// Verified `Archetype* (u64 model, u32* id, u8 0)` fallback function site.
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

    /// Story/nude-tag whitelist sites (same verified 5 sites as Appearance Menu `fast.rs` and
    /// Outfit Tools `shared.rs`; checked lazily only when whitelisting items).
    const HAS_STYLE: (u32, [u8; 16]) = (
        0x03E4_7940,
        [
            0x56, 0x53, 0x48, 0x83, 0xec, 0x28, 0x44, 0x89, 0xc6, 0x89, 0xcb, 0xe8, 0x60, 0xe6,
            0x21, 0xfc,
        ],
    );
    const NEEDS: (u32, [u8; 16]) = (
        0x03E4_9960,
        [
            0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x20, 0x89, 0xd6, 0x89, 0xca, 0x44, 0x89, 0xc3,
            0x44, 0x89,
        ],
    );
    const NEEDED_ID: usize = 8;
    const ALLOW: (u32, [u8; 16]) = (
        0x0277_6A40,
        [
            0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x20, 0x48, 0x8b, 0x05,
            0x8e, 0x2a,
        ],
    );
    const ENTER: (u32, [u8; 16]) = (
        0x0000_4B40,
        [
            0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xec, 0x28, 0x8b, 0x69,
            0x1c, 0x48,
        ],
    );
    const LEAVE: (u32, [u8; 16]) = (
        0x04D9_DAB0,
        [
            0x48, 0x8b, 0x01, 0xff, 0x49, 0x10, 0x75, 0x2a, 0x49, 0xb8, 0x00, 0x00, 0x00, 0x00,
            0xff, 0xff,
        ],
    );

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

    fn code_is(m: &mut Mem, site: (u32, [u8; 16])) -> bool {
        m.get::<[u8; 16]>(game_addr(site.0)) == Some(site.1)
    }

    fn adult_gender_from_arch(m: &mut Mem, arch: usize) -> Option<bool> {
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

    pub fn ped_adult_gender_of(entity_addr: usize, model_hash: u64) -> Option<bool> {
        let mut m = Mem::default();
        // Fast, hook-proof primary path: read `CBaseModelInfo*` directly from `CPed + 0x20`.
        if entity_addr != 0 {
            if let Some(arch) = m.get::<usize>(entity_addr + cmd::entity::ARCHETYPE) {
                if let Some(gender) = adult_gender_from_arch(&mut m, arch) {
                    return Some(gender);
                }
            }
        }
        // Fallback: `GET_ARCHETYPE_FROM_HASH`.
        if !code_is(&mut m, ARCHETYPE) {
            return None;
        }
        let mut id = 0u32;
        // SAFETY: function prologue verified; read-only hash lookup.
        let f: extern "C" fn(u64, *mut u32, u8) -> usize =
            unsafe { core::mem::transmute(game_addr(ARCHETYPE.0)) };
        let arch = f(model_hash, &mut id, 0);
        adult_gender_from_arch(&mut m, arch)
    }

    pub fn allow_items_batched(items: &[Item]) -> usize {
        if items.is_empty() {
            return 0;
        }
        let mut m = Mem::default();
        if ![HAS_STYLE, NEEDS, ALLOW, ENTER, LEAVE]
            .iter()
            .all(|&site| code_is(&mut m, site))
        {
            return 0;
        }
        // SAFETY: first bytes of all five functions were verified above.
        // Filter with lock-free `has_style` first, then acquire `OUTFIT_LOCK` at most once.
        unsafe {
            let has_style: extern "C" fn(u32, u32, u32) -> bool =
                core::mem::transmute(game_addr(HAS_STYLE.0));
            let styled: Vec<Item> = items
                .iter()
                .copied()
                .filter(|i| has_style(0, i.hash, i.variant))
                .collect();
            if styled.is_empty() {
                return 0;
            }
            let needs: extern "C" fn(u32, u32, u32) -> usize =
                core::mem::transmute(game_addr(NEEDS.0));
            let allow: extern "C" fn(u64) = core::mem::transmute(game_addr(ALLOW.0));
            let enter: extern "C" fn(usize) = core::mem::transmute(game_addr(ENTER.0));
            let leave: extern "C" fn(usize) = core::mem::transmute(game_addr(LEAVE.0));
            let lock = game_addr(cmd::OUTFIT_LOCK);
            enter(lock);
            for i in &styled {
                let tag = needs(i.hash, i.variant, 0);
                let id = if tag == 0 {
                    0
                } else {
                    (tag as *const u8)
                        .add(NEEDED_ID)
                        .cast::<u64>()
                        .read_unaligned()
                };
                if id != 0 {
                    allow(id);
                }
            }
            leave(lock);
            styled.len()
        }
    }

    /// Collects all valid non-placeholder variants on a piece, walking `PARENT` inheritance
    /// (same kind first, then inherited fallback) so inherited `USUAL_VARIANT` is never missed.
    fn collect_valid_variants(m: &mut Mem, pieces: &BTreeMap<u32, usize>, rec: usize) -> Vec<u32> {
        let mut own = Vec::new();
        let mut inherited = Vec::new();
        let root_kind = kind_of(m, pieces, rec);
        let mut at = Some(rec);
        for _ in 0..8 {
            let Some(r) = at else { break };
            let target = if kind_of(m, pieces, r) == root_kind {
                &mut own
            } else {
                &mut inherited
            };
            let n = m.get::<u32>(r + VARIANT_COUNT).unwrap_or(0) as usize;
            let p = m.get::<usize>(r + VARIANTS).unwrap_or(0);
            if n > 0 && n <= 256 && p != 0 {
                for i in 0..n {
                    let Some(v) = m.get::<u32>(p + i * VARIANT_SIZE) else { break };
                    if v != 0 && v != DETAIL_HIDE_STYLE && !target.contains(&v) {
                        target.push(v);
                    }
                }
            }
            at = m
                .get::<u32>(r + PARENT)
                .filter(|&h| h != 0)
                .and_then(|h| pieces.get(&h).copied());
        }
        if own.is_empty() {
            own = inherited;
        }
        if own.is_empty() {
            own.push(USUAL_VARIANT);
        } else if let Some(pos) = own.iter().position(|&v| v == USUAL_VARIANT) {
            own.remove(pos);
            own.insert(0, USUAL_VARIANT);
        }
        own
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

    pub fn lookup_live_piece_slot(
        kinds: &BTreeMap<u32, bool>,
        mut hash: u32,
    ) -> Option<(ClothingSlot, u32)> {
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
                return slot_for_kind(kind, kept).map(|slot| (slot, kind));
            }
            hash = m.get::<u32>(rec + PARENT).filter(|&h| h != 0)?;
        }
        None
    }

    pub fn read_game_clothing_slots() -> Option<(BTreeMap<u32, bool>, BTreeMap<u32, (ClothingSlot, u32)>)> {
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
                out.insert(hash, (slot, kind));
            }
        }
        (!out.is_empty()).then_some((kinds, out))
    }

    /// Discovers adult anatomical pieces directly from `PIECES` by their RAGE9 kind hash:
    /// - `KIND_BODY_NIPPLES` / `KIND_BODY_NIPPLES_2`: female nipples
    /// - `KIND_BODY_GENITALS_2`: female vulva
    /// - `KIND_BODY_GENITALS`: male penis (all hashes recorded in `genital_hashes`, while only
    ///   verified-wearable `0x7D49_E472` variants are queued for equipping so the engine never
    ///   drops unwearable `mr1` shapes)
    ///
    /// Zero `NAMES` table reads; always includes guaranteed-resident base fallbacks.
    pub fn read_anatomical_pool() -> Option<AnatomicalPool> {
        let mut m = Mem::default();
        if !sites_match(&mut m) {
            return None;
        }
        let pieces = read_pieces(&mut m)?;
        let mut anatomical = AnatomicalPool::with_guaranteed_defaults();
        for (&hash, &rec) in &pieces {
            if TEMPLATES.contains(&hash) {
                continue;
            }
            let kind = kind_of(&mut m, &pieces, rec);
            match kind {
                KIND_BODY_NIPPLES | KIND_BODY_NIPPLES_2 => {
                    anatomical.nipple_hashes.insert(hash);
                    let variants = collect_valid_variants(&mut m, &pieces, rec);
                    let variant = variants.first().copied().unwrap_or(USUAL_VARIANT);
                    let item = Item { hash, variant };
                    if !anatomical.female_nipples.iter().any(|i| i.hash == hash) {
                        anatomical.female_nipples.push(item);
                    }
                }
                KIND_BODY_GENITALS_2 => {
                    anatomical.genital_hashes.insert(hash);
                    let variants = collect_valid_variants(&mut m, &pieces, rec);
                    let variant = variants.first().copied().unwrap_or(USUAL_VARIANT);
                    let item = Item { hash, variant };
                    if !anatomical.female_genitals.iter().any(|i| i.hash == hash) {
                        anatomical.female_genitals.push(item);
                    }
                }
                KIND_BODY_GENITALS => {
                    anatomical.genital_hashes.insert(hash);
                    if hash == BASE_MALE_GENITALS.hash {
                        for variant in collect_valid_variants(&mut m, &pieces, rec) {
                            let item = Item { hash, variant };
                            if !anatomical.male_genitals.contains(&item) {
                                anatomical.male_genitals.push(item);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        anatomical.ensure_guaranteed_defaults();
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
        assert_eq!(slot_for_kind(KIND_SWEATERS, false), Some(ClothingSlot::Outerwear));
        assert_eq!(slot_for_kind(KIND_SHIRTS, false), Some(ClothingSlot::Top));
        assert_eq!(slot_for_kind(KIND_DRESSES, false), Some(ClothingSlot::Top));
        assert_eq!(slot_for_kind(KIND_JUMPSUITS, false), Some(ClothingSlot::Top));
        assert_eq!(slot_for_kind(KIND_HATS, false), Some(ClothingSlot::Headwear));
        assert_eq!(slot_for_kind(KIND_MASKS, false), Some(ClothingSlot::Masks));
        assert_eq!(slot_for_kind(KIND_SHADES, false), Some(ClothingSlot::Eyewear));
        assert_eq!(slot_for_kind(KIND_GLASSES, false), Some(ClothingSlot::Eyewear));
        assert_eq!(slot_for_kind(KIND_GLOVES, false), Some(ClothingSlot::Gloves));
        assert_eq!(slot_for_kind(KIND_NECKLACES, false), Some(ClothingSlot::Jewelry));
        assert_eq!(slot_for_kind(KIND_BACKPACKS, false), Some(ClothingSlot::Bags));
        assert_eq!(slot_for_kind(KIND_BAGS_ALT, false), Some(ClothingSlot::Bags));
        assert_eq!(slot_for_kind(KIND_HEADPHONES, false), Some(ClothingSlot::Accessories));
        assert_eq!(slot_for_kind(KIND_BELTS, false), Some(ClothingSlot::Accessories));
        assert_eq!(slot_for_kind(KIND_SCARVES, false), Some(ClothingSlot::Accessories));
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
            idx.slots.insert(h, Some((ClothingSlot::Jewelry, KIND_BRACELETS)));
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
        idx.slots.insert(0xAABB_CCDD, Some((ClothingSlot::Accessories, KIND_HEADPHONES)));
        idx.slots.insert(0x1122_3344, Some((ClothingSlot::Top, KIND_SHIRTS)));
        idx.protected_hashes = protected;

        let extra = BTreeSet::from([0x1122_3344]);
        assert_eq!(idx.slot_of(0xAABB_CCDD, &BTreeSet::new()), None);
        assert_eq!(idx.slot_of(0x1122_3344, &BTreeSet::new()), Some(ClothingSlot::Top));
        assert_eq!(idx.slot_of(0x1122_3344, &extra), None);
    }

    #[test]
    fn npc_anatomy_plan_handles_bra_dress_pants_male_and_hidden_variants() {
        let pool = AnatomicalPool::with_guaranteed_defaults();
        let mut rng = Rng::new(99);

        // 1. Female shirt stripped while bra remains -> chest still covered, no anatomy yet.
        let plan = plan_npc_anatomy(
            true,
            body_coverage_for_kind(KIND_SHIRTS),
            body_coverage_for_kind(KIND_BRAS),
            &[],
            &pool,
            &mut rng,
        );
        assert!(plan.is_empty());

        // 2. Female bra stripped with nothing else on chest -> attaches female nipples!
        let plan = plan_npc_anatomy(
            true,
            body_coverage_for_kind(KIND_BRAS),
            body_coverage_for_kind(KIND_PANTS),
            &[],
            &pool,
            &mut rng,
        );
        assert_eq!(plan.add_items, alloc::vec![(BASE_FEMALE_NIPPLES, BASE_FEMALE_NIPPLES)]);

        // 3. Female dress stripped with no underwear -> exposes BOTH chest & lower atomically!
        let plan = plan_npc_anatomy(
            true,
            body_coverage_for_kind(KIND_DRESS),
            BodyCoverage::default(),
            &[],
            &pool,
            &mut rng,
        );
        assert_eq!(
            plan.add_items,
            alloc::vec![
                (BASE_FEMALE_NIPPLES, BASE_FEMALE_NIPPLES),
                (BASE_FEMALE_GENITALS, BASE_FEMALE_GENITALS),
            ]
        );

        // 4. Male pants stripped with no underwear -> attaches verified male penis;
        //    male shirt stripped -> no male nipples added (male bodyuppers already has them).
        let plan = plan_npc_anatomy(
            false,
            body_coverage_for_kind(KIND_PANTS),
            BodyCoverage::default(),
            &[],
            &pool,
            &mut rng,
        );
        assert_eq!(plan.add_items, alloc::vec![(BASE_MALE_GENITALS, BASE_MALE_GENITALS)]);
        let plan = plan_npc_anatomy(
            false,
            body_coverage_for_kind(KIND_SHIRTS),
            BodyCoverage::default(),
            &[],
            &pool,
            &mut rng,
        );
        assert!(plan.is_empty());

        // 5. Already-worn anatomical piece carrying DETAIL_HIDE_STYLE (0x6E40_CCF6) gets unhidden!
        let hidden_gen = Item { hash: BASE_FEMALE_GENITALS.hash, variant: DETAIL_HIDE_STYLE };
        let plan = plan_npc_anatomy(
            true,
            body_coverage_for_kind(KIND_UNDIES),
            BodyCoverage::default(),
            &[hidden_gen],
            &pool,
            &mut rng,
        );
        assert_eq!(plan.unhide_hashes, alloc::vec![BASE_FEMALE_GENITALS.hash]);
        assert!(plan.add_items.is_empty());

        // 6. Already-worn visible anatomical piece is left untouched.
        let plan = plan_npc_anatomy(
            true,
            body_coverage_for_kind(KIND_UNDIES),
            BodyCoverage::default(),
            &[BASE_FEMALE_GENITALS],
            &pool,
            &mut rng,
        );
        assert!(plan.is_empty());

        // 7. Extra catalog candidate pairs with the guaranteed base fallback.
        let mut custom_pool = AnatomicalPool::with_guaranteed_defaults();
        let extra_nip = Item { hash: 0x768F_20FB, variant: USUAL_VARIANT };
        custom_pool.female_nipples = alloc::vec![extra_nip];
        let plan = plan_npc_anatomy(
            true,
            body_coverage_for_kind(KIND_JACKETS),
            BodyCoverage::default(),
            &[],
            &custom_pool,
            &mut rng,
        );
        assert_eq!(plan.add_items, alloc::vec![(extra_nip, BASE_FEMALE_NIPPLES)]);

        // 8. `coverage_of` still detects remaining underwear even when excluded from stripping.
        let mut idx = ClothingIndex::default();
        idx.slots.insert(0x3333_0001, Some((ClothingSlot::Underwear, KIND_UNDIES)));
        idx.protected_hashes.insert(0x3333_0001);
        assert_eq!(idx.slot_of(0x3333_0001, &BTreeSet::new()), None);
        assert_eq!(idx.coverage_of(0x3333_0001), BodyCoverage { chest: false, lower: true });
    }
}
