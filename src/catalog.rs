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
#[cfg(not(test))]
pub use crate::skin_tone::{
    BARE_LOWER_TAG, GROUP_MALE_4TONE, GROUP_MALE_ALT, MODEL_FEMALE_4TONE, MODEL_MALE_4TONE,
};
#[cfg(test)]
pub use crate::skin_tone::{GROUP_MALE_4TONE, GROUP_MALE_ALT};
pub use crate::skin_tone::{
    areola_for_nipples, detect_female_skin_tone, detect_male_skin_tone, is_bare_lower_tagged,
    set_group_for_piece, MaleSkinTone, ToneSource, GROUP_FEMALE_4TONE, KNOWN_AREOLA_HASHES,
    MALE_PENIS_ALT_VARIANT,
};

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

/// Known native adult genital hashes (always recognized as existing genitals, including all
/// ambient `fr1` female lower layers + all 5 `mr1` male penis tones + Lucia/Jason base pieces).
const KNOWN_GENITAL_HASHES: [u32; 34] = [
    0x5BA5_864B, // Lucia / fr1 base vulva
    0x1EE1_EFB2, // Light / Caucasian vulva A (0x90E5_D421)
    0x2DD2_4E78, // Light / Caucasian vulva B (0x90E5_D421)
    0x3072_4411, // Light fr1 vulva C
    0x23A5_A359, // Light fr1 vulva D
    0x4916_B136, // Light fr1 vulva E
    0x8501_1F05, // Light fr1 vulva F
    0x65F9_AF47, // Light fr1 vulva G
    0x1FC6_D0F8, // Light fr1 vulva H
    0x4F8D_8B9F, // Light fr1 vulva I
    0x692A_EB3F, // Light fr1 vulva J
    0x8407_A71F, // Light fr1 vulva K
    0xE1C5_99B3, // Light fr1 vulva L
    0xF5C7_C79E, // Light fr1 vulva M
    0x0D0F_4C0D, // Pale / Vicki vulva
    0x2B55_A578, // Olive / Latina vulva A (0x90E5_D421)
    0xD292_A2E0, // Olive / Latina vulva B
    0x879F_F23D, // Olive / Latina vulva C
    0x6C3F_B0D3, // Olive / Latina vulva D
    0xD187_453A, // Olive / Latina vulva E
    0xE915_F978, // Olive / Latina vulva F
    0xD339_AC66, // Olive / Latina vulva G
    0xCDA1_A082, // Deep brown / Black vulva A (0x90E5_D421)
    0xC845_2B46, // Deep brown / Black vulva B
    0xE427_873B, // Deep brown / Black vulva C
    0x0BA2_7B3E, // Deep brown / Black vulva D
    0xD522_4500, // Deep brown / Black vulva E
    0xF92B_5650, // Deep brown / Black vulva F
    0xF4E0_C036, // Fair / Asian vulva A (0x90E5_D421)
    0x4B78_FC1D, // Fair / Asian vulva B
    0x7D49_E472, // Jason / mr1 base penis
    0x0E67_5C06, // mr1 penis Pale (0x3333_5AD2)
    0xF0B4_20A0, // mr1 penis Light-Med (0x3333_5AD2)
    0x1D30_F999, // mr1 penis Tan/Olive (0x3333_5AD2)
];

/// Deep brown male penis hash (`0x3333_5AD2`), also recognized as an existing genital.
const MALE_DEEP_BROWN_GENITALS: u32 = 0x557E_EA34;

/// Comparison result between a live game function prologue and expected 1.0.2.1 bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrologueMatch {
    /// Identical byte for byte.
    Exact,
    /// Starts with another mod/runner's detour jump (`E9 rel32` or `FF 25 abs64`) + optional
    /// `0xCC`/`0x90` padding, with every remaining byte in the verified window matching 1.0.2.1
    /// (e.g. LMB 0.9.1 / third-party mods hooking `sysCritSec_Lock` at `0x0000_4B40`).
    Hooked,
    /// Genuine mismatch at the given byte offset.
    Mismatch(usize),
}

/// Verifies a live function's prologue against expected 1.0.2.1 bytes, tolerating standard
/// `E9 rel32` (5 B) or `FF 25` (14 B) inline detours followed by `0xCC`/`0x90` padding as long
/// as at least 4 trailing bytes in the window match identically.
pub fn check_prologue(live: &[u8], want: &[u8]) -> PrologueMatch {
    if live.len() != want.len() || live.is_empty() {
        return PrologueMatch::Mismatch(0);
    }
    if live == want {
        return PrologueMatch::Exact;
    }
    let jump_len = if live[0] == 0xE9 {
        5
    } else if live.len() >= 14 && live[0] == 0xFF && live[1] == 0x25 {
        14
    } else {
        0
    };
    if jump_len > 0 && jump_len < live.len() {
        let mut k = jump_len;
        let max_pad = live.len().min(24);
        while k < max_pad && matches!(live[k], 0xCC | 0x90) {
            k += 1;
        }
        // Require at least 4 intact trailing bytes to be certain we're on the right build.
        if live.len().saturating_sub(k) >= 4 && live[k..] == want[k..] {
            return PrologueMatch::Hooked;
        }
    }
    let first = (0..live.len()).find(|&i| live[i] != want[i]).unwrap_or(0);
    PrologueMatch::Mismatch(first)
}

/// Verified Appearance Menu v2.1.0 / `bbc-mods` resident anchor accessory hashes.
/// Permanently excluded from combat clothing damage so we NEVER strip another mod's
/// (or our own) anti-outfit-reset anchor — even when `Jewelry` is enabled.
pub const KNOWN_ANCHOR_HASHES: [u32; 5] = [
    0xBD78_0BCC, // braceletbangle_mr1_002_large_ws00_full (Jason, bbc-safe)
    0x3C0C_BB33, // ringssignet_mr1_002_regular_ws00_full (Jason)
    0x82F4_0164, // ringsassort_mr1_009_regular_ws00_full (Jason)
    0x71FA_0D78, // ankletsprison_fr1_000_large_ws00_full (Lucia, bbc-safe; restricted story anklet!)
    0x2416_B112, // ringsassort_fr1_004_regular_ws00_full (Lucia)
];

/// The two primary resident anchors injected by Combat Clothing Damage (`resident_anchor_for`).
pub const INJECTED_ANCHOR_HASHES: [u32; 2] = [
    0xBD78_0BCC, // Jason
    0x71FA_0D78, // Lucia (restricted story prison anklet -> blocks Wardrobe save if left on!)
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

// Coverage-only armor / swimwear / tights kinds (never stripped by armor-safety rules,
// or recognized for accurate chest/lower coverage so armored/tights NPCs aren't treated as bare).
const KIND_ARMOR_TORSO: u32 = 0xF8BB_65BE;
const KIND_ARMOR_LEG: u32 = 0x8E88_BCDE;
const KIND_BIKINI: u32 = 0x4629_D693;
const KIND_TIGHTS: u32 = 0x4217_F5C3;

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
    pub const fn any(self) -> bool {
        self.chest || self.lower
    }

    pub const fn union(self, other: Self) -> Self {
        Self {
            chest: self.chest || other.chest,
            lower: self.lower || other.lower,
        }
    }
}

/// Returns which body regions `kind_hash` covers (including non-strippable torso/leg armor,
/// bikinis, and tights so clothed/armored regions never prematurely trigger bare anatomy).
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
            | KIND_ARMOR_TORSO
            | KIND_BIKINI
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
            | KIND_ARMOR_LEG
            | KIND_BIKINI
            | KIND_TIGHTS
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
        self.genital_hashes.insert(MALE_DEEP_BROWN_GENITALS);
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

/// One anatomical slot addition with ordered skin-tone-matched candidates (tried first via
/// `OUTFIT_ADD_ITEM`), a guaranteed-resident fallback item, optional matching areola
/// (`SLOT_AREOLAS` `0x0458_B227`), and the set group needed for deferred tone upgrades if the
/// set group was still streaming on the first strip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnatomyAdd {
    /// Exact skin-tone-matched candidates in priority order (e.g. primary, close-tone alt,
    /// or `MALE_PENIS_ALT_VARIANT` `0x339E_BDBA` for males). Tried BEFORE `fallback`.
    pub preferred: Vec<Item>,
    /// Guaranteed-resident 1.0.2.1 base fallback (`BASE_FEMALE_NIPPLES`, `BASE_FEMALE_GENITALS`,
    /// or `BASE_MALE_GENITALS`), used only when every `preferred` candidate is refused by RAGE9.
    pub fallback: Item,
    /// When `true` and a `preferred` ambient female nipple succeeds, also attach its matching
    /// `SLOT_AREOLAS` (`0x0458_B227`) piece (unless `ped_has_areola` is already true).
    pub attach_areola: bool,
    /// Whether the ped already wears one of `KNOWN_AREOLA_HASHES`.
    pub ped_has_areola: bool,
    /// Primary outfit set group owning `preferred[0]` (used to trigger/poll deferred upgrades).
    pub set_group: Option<u32>,
}

impl AnatomyAdd {
    /// Convenience constructor for a single fixed item (e.g. player anti-reset anchor).
    pub fn fixed(item: Item) -> Self {
        Self {
            preferred: Vec::new(),
            fallback: item,
            attach_areola: false,
            ped_has_areola: false,
            set_group: None,
        }
    }
}

/// Planned anatomical adjustments for a newly stripped adult NPC.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AnatomyPlan {
    /// Already-worn anatomical piece hashes currently hidden with `0` or `DETAIL_HIDE_STYLE`
    /// (`0x6E40_CCF6`) that should be switched to `USUAL_VARIANT` (`0x44E2_1C90`).
    pub unhide_hashes: Vec<u32>,
    /// New anatomical slots to attach (ordered skin-tone candidates + guaranteed fallback).
    pub add_items: Vec<AnatomyAdd>,
    /// Human-readable detected skin tone & body-part source (for compact diagnostic logging).
    pub detected_tone: Option<(&'static str, ToneSource)>,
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
/// - Classifies the NPC's exact skin tone from ALL worn `bodylowers`, `bodyuppers`, and `head`
///   hashes (1,548 verified GTA VI 1.0.2.1 entries) with zone-specific priority
///   (`bodyuppers -> bodylowers -> head` for chest, `bodylowers -> bodyuppers -> head` for lower).
/// - Always requests any needed skin-tone set group asynchronously via `request_group(group)`
///   AND always emits the exact skin-tone-matched piece(s) in `preferred` (so `outfit.add`
///   immediately succeeds whenever RAGE9 has published the piece, even if `IsPublished` lags).
/// - If a skin-tone piece is still streaming and refused by `outfit.add`, the caller falls back
///   to `fallback` (`BASE_FEMALE_NIPPLES` / `BASE_FEMALE_GENITALS` / `BASE_MALE_GENITALS`)
///   and queues an automatic deferred tone upgrade once the group finishes streaming!
/// - NEVER picks a random mismatched skin tone from the pool when a ped isn't in the table.
pub fn plan_npc_anatomy<F>(
    is_female: bool,
    removed_cov: BodyCoverage,
    remaining_cov: BodyCoverage,
    remaining_items: &[Item],
    pool: &AnatomicalPool,
    mut request_group: F,
) -> AnatomyPlan
where
    F: FnMut(u32) -> bool,
{
    let mut plan = AnatomyPlan::default();
    let chest_exposed = removed_cov.chest && !remaining_cov.chest;
    let lower_exposed = removed_cov.lower && !remaining_cov.lower;
    if !chest_exposed && !lower_exposed {
        return plan;
    }

    let ped_has_areola = remaining_items
        .iter()
        .any(|it| KNOWN_AREOLA_HASHES.contains(&it.hash));

    // Female chest exposure -> skin-tone-matched female nipples (+ matching areola).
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
                let mut preferred = Vec::new();
                let mut set_group = None;
                if let Some((tone, src)) = detect_female_skin_tone(remaining_items, true) {
                    plan.detected_tone = Some((tone.label(), src));
                    let (primary, secondary) = tone.nipples();
                    if let Some(g) = set_group_for_piece(primary) {
                        let _ = request_group(g);
                        set_group = Some(g);
                    }
                    preferred.push(Item {
                        hash: primary,
                        variant: USUAL_VARIANT,
                    });
                    if let Some(sec) = secondary {
                        if let Some(g2) = set_group_for_piece(sec) {
                            let _ = request_group(g2);
                        }
                        preferred.push(Item {
                            hash: sec,
                            variant: USUAL_VARIANT,
                        });
                    }
                }
                plan.add_items.push(AnatomyAdd {
                    preferred,
                    fallback: BASE_FEMALE_NIPPLES,
                    attach_areola: true,
                    ped_has_areola,
                    set_group,
                });
            }
        }
    }

    // Lower-body exposure -> skin-tone-matched genitals (`bodygenitals2` female / `bodygenitals` male).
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
                    let mut preferred = Vec::new();
                    let mut set_group = None;
                    if let Some((tone, src)) = detect_female_skin_tone(remaining_items, false) {
                        if plan.detected_tone.is_none() {
                            plan.detected_tone = Some((tone.label(), src));
                        }
                        let (primary, secondary) = tone.genitals();
                        if let Some(g) = set_group_for_piece(primary) {
                            let _ = request_group(g);
                            set_group = Some(g);
                        }
                        preferred.push(Item {
                            hash: primary,
                            variant: USUAL_VARIANT,
                        });
                        if let Some(sec) = secondary {
                            if let Some(g2) = set_group_for_piece(sec) {
                                let _ = request_group(g2);
                            }
                            preferred.push(Item {
                                hash: sec,
                                variant: USUAL_VARIANT,
                            });
                        }
                    }
                    plan.add_items.push(AnatomyAdd {
                        preferred,
                        fallback: BASE_FEMALE_GENITALS,
                        attach_areola: false,
                        ped_has_areola: false,
                        set_group,
                    });
                } else {
                    let mut preferred = Vec::new();
                    let mut set_group = None;
                    if let Some((tone, src)) = detect_male_skin_tone(remaining_items) {
                        plan.detected_tone = Some((tone.label(), src));
                        let hash = tone.genitals();
                        if let Some(g) = set_group_for_piece(hash) {
                            let _ = request_group(g);
                            set_group = Some(g);
                        }
                        if matches!(tone, MaleSkinTone::TanOlive | MaleSkinTone::DeepBrown) {
                            let _ = request_group(GROUP_MALE_ALT);
                        }
                        // Try both verified male donor variants (`0x44E2_1C90` and `0x339E_BDBA`).
                        preferred.push(Item {
                            hash,
                            variant: USUAL_VARIANT,
                        });
                        preferred.push(Item {
                            hash,
                            variant: MALE_PENIS_ALT_VARIANT,
                        });
                    }
                    plan.add_items.push(AnatomyAdd {
                        preferred,
                        fallback: BASE_MALE_GENITALS,
                        attach_areola: false,
                        ped_has_areola: false,
                        set_group,
                    });
                }
            }
        }
    }

    plan
}

/// Cached classification of a piece hash: optional strippable [`ClothingSlot`] plus its
/// RAGE9 `kind_hash` (preserved even for non-strippable coverage items like `armortorso` /
/// `armorleg` so coverage checks always see them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PieceEntry {
    slot: Option<ClothingSlot>,
    kind: u32,
}

/// Cached mapping of clothing item hash -> `Option<PieceEntry>`,
/// plus permanently excluded anchor/custom piece hashes, cached `KINDS` table
/// for O(1) on-demand resolution of dynamically streamed NPC clothing items,
/// and the native adult anatomical detail pool.
#[derive(Default)]
pub struct ClothingIndex {
    slots: BTreeMap<u32, Option<PieceEntry>>,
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
        self.lookup_entry(item_hash).and_then(|e| e.slot)
    }

    /// Returns which body regions (`chest`, `lower`) `item_hash` covers, even if the item
    /// is disabled/excluded from stripping or non-strippable armor (`armortorso`, `armorleg`,
    /// `underwear`, `bikini`, `tights`).
    pub fn coverage_of(&mut self, item_hash: u32) -> BodyCoverage {
        match self.lookup_entry(item_hash) {
            Some(e) => body_coverage_for_kind(e.kind),
            None => BodyCoverage::default(),
        }
    }

    fn lookup_entry(&mut self, item_hash: u32) -> Option<PieceEntry> {
        if let Some(&cached) = self.slots.get(&item_hash) {
            return cached;
        }
        #[cfg(not(test))]
        if self.loaded {
            let resolved = game_tables::lookup_live_piece_entry(&self.kinds, item_hash);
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
            let removable = map.values().filter(|e| e.slot.is_some()).count();
            viper::log!(
                "combat-clothing-damage: indexed {} removable items ({} total coverage items, {} kinds, {} protected hashes)",
                removable,
                map.len(),
                kinds.len(),
                protected.len(),
            );
            self.kinds = kinds;
            self.slots = map.into_iter().map(|(h, e)| (h, Some(e))).collect();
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

/// Batch-whitelists any story/nude-tagged items via RAGE9's official `NEEDS` -> `ALLOW`
/// under `OUTFIT_LOCK` (with hook-tolerant 32-byte prologue checks so LMB 0.9.1 and mods
/// hooking `sysCritSec_Lock` at `0x0000_4B40` work seamlessly).
/// Zero inline hooks, zero code patching, called lazily only when building an outfit.
#[cfg(not(test))]
pub fn allow_items_batched(items: &[Item]) -> usize {
    game_tables::allow_items_batched(items)
}

#[cfg(test)]
pub fn allow_items_batched(_items: &[Item]) -> usize {
    0
}

/// Explicitly enables RAGE9's `BARE_LOWER_TAG` (`0xE70F_1EC0_5867_9A99`) under `OUTFIT_LOCK`
/// so ambient non-Lucia female vulvas and non-Jason male penis tones (`0x0E67_5C06`,
/// `0xF0B4_20A0`, `0x1D30_F999`, `0x557E_EA34`, etc.) are accepted by `OUTFIT_ADD_ITEM` even
/// if another mod (e.g. Modmee / Hot CofVIe) switched that content tag off earlier.
#[cfg(not(test))]
pub fn ensure_bare_lower_tag_allowed() -> bool {
    game_tables::ensure_bare_lower_tag_allowed()
}

#[cfg(test)]
pub fn ensure_bare_lower_tag_allowed() -> bool {
    true
}

/// Checks whether outfit set group `group` is published in RAGE9's live catalog.
/// If not published yet and not yet requested in `requested_groups`, fires non-blocking
/// `OutfitRecord_Request` calls across the group's distinct sets (up to 16) so every skin
/// tone variant in the group streams in asynchronously without stalling the current hit.
#[cfg(not(test))]
pub fn ensure_set_group_published(group: u32, requested_groups: &mut BTreeSet<u32>) -> bool {
    game_tables::ensure_set_group_published(group, requested_groups)
}

#[cfg(test)]
pub fn ensure_set_group_published(_group: u32, _requested_groups: &mut BTreeSet<u32>) -> bool {
    false
}

/// Read-only check whether GTA VI's native `SHOP_MENU` (`0x4CE0_2008`, Safehouse Wardrobe /
/// clothing shops) `UIApp` is currently active on screen (`byte [app + 0x3A] == 2` in
/// `g_UiAppMgr` at `0x0999_ABD8`). Zero hooks, zero patches, every pointer OS-verified.
#[cfg(not(test))]
pub fn is_wardrobe_or_shop_open() -> bool {
    game_tables::is_shop_menu_active()
}

#[cfg(test)]
pub fn is_wardrobe_or_shop_open() -> bool {
    false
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
    use alloc::collections::{BTreeMap, BTreeSet};
    use alloc::vec::Vec;
    use core::sync::atomic::{AtomicBool, Ordering};
    use viper::appearance::Item;
    use viper_rt::engine::rd;
    use viper_rt::layout::game as cmd;
    use viper_rt::link::game_addr;
    use viper_rt::sys;

    use super::{
        body_coverage_for_kind, check_prologue, is_bare_lower_tagged, slot_for_kind,
        AnatomicalPool, PieceEntry, PrologueMatch, BARE_LOWER_TAG, BASE_MALE_GENITALS,
        DETAIL_HIDE_STYLE, KIND_BODY_GENITALS, KIND_BODY_GENITALS_2, KIND_BODY_NIPPLES,
        KIND_BODY_NIPPLES_2, USUAL_VARIANT,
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
    const ARCHETYPE_RVA: u32 = 0x000B_F810;
    const ARCHETYPE_BYTES: [u8; 16] = [
        0x56, 0x57, 0x55, 0x53, 0x48, 0x85, 0xc9, 0x74, 0x4b, 0x44, 0x8b, 0x15, 0xb4, 0x64, 0x61,
        0x07,
    ];
    const MODEL_RIG: usize = 0x128;
    const MODEL_FLAGS: usize = 0x296;
    const ADULT_RIGS: [u32; 4] = [0xB0EC_E884, 0x3AB4_ABB3, 0xDF83_B9AF, 0xB8BD_4666];
    const TEMPLATES: [u32; 2] = [0x8D68_149D, 0xDC0F_0754];

    /// Verified `mov reg, [rip+table]` instruction sites for `PIECES` & `KINDS` (minimal startup).
    const SITES: [(u32, [u8; 7]); 2] = [
        (0x03E4_6589, [0x48, 0x8b, 0x35, 0x30, 0x01, 0xd1, 0x06]),
        (0x011D_6061, [0x0f, 0xb7, 0x15, 0x98, 0x07, 0x98, 0x09]),
    ];

    /// Optional lock-free pre-filter (`bool (u32 table, u32 piece, u32 style)`).
    const HAS_STYLE_RVA: u32 = 0x03E4_7940;
    const HAS_STYLE_BYTES: [u8; 16] = [
        0x56, 0x53, 0x48, 0x83, 0xec, 0x28, 0x44, 0x89, 0xc6, 0x89, 0xcb, 0xe8, 0x60, 0xe6, 0x21,
        0xfc,
    ];

    /// Verified 32-byte prologues for RAGE9 charlock whitelisting (hook-tolerant for LMB 0.9.1
    /// and third-party mods hooking `sysCritSec_Lock` at `0x0000_4B40`).
    const NEEDS_RVA: u32 = 0x03E4_9960;
    const NEEDS_BYTES: [u8; 32] = [
        0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x89, 0xD6, 0x89, 0xCA, 0x44, 0x89, 0xC3, 0x44,
        0x89, 0xC1, 0xE8, 0x3A, 0xC6, 0x21, 0xFC, 0x48, 0x85, 0xC0, 0x0F, 0x84, 0xB5, 0x00, 0x00,
        0x00, 0x48,
    ];
    const NEEDED_ID: usize = 8;
    const ALLOW_RVA: u32 = 0x0277_6A40;
    const ALLOW_BYTES: [u8; 32] = [
        0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0x05, 0x8E,
        0x2A, 0x13, 0x05, 0x8B, 0x15, 0x84, 0x2A, 0x13, 0x05, 0x48, 0x85, 0xD2, 0x74, 0x1A, 0x4C,
        0x8D, 0x04,
    ];
    const ENTER_RVA: u32 = 0x0000_4B40;
    const ENTER_BYTES: [u8; 32] = [
        0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x28, 0x8B, 0x69, 0x1C,
        0x48, 0x8B, 0x19, 0x65, 0x48, 0x8B, 0x04, 0x25, 0x58, 0x00, 0x00, 0x00, 0x48, 0x89, 0xCE,
        0x48, 0x8B,
    ];
    const LEAVE_RVA: u32 = 0x04D9_DAB0;
    const LEAVE_BYTES: [u8; 32] = [
        0x48, 0x8B, 0x01, 0xFF, 0x49, 0x10, 0x75, 0x2A, 0x49, 0xB8, 0x00, 0x00, 0x00, 0x00, 0xFF,
        0xFF, 0xFF, 0xFF, 0x44, 0x8D, 0x48, 0xFF, 0x48, 0x89, 0xC2, 0x4D, 0x09, 0xC1, 0xF0, 0x4C,
        0x0F, 0xB1,
    ];

    /// Verified 1.0.2.1 outfit set-group publisher sites (called lazily only when a `BY_LOWER`
    /// skin-tone piece's set group isn't published yet).
    const RECORD_REQUEST_RVA: u32 = 0x007A_0E80;
    const RECORD_REQUEST_BYTES: [u8; 32] = [
        0x56, 0x57, 0x48, 0x83, 0xEC, 0x78, 0x4C, 0x89, 0xC8, 0x4C, 0x8B, 0x8C, 0x24, 0xB8, 0x00,
        0x00, 0x00, 0x48, 0x89, 0xCF, 0x48, 0x8B, 0x8C, 0x24, 0xB0, 0x00, 0x00, 0x00, 0x48, 0x89,
        0xD6, 0x48,
    ];
    const GROUP_IS_PUBLISHED_RVA: u32 = 0x03E4_C5C0;
    const GROUP_IS_PUBLISHED_BYTES: [u8; 32] = [
        0x56, 0x48, 0x83, 0xEC, 0x20, 0x89, 0xCE, 0x48, 0x8D, 0x0D, 0x2A, 0x80, 0xA8, 0x05, 0xE8,
        0x6D, 0x85, 0x1B, 0xFC, 0x8B, 0x15, 0x77, 0xA7, 0xD0, 0x06, 0x85, 0xD2, 0x0F, 0x84, 0x9C,
        0x00, 0x00,
    ];
    const DEFCAT_FIND_RVA: u32 = 0x006D_2A80;
    const DEFCAT_FIND_BYTES: [u8; 22] = [
        0x0F, 0xB6, 0xC1, 0x48, 0x8D, 0x0C, 0x40, 0xC1, 0xE1, 0x04, 0x48, 0x03, 0x0D, 0x9F, 0x3C,
        0x48, 0x0A, 0xE9, 0x2A, 0x05, 0x75, 0x03,
    ];
    const SET_LIST_MAP_PTR: u32 = 0x078A_9640;

    /// Verified GTA VI 1.0.2.1 `g_UiAppMgr` pointer and `SHOP_MENU` (Safehouse Wardrobe /
    /// clothing stores) `UIApp` hash (`byte [app + 0x3A] == 2` when active on screen).
    const UIAPP_MGR_PTR: u32 = 0x0999_ABD8;
    const SHOP_MENU_APP_HASH: u32 = 0x4CE0_2008;

    #[repr(C)]
    #[derive(Clone, Copy, PartialEq, Default)]
    struct LookId {
        hash: u32,
        sub: u32,
        kind: u8,
        flags: u8,
        levels: u8,
        unk: u8,
    }
    #[repr(C, align(16))]
    struct Pos([f32; 4]);
    static ZERO_POS: Pos = Pos([0.0; 4]);
    static NO_FUNCTOR: [u64; 4] = [0; 4];

    static LOGGED_HOOKED_PROLOGUE: AtomicBool = AtomicBool::new(false);
    static LOGGED_ALLOW_MISMATCH: AtomicBool = AtomicBool::new(false);
    static LOGGED_SETGROUP_MISMATCH: AtomicBool = AtomicBool::new(false);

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

        fn read_bytes(&mut self, at: usize, out: &mut [u8]) -> bool {
            if !self.ok(at, out.len()) {
                return false;
            }
            for (i, slot) in out.iter_mut().enumerate() {
                // SAFETY: entire range verified readable above.
                *slot = unsafe { rd::<u8>(at + i) };
            }
            true
        }
    }

    fn sites_match(m: &mut Mem) -> bool {
        SITES
            .iter()
            .all(|&(rva, want)| m.get::<[u8; 7]>(game_addr(rva)) == Some(want))
    }

    pub fn is_shop_menu_active() -> bool {
        let mut m = Mem::default();
        let Some(mgr) = m.get::<usize>(game_addr(UIAPP_MGR_PTR)).filter(|&p| p != 0) else {
            return false;
        };
        let Some(entries) = m.get::<usize>(mgr + 0x20).filter(|&p| p != 0) else {
            return false;
        };
        let count = m.get::<u16>(mgr + 0x28).unwrap_or(0).min(64) as usize;
        for i in 0..count {
            if m.get::<u32>(entries + i * 16) == Some(SHOP_MENU_APP_HASH) {
                if let Some(app) = m.get::<usize>(entries + i * 16 + 8).filter(|&p| p != 0) {
                    return m.get::<u8>(app + 0x3A) == Some(2);
                }
            }
        }
        false
    }

    fn prologue_ok(m: &mut Mem, name: &'static str, rva: u32, want: &[u8]) -> bool {
        let mut live = [0u8; 32];
        let n = want.len().min(32);
        if !m.read_bytes(game_addr(rva), &mut live[..n]) {
            return false;
        }
        match check_prologue(&live[..n], &want[..n]) {
            PrologueMatch::Exact => true,
            PrologueMatch::Hooked => {
                if !LOGGED_HOOKED_PROLOGUE.swap(true, Ordering::Relaxed) {
                    viper::log!(
                        "combat-clothing-damage: {} (game+{:#x}) hooked by another mod/runner ({:02x} {:02x}); calling through cleanly",
                        name,
                        rva,
                        live[0],
                        live[1],
                    );
                }
                true
            }
            PrologueMatch::Mismatch(_) => false,
        }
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
        // Fallback: `GET_ARCHETYPE_FROM_HASH` (hook-tolerant).
        if !prologue_ok(&mut m, "ARCHETYPE", ARCHETYPE_RVA, &ARCHETYPE_BYTES) {
            return None;
        }
        let mut id = 0u32;
        // SAFETY: function prologue verified; read-only hash lookup.
        let f: extern "C" fn(u64, *mut u32, u8) -> usize =
            unsafe { core::mem::transmute(game_addr(ARCHETYPE_RVA)) };
        let arch = f(model_hash, &mut id, 0);
        adult_gender_from_arch(&mut m, arch)
    }

    pub fn ensure_bare_lower_tag_allowed() -> bool {
        let mut m = Mem::default();
        let ok = prologue_ok(&mut m, "ALLOW", ALLOW_RVA, &ALLOW_BYTES)
            && prologue_ok(&mut m, "ENTER", ENTER_RVA, &ENTER_BYTES)
            && prologue_ok(&mut m, "LEAVE", LEAVE_RVA, &LEAVE_BYTES);
        if !ok {
            if !LOGGED_ALLOW_MISMATCH.swap(true, Ordering::Relaxed) {
                viper::log!(
                    "combat-clothing-damage: charlock whitelist sites differ on this build; skipping allow()"
                );
            }
            return false;
        }
        // SAFETY: prologues of `ALLOW`, `ENTER`, and `LEAVE` verified above (exact or detour).
        unsafe {
            let allow: extern "C" fn(u64) = core::mem::transmute(game_addr(ALLOW_RVA));
            let enter: extern "C" fn(usize) = core::mem::transmute(game_addr(ENTER_RVA));
            let leave: extern "C" fn(usize) = core::mem::transmute(game_addr(LEAVE_RVA));
            let lock = game_addr(cmd::OUTFIT_LOCK);
            enter(lock);
            allow(BARE_LOWER_TAG);
            leave(lock);
        }
        true
    }

    pub fn allow_items_batched(items: &[Item]) -> usize {
        if items.is_empty() {
            return 0;
        }
        let mut m = Mem::default();
        let core_ok = prologue_ok(&mut m, "NEEDS", NEEDS_RVA, &NEEDS_BYTES)
            && prologue_ok(&mut m, "ALLOW", ALLOW_RVA, &ALLOW_BYTES)
            && prologue_ok(&mut m, "ENTER", ENTER_RVA, &ENTER_BYTES)
            && prologue_ok(&mut m, "LEAVE", LEAVE_RVA, &LEAVE_BYTES);
        if !core_ok {
            if !LOGGED_ALLOW_MISMATCH.swap(true, Ordering::Relaxed) {
                viper::log!(
                    "combat-clothing-damage: charlock whitelist sites differ on this build; skipping allow()"
                );
            }
            return 0;
        }
        let use_has_style = prologue_ok(&mut m, "HAS_STYLE", HAS_STYLE_RVA, &HAS_STYLE_BYTES);
        let needs_bare_lower = items.iter().any(|i| is_bare_lower_tagged(i.hash));

        // SAFETY: prologues of all invoked functions were verified above (exact or standard detour).
        // When `HAS_STYLE` is available, filter lock-free first; then acquire `OUTFIT_LOCK` once.
        unsafe {
            let styled: Vec<Item> = if use_has_style {
                let has_style: extern "C" fn(u32, u32, u32) -> bool =
                    core::mem::transmute(game_addr(HAS_STYLE_RVA));
                items
                    .iter()
                    .copied()
                    .filter(|i| is_bare_lower_tagged(i.hash) || has_style(0, i.hash, i.variant))
                    .collect()
            } else {
                items.to_vec()
            };
            if styled.is_empty() && !needs_bare_lower {
                return 0;
            }
            let needs: extern "C" fn(u32, u32, u32) -> usize =
                core::mem::transmute(game_addr(NEEDS_RVA));
            let allow: extern "C" fn(u64) = core::mem::transmute(game_addr(ALLOW_RVA));
            let enter: extern "C" fn(usize) = core::mem::transmute(game_addr(ENTER_RVA));
            let leave: extern "C" fn(usize) = core::mem::transmute(game_addr(LEAVE_RVA));
            let lock = game_addr(cmd::OUTFIT_LOCK);
            enter(lock);
            if needs_bare_lower {
                allow(BARE_LOWER_TAG);
            }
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

    pub fn ensure_set_group_published(group: u32, requested_groups: &mut BTreeSet<u32>) -> bool {
        if group == 0 {
            return false;
        }
        let mut m = Mem::default();
        let sites_ok = prologue_ok(
            &mut m,
            "GROUP_IS_PUBLISHED",
            GROUP_IS_PUBLISHED_RVA,
            &GROUP_IS_PUBLISHED_BYTES,
        ) && prologue_ok(&mut m, "DEFCAT_FIND", DEFCAT_FIND_RVA, &DEFCAT_FIND_BYTES)
            && prologue_ok(
                &mut m,
                "RECORD_REQUEST",
                RECORD_REQUEST_RVA,
                &RECORD_REQUEST_BYTES,
            );
        if !sites_ok {
            if !LOGGED_SETGROUP_MISMATCH.swap(true, Ordering::Relaxed) {
                viper::log!(
                    "combat-clothing-damage: set-group publisher sites differ on this build; using resident fallbacks"
                );
            }
            return false;
        }

        // SAFETY: `GROUP_IS_PUBLISHED` verified above; read-only catalog query.
        let is_published: extern "C" fn(u32) -> u8 =
            unsafe { core::mem::transmute(game_addr(GROUP_IS_PUBLISHED_RVA)) };
        if is_published(group) != 0 {
            return true;
        }

        // Already requested asynchronously earlier this session -> wait in background, use fallback now.
        if !requested_groups.insert(group) {
            return false;
        }

        let Some(map) = m.get::<usize>(game_addr(SET_LIST_MAP_PTR)).filter(|&p| p != 0) else {
            return false;
        };
        let nb = m.get::<u32>(map).unwrap_or(0) as usize;
        let buckets = m.get::<usize>(map + 8).unwrap_or(0);
        if nb == 0 || buckets == 0 || nb > (1 << 20) {
            return false;
        }
        let mut sets: Vec<(u32, u32)> = Vec::new();
        for b in 0..nb {
            let e = buckets + b * 24;
            if m.get::<u32>(e) != Some(group) {
                continue;
            }
            let cnt = m.get::<u32>(e + 0x0C).unwrap_or(0) as usize;
            let list = m.get::<usize>(e + 0x10).unwrap_or(0);
            if cnt == 0 || list == 0 || cnt > 4096 {
                continue;
            }
            for i in 0..cnt {
                if let (Some(set), Some(def)) = (
                    m.get::<u32>(list + i * 32),
                    m.get::<u32>(list + i * 32 + 4),
                ) {
                    sets.push((set, def));
                }
            }
        }
        if sets.is_empty() {
            return false;
        }

        // SAFETY: `DEFCAT_FIND` and `RECORD_REQUEST` verified above; called on script tick.
        // Request ALL distinct outfit sets in this group (up to 16) because GTA VI stores the
        // 4 female tones (`0x90E5_D421`) and 4 male tones (`0x3333_5AD2`) across different sets
        // of the same owner group — requesting only `sets[0]` leaves other tones unpublished!
        unsafe {
            let def_find: extern "C" fn(u8, u32) -> usize =
                core::mem::transmute(game_addr(DEFCAT_FIND_RVA));
            let request: extern "C" fn(
                *mut LookId,
                *const LookId,
                u8,
                *const f32,
                *const u64,
                *const u64,
            ) -> *mut LookId = core::mem::transmute(game_addr(RECORD_REQUEST_RVA));

            let mut ordered: Vec<u32> = Vec::new();
            for &(set, def) in &sets {
                if set != 0 && def != 0 && def_find(0, def) == 0 && !ordered.contains(&set) {
                    ordered.push(set);
                }
            }
            for &(set, _) in &sets {
                if set != 0 && !ordered.contains(&set) {
                    ordered.push(set);
                }
            }
            let mut accepted = 0usize;
            for &set in ordered.iter().take(16) {
                let look = LookId {
                    hash: set,
                    sub: group,
                    kind: 4,
                    flags: 4,
                    levels: 0,
                    unk: 0xFF,
                };
                let mut out = LookId::default();
                request(
                    &mut out,
                    &look,
                    1,
                    ZERO_POS.0.as_ptr(),
                    NO_FUNCTOR.as_ptr(),
                    NO_FUNCTOR.as_ptr(),
                );
                if out == look {
                    accepted += 1;
                }
            }
            if accepted > 0 {
                viper::log!(
                    "combat-clothing-damage: requested skin-tone set group {:08X} ({}/{} sets)",
                    group,
                    accepted,
                    ordered.len(),
                );
            }
        }
        false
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

    pub fn lookup_live_piece_entry(
        kinds: &BTreeMap<u32, bool>,
        mut hash: u32,
    ) -> Option<PieceEntry> {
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
                let slot = slot_for_kind(kind, kept);
                if slot.is_some() || body_coverage_for_kind(kind).any() {
                    return Some(PieceEntry { slot, kind });
                }
                return None;
            }
            hash = m.get::<u32>(rec + PARENT).filter(|&h| h != 0)?;
        }
        None
    }

    pub fn read_game_clothing_slots() -> Option<(BTreeMap<u32, bool>, BTreeMap<u32, PieceEntry>)> {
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
            let slot = slot_for_kind(kind, kept);
            if slot.is_some() || body_coverage_for_kind(kind).any() {
                out.insert(hash, PieceEntry { slot, kind });
            }
        }
        (!out.is_empty()).then_some((kinds, out))
    }

    /// Discovers adult anatomical pieces directly from `PIECES` by their RAGE9 kind hash:
    /// - `KIND_BODY_NIPPLES` / `KIND_BODY_NIPPLES_2`: female nipples
    /// - `KIND_BODY_GENITALS_2`: female vulva
    /// - `KIND_BODY_GENITALS`: male penis (all hashes recorded in `genital_hashes`, while only
    ///   verified-wearable `0x7D49_E472` variants are queued for random fallback equipping)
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
            idx.slots.insert(
                h,
                Some(PieceEntry {
                    slot: Some(ClothingSlot::Jewelry),
                    kind: KIND_BRACELETS,
                }),
            );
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
        idx.slots.insert(
            0xAABB_CCDD,
            Some(PieceEntry {
                slot: Some(ClothingSlot::Accessories),
                kind: KIND_HEADPHONES,
            }),
        );
        idx.slots.insert(
            0x1122_3344,
            Some(PieceEntry {
                slot: Some(ClothingSlot::Top),
                kind: KIND_SHIRTS,
            }),
        );
        idx.protected_hashes = protected;

        let extra = BTreeSet::from([0x1122_3344]);
        assert_eq!(idx.slot_of(0xAABB_CCDD, &BTreeSet::new()), None);
        assert_eq!(idx.slot_of(0x1122_3344, &BTreeSet::new()), Some(ClothingSlot::Top));
        assert_eq!(idx.slot_of(0x1122_3344, &extra), None);
    }

    #[test]
    fn hook_tolerant_prologue_accepts_exact_e9_ff25_and_rejects_mismatches() {
        const WANT: [u8; 32] = [
            0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x28, 0x8B, 0x69,
            0x1C, 0x48, 0x8B, 0x19, 0x65, 0x48, 0x8B, 0x04, 0x25, 0x58, 0x00, 0x00, 0x00, 0x48,
            0x89, 0xCE, 0x48, 0x8B,
        ];
        assert_eq!(check_prologue(&WANT, &WANT), PrologueMatch::Exact);

        // E9 rel32 + 0xCC padding (LMB 0.9.1 / third-party sysCritSec_Lock detour).
        let mut e9_hook = WANT;
        e9_hook[..5].copy_from_slice(&[0xE9, 0x11, 0x22, 0x33, 0x44]);
        e9_hook[5..12].fill(0xCC);
        assert_eq!(check_prologue(&e9_hook, &WANT), PrologueMatch::Hooked);

        // FF 25 00 00 00 00 <abs64> + 0x90 padding.
        let mut ff25_hook = WANT;
        ff25_hook[..14].copy_from_slice(&[
            0xFF, 0x25, 0x00, 0x00, 0x00, 0x00, 0x10, 0x20, 0x30, 0x40, 0x50, 0x60, 0x00, 0x00,
        ]);
        ff25_hook[14..16].fill(0x90);
        assert_eq!(check_prologue(&ff25_hook, &WANT), PrologueMatch::Hooked);

        // Detour with a corrupted trailing byte -> genuine mismatch!
        let mut bad_tail = e9_hook;
        bad_tail[24] ^= 0xFF;
        assert!(matches!(check_prologue(&bad_tail, &WANT), PrologueMatch::Mismatch(_)));

        // Non-jump mismatch at offset 7 -> genuine mismatch!
        let mut non_jump = WANT;
        non_jump[7] ^= 0x01;
        assert_eq!(check_prologue(&non_jump, &WANT), PrologueMatch::Mismatch(7));
    }

    #[test]
    fn armor_bikini_and_tights_coverage_refinement() {
        assert_eq!(body_coverage_for_kind(KIND_ARMOR_TORSO), BodyCoverage { chest: true, lower: false });
        assert_eq!(body_coverage_for_kind(KIND_ARMOR_LEG), BodyCoverage { chest: false, lower: true });
        assert_eq!(body_coverage_for_kind(KIND_BIKINI), BodyCoverage { chest: true, lower: true });
        assert_eq!(body_coverage_for_kind(KIND_TIGHTS), BodyCoverage { chest: false, lower: true });

        // Armor is NOT strippable via slot_for_kind, yet still registers coverage in ClothingIndex!
        assert_eq!(slot_for_kind(KIND_ARMOR_TORSO, false), None);
        assert_eq!(slot_for_kind(KIND_ARMOR_LEG, false), None);
        let mut idx = ClothingIndex::default();
        idx.slots.insert(
            0x5555_0001,
            Some(PieceEntry {
                slot: None,
                kind: KIND_ARMOR_TORSO,
            }),
        );
        assert_eq!(idx.slot_of(0x5555_0001, &BTreeSet::new()), None);
        assert_eq!(idx.coverage_of(0x5555_0001), BodyCoverage { chest: true, lower: false });
    }

    #[test]
    fn npc_anatomy_plan_handles_bra_dress_pants_male_skin_tone_and_hidden_variants() {
        let pool = AnatomicalPool::with_guaranteed_defaults();

        // 1. Female shirt stripped while bra remains -> chest still covered, no anatomy yet.
        let plan = plan_npc_anatomy(
            true,
            body_coverage_for_kind(KIND_SHIRTS),
            body_coverage_for_kind(KIND_BRAS),
            &[],
            &pool,
            |_| true,
        );
        assert!(plan.is_empty());

        // 2. Female bra stripped with unknown body parts -> deterministic base fallback (never random!).
        let plan = plan_npc_anatomy(
            true,
            body_coverage_for_kind(KIND_BRAS),
            body_coverage_for_kind(KIND_PANTS),
            &[],
            &pool,
            |_| true,
        );
        assert_eq!(plan.add_items.len(), 1);
        assert!(plan.add_items[0].preferred.is_empty());
        assert_eq!(plan.add_items[0].fallback, BASE_FEMALE_NIPPLES);

        // 3. Female dress stripped with no underwear -> exposes BOTH chest & lower atomically!
        let plan = plan_npc_anatomy(
            true,
            body_coverage_for_kind(KIND_DRESS),
            BodyCoverage::default(),
            &[],
            &pool,
            |_| true,
        );
        assert_eq!(plan.add_items.len(), 2);
        assert_eq!(plan.add_items[0].fallback, BASE_FEMALE_NIPPLES);
        assert_eq!(plan.add_items[1].fallback, BASE_FEMALE_GENITALS);

        // 4. Male pants stripped with no underwear -> attaches verified male penis;
        //    male shirt stripped -> no male nipples added (male bodyuppers already has them).
        let plan = plan_npc_anatomy(
            false,
            body_coverage_for_kind(KIND_PANTS),
            BodyCoverage::default(),
            &[],
            &pool,
            |_| true,
        );
        assert_eq!(plan.add_items.len(), 1);
        assert_eq!(plan.add_items[0].fallback, BASE_MALE_GENITALS);
        let plan = plan_npc_anatomy(
            false,
            body_coverage_for_kind(KIND_SHIRTS),
            BodyCoverage::default(),
            &[],
            &pool,
            |_| true,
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
            |_| true,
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
            |_| true,
        );
        assert!(plan.is_empty());

        // 7. Deep-brown fr1 bodylower (`0x19C2_5032`): requests proven 4-tone pack `0x90E5_D421`
        //    and selects DeepBrown nipples (`0x42D6_759A`, areola `0xB3AC_D627`) + vulva (`0xCDA1_A082`)!
        let dark_lower = Item { hash: 0x19C2_5032, variant: USUAL_VARIANT };
        let mut queried_groups = Vec::new();
        let plan = plan_npc_anatomy(
            true,
            body_coverage_for_kind(KIND_DRESS),
            BodyCoverage::default(),
            &[dark_lower],
            &pool,
            |g| {
                queried_groups.push(g);
                true
            },
        );
        assert_eq!(queried_groups, alloc::vec![GROUP_FEMALE_4TONE, GROUP_FEMALE_4TONE]);
        assert_eq!(plan.detected_tone, Some(("DeepBrown", ToneSource::BodyLower)));
        assert_eq!(plan.add_items[0].preferred, alloc::vec![Item { hash: 0x42D6_759A, variant: USUAL_VARIANT }]);
        assert_eq!(plan.add_items[0].fallback, BASE_FEMALE_NIPPLES);
        assert!(plan.add_items[0].attach_areola);
        assert_eq!(areola_for_nipples(0x42D6_759A), Some(0xB3AC_D627));
        assert_eq!(plan.add_items[1].preferred, alloc::vec![Item { hash: 0xCDA1_A082, variant: USUAL_VARIANT }]);
        assert_eq!(plan.add_items[1].fallback, BASE_FEMALE_GENITALS);

        // 8. Even when `request_group` returns `false` (still streaming), `plan_npc_anatomy` STILL
        //    emits the exact skin-matched candidates first (so `outfit.add` succeeds immediately if
        //    RAGE9 has the piece, or falls back cleanly to `fallback` and triggers deferred upgrade!).
        let mr1_dark = Item { hash: 0xB54C_5B99, variant: USUAL_VARIANT };
        let mut req_mr1 = Vec::new();
        let plan = plan_npc_anatomy(
            false,
            body_coverage_for_kind(KIND_PANTS),
            BodyCoverage::default(),
            &[mr1_dark],
            &pool,
            |g| {
                req_mr1.push(g);
                false
            },
        );
        assert_eq!(req_mr1, alloc::vec![GROUP_MALE_4TONE, GROUP_MALE_ALT]);
        assert_eq!(plan.detected_tone, Some(("MaleDeepBrown", ToneSource::BodyLower)));
        assert_eq!(
            plan.add_items[0].preferred,
            alloc::vec![
                Item { hash: 0x557E_EA34, variant: USUAL_VARIANT },
                Item { hash: 0x557E_EA34, variant: MALE_PENIS_ALT_VARIANT },
            ]
        );
        assert_eq!(plan.add_items[0].fallback, BASE_MALE_GENITALS);

        // 9. `coverage_of` still detects remaining underwear even when excluded from stripping.
        let mut idx = ClothingIndex::default();
        idx.slots.insert(
            0x3333_0001,
            Some(PieceEntry {
                slot: Some(ClothingSlot::Underwear),
                kind: KIND_UNDIES,
            }),
        );
        idx.protected_hashes.insert(0x3333_0001);
        assert_eq!(idx.slot_of(0x3333_0001, &BTreeSet::new()), None);
        assert_eq!(idx.coverage_of(0x3333_0001), BodyCoverage { chest: false, lower: true });
    }

    #[test]
    fn unified_skin_tone_matches_all_female_and_male_tiers_via_lower_upper_and_head() {
        let pool = AnatomicalPool::with_guaranteed_defaults();

        // A. Female via `bodyuppers` ONLY (no `bodylowers` in list): Fair/Asian `0x0001_DC74`!
        let fair_upper = Item { hash: 0x0001_DC74, variant: USUAL_VARIANT };
        let plan = plan_npc_anatomy(
            true,
            body_coverage_for_kind(KIND_DRESS),
            BodyCoverage::default(),
            &[fair_upper],
            &pool,
            |_| true,
        );
        assert_eq!(plan.detected_tone, Some(("FairAsian", ToneSource::BodyUpper)));
        assert_eq!(plan.add_items[0].preferred[0].hash, 0x1E03_60B1);
        assert_eq!(plan.add_items[1].preferred[0].hash, 0xF4E0_C036);
        assert_eq!(areola_for_nipples(0x1E03_60B1), Some(0x7998_A2D4));

        // B. Female via `head` ONLY (e.g. street NPC wearing unlisted body parts): DeepBrown head `0x0067_924A`!
        let dark_head = Item { hash: 0x0067_924A, variant: USUAL_VARIANT };
        let plan = plan_npc_anatomy(
            true,
            body_coverage_for_kind(KIND_BRAS),
            BodyCoverage::default(),
            &[dark_head],
            &pool,
            |_| true,
        );
        assert_eq!(plan.detected_tone, Some(("DeepBrown", ToneSource::Head)));
        assert_eq!(plan.add_items[0].preferred[0].hash, 0x42D6_759A);
        assert_eq!(areola_for_nipples(0x42D6_759A), Some(0xB3AC_D627));

        // C. Female Light/Caucasian (`0x0855_75A3`) -> `0x768F_20FB` + `0x5B0D_65BE` + `0x1EE1_EFB2` (alt `0x2DD2_4E78`),
        //    all owned by `0x90E5_D421`!
        let light_lower = Item { hash: 0x0855_75A3, variant: USUAL_VARIANT };
        let plan = plan_npc_anatomy(
            true,
            body_coverage_for_kind(KIND_DRESS),
            BodyCoverage::default(),
            &[light_lower],
            &pool,
            |_| true,
        );
        assert_eq!(plan.detected_tone, Some(("LightCaucasian", ToneSource::BodyLower)));
        assert_eq!(plan.add_items[0].preferred[0].hash, 0x768F_20FB);
        assert_eq!(areola_for_nipples(0x768F_20FB), Some(0x5B0D_65BE));
        assert_eq!(plan.add_items[1].preferred[0].hash, 0x1EE1_EFB2);
        assert_eq!(plan.add_items[1].preferred[1].hash, 0x2DD2_4E78);

        // D. Female Olive/Latina (`0x0182_B7AA`) -> `0xC132_81A0` + `0x7998_A2D4` + `0x2B55_A578`!
        let olive_lower = Item { hash: 0x0182_B7AA, variant: USUAL_VARIANT };
        let plan = plan_npc_anatomy(
            true,
            body_coverage_for_kind(KIND_DRESS),
            BodyCoverage::default(),
            &[olive_lower],
            &pool,
            |_| true,
        );
        assert_eq!(plan.detected_tone, Some(("OliveLatina", ToneSource::BodyLower)));
        assert_eq!(plan.add_items[0].preferred[0].hash, 0xC132_81A0);
        assert_eq!(plan.add_items[1].preferred[0].hash, 0x2B55_A578);

        // E. Female Pale/Vicki (`0x322B_75C7`) -> primary Vicki `0xC4F3_ABEA`/`0x0D0F_4C0D` with
        //    close-tone secondary LightCaucasian `0x768F_20FB`/`0x1EE1_EFB2` before Lucia base!
        let pale_lower = Item { hash: 0x322B_75C7, variant: USUAL_VARIANT };
        let plan = plan_npc_anatomy(
            true,
            body_coverage_for_kind(KIND_DRESS),
            BodyCoverage::default(),
            &[pale_lower],
            &pool,
            |_| true,
        );
        assert_eq!(plan.detected_tone, Some(("PaleVicki", ToneSource::BodyLower)));
        assert_eq!(plan.add_items[0].preferred[0].hash, 0xC4F3_ABEA);
        assert_eq!(plan.add_items[0].preferred[1].hash, 0x768F_20FB);
        assert_eq!(plan.add_items[1].preferred[0].hash, 0x0D0F_4C0D);
        assert_eq!(plan.add_items[1].preferred[1].hash, 0x1EE1_EFB2);

        // F. Male Tan/Olive (`0x0EAF_AD52`) & Male Light-Med (`0x952F_57C7`) & Male Pale (`0x0254_8130`)
        let male_tan = Item { hash: 0x0EAF_AD52, variant: USUAL_VARIANT };
        let plan = plan_npc_anatomy(false, body_coverage_for_kind(KIND_PANTS), BodyCoverage::default(), &[male_tan], &pool, |_| true);
        assert_eq!(plan.detected_tone, Some(("MaleTanOlive", ToneSource::BodyLower)));
        assert_eq!(plan.add_items[0].preferred[0].hash, 0x1D30_F999);

        let male_light = Item { hash: 0x952F_57C7, variant: USUAL_VARIANT };
        let plan = plan_npc_anatomy(false, body_coverage_for_kind(KIND_PANTS), BodyCoverage::default(), &[male_light], &pool, |_| true);
        assert_eq!(plan.detected_tone, Some(("MaleLightMed", ToneSource::BodyLower)));
        assert_eq!(plan.add_items[0].preferred[0].hash, 0xF0B4_20A0);

        let male_pale = Item { hash: 0x0254_8130, variant: USUAL_VARIANT };
        let plan = plan_npc_anatomy(false, body_coverage_for_kind(KIND_PANTS), BodyCoverage::default(), &[male_pale], &pool, |_| true);
        assert_eq!(plan.detected_tone, Some(("MalePale", ToneSource::BodyLower)));
        assert_eq!(plan.add_items[0].preferred[0].hash, 0x0E67_5C06);

        // G. `BARE_LOWER_TAG` classification: all ambient lower tones tagged, Lucia & Jason base untagged!
        assert!(!is_bare_lower_tagged(BASE_FEMALE_GENITALS.hash));
        assert!(!is_bare_lower_tagged(BASE_MALE_GENITALS.hash));
        assert!(is_bare_lower_tagged(0x1EE1_EFB2));
        assert!(is_bare_lower_tagged(0xCDA1_A082));
        assert!(is_bare_lower_tagged(0x2B55_A578));
        assert!(is_bare_lower_tagged(0xF4E0_C036));
        assert!(is_bare_lower_tagged(0x0E67_5C06));
        assert!(is_bare_lower_tagged(0xF0B4_20A0));
        assert!(is_bare_lower_tagged(0x1D30_F999));
        assert!(is_bare_lower_tagged(0x557E_EA34));
    }
}
