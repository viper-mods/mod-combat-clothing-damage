//! Configuration, damage classification, per-profile (Jason / Lucia / NPC)
//! Clothing HP & per-slot toggles, slot selection, cooldown throttling, and
//! multi-stage clothing damage logic. Pure `no_std` + `alloc` so all core
//! mechanics can be exhaustively unit-tested on the host.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

/// Which character profile applies to a ped for Clothing HP and Clothing Slots.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TargetProfile {
    Jason,
    Lucia,
    Npc,
}

impl TargetProfile {
    pub const fn label(self) -> &'static str {
        match self {
            TargetProfile::Jason => "Jason",
            TargetProfile::Lucia => "Lucia",
            TargetProfile::Npc => "NPCs",
        }
    }

    pub const fn key_prefix(self) -> &'static str {
        match self {
            TargetProfile::Jason => "jason",
            TargetProfile::Lucia => "lucia",
            TargetProfile::Npc => "npc",
        }
    }

    pub const fn default_clothing_hp(self) -> u32 {
        match self {
            TargetProfile::Jason => 50,
            TargetProfile::Lucia => 50,
            TargetProfile::Npc => 25,
        }
    }
}

/// Combat damage category used to look up clothing-damage probability.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DamageCategory {
    /// Knives, machetes, hatchets, axes, blades, sharp melee weapons.
    BladedMelee,
    /// Explosions, grenades, rockets, fire, molotovs.
    ExplosionFire,
    /// Pistols, SMGs, rifles, shotguns, snipers, machine guns.
    Firearm,
    /// Fists, kicks, bats, crowbars, blunt melee weapons, general impact.
    BluntMelee,
}

impl DamageCategory {
    pub const ALL: [DamageCategory; 4] = [
        DamageCategory::BladedMelee,
        DamageCategory::ExplosionFire,
        DamageCategory::Firearm,
        DamageCategory::BluntMelee,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            DamageCategory::BladedMelee => "bladed melee",
            DamageCategory::ExplosionFire => "explosion / fire",
            DamageCategory::Firearm => "gunfire",
            DamageCategory::BluntMelee => "blunt / fists",
        }
    }

    pub const fn menu_title(self) -> &'static str {
        match self {
            DamageCategory::BladedMelee => "Bladed / Sharp Melee",
            DamageCategory::ExplosionFire => "Explosions / Fire",
            DamageCategory::Firearm => "Firearms / Bullets",
            DamageCategory::BluntMelee => "Fists / Blunt Melee",
        }
    }

    pub const fn default_chance(self) -> u8 {
        match self {
            DamageCategory::BladedMelee => 45,
            DamageCategory::ExplosionFire => 55,
            DamageCategory::Firearm => 20,
            DamageCategory::BluntMelee => 15,
        }
    }
}

/// Granular removable clothing slot categories (never includes hair, skin, body parts,
/// tattoos, makeup, piercings, nails, or anchor/technical accessories).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ClothingSlot {
    Outerwear,
    Top,
    Bottoms,
    Shoes,
    Headwear,
    Masks,
    Eyewear,
    Gloves,
    Jewelry,
    Bags,
    Accessories,
    Underwear,
}

impl ClothingSlot {
    pub const ALL: [ClothingSlot; 12] = [
        ClothingSlot::Outerwear,
        ClothingSlot::Top,
        ClothingSlot::Bottoms,
        ClothingSlot::Shoes,
        ClothingSlot::Headwear,
        ClothingSlot::Masks,
        ClothingSlot::Eyewear,
        ClothingSlot::Gloves,
        ClothingSlot::Jewelry,
        ClothingSlot::Bags,
        ClothingSlot::Accessories,
        ClothingSlot::Underwear,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            ClothingSlot::Outerwear => "Outerwear / Jackets",
            ClothingSlot::Top => "Tops / Shirts",
            ClothingSlot::Bottoms => "Bottoms / Pants",
            ClothingSlot::Shoes => "Shoes / Footwear",
            ClothingSlot::Headwear => "Headwear / Hats",
            ClothingSlot::Masks => "Masks",
            ClothingSlot::Eyewear => "Eyewear / Glasses",
            ClothingSlot::Gloves => "Gloves",
            ClothingSlot::Jewelry => "Jewelry",
            ClothingSlot::Bags => "Bags",
            ClothingSlot::Accessories => "Accessories / Gear",
            ClothingSlot::Underwear => "Underwear",
        }
    }

    pub const fn short_label(self) -> &'static str {
        match self {
            ClothingSlot::Outerwear => "Outerwear",
            ClothingSlot::Top => "Top",
            ClothingSlot::Bottoms => "Bottoms",
            ClothingSlot::Shoes => "Footwear",
            ClothingSlot::Headwear => "Headwear",
            ClothingSlot::Masks => "Mask",
            ClothingSlot::Eyewear => "Eyewear",
            ClothingSlot::Gloves => "Gloves",
            ClothingSlot::Jewelry => "Jewelry",
            ClothingSlot::Bags => "Bag",
            ClothingSlot::Accessories => "Accessory",
            ClothingSlot::Underwear => "Underwear",
        }
    }

    /// Legacy (shared) TOML key name (`slot_outerwear`, etc.).
    pub const fn legacy_key(self) -> &'static str {
        match self {
            ClothingSlot::Outerwear => "slot_outerwear",
            ClothingSlot::Top => "slot_top",
            ClothingSlot::Bottoms => "slot_bottoms",
            ClothingSlot::Shoes => "slot_shoes",
            ClothingSlot::Headwear => "slot_headwear",
            ClothingSlot::Masks => "slot_masks",
            ClothingSlot::Eyewear => "slot_eyewear",
            ClothingSlot::Gloves => "slot_gloves",
            ClothingSlot::Jewelry => "slot_jewelry",
            ClothingSlot::Bags => "slot_bags",
            ClothingSlot::Accessories => "slot_accessories",
            ClothingSlot::Underwear => "slot_underwear",
        }
    }

    /// Per-profile TOML key name (e.g. `jason_slot_masks`, `lucia_slot_top`, `npc_slot_shoes`).
    pub fn profile_key(self, profile: TargetProfile) -> String {
        format!("{}_{}", profile.key_prefix(), self.legacy_key())
    }
}

/// Independent per-slot enable/disable flags for one profile (Jason, Lucia, or NPCs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlotToggles {
    pub outerwear: bool,
    pub top: bool,
    pub bottoms: bool,
    pub shoes: bool,
    pub headwear: bool,
    pub masks: bool,
    pub eyewear: bool,
    pub gloves: bool,
    pub jewelry: bool,
    pub bags: bool,
    pub accessories: bool,
    pub underwear: bool,
}

impl Default for SlotToggles {
    fn default() -> Self {
        Self {
            outerwear: true,
            top: true,
            bottoms: true,
            shoes: true,
            headwear: true,
            masks: true,
            eyewear: true,
            gloves: true,
            jewelry: true,
            bags: true,
            accessories: true,
            underwear: false,
        }
    }
}

impl SlotToggles {
    pub const fn enabled(&self, slot: ClothingSlot) -> bool {
        match slot {
            ClothingSlot::Outerwear => self.outerwear,
            ClothingSlot::Top => self.top,
            ClothingSlot::Bottoms => self.bottoms,
            ClothingSlot::Shoes => self.shoes,
            ClothingSlot::Headwear => self.headwear,
            ClothingSlot::Masks => self.masks,
            ClothingSlot::Eyewear => self.eyewear,
            ClothingSlot::Gloves => self.gloves,
            ClothingSlot::Jewelry => self.jewelry,
            ClothingSlot::Bags => self.bags,
            ClothingSlot::Accessories => self.accessories,
            ClothingSlot::Underwear => self.underwear,
        }
    }

    pub fn set(&mut self, slot: ClothingSlot, on: bool) {
        match slot {
            ClothingSlot::Outerwear => self.outerwear = on,
            ClothingSlot::Top => self.top = on,
            ClothingSlot::Bottoms => self.bottoms = on,
            ClothingSlot::Shoes => self.shoes = on,
            ClothingSlot::Headwear => self.headwear = on,
            ClothingSlot::Masks => self.masks = on,
            ClothingSlot::Eyewear => self.eyewear = on,
            ClothingSlot::Gloves => self.gloves = on,
            ClothingSlot::Jewelry => self.jewelry = on,
            ClothingSlot::Bags => self.bags = on,
            ClothingSlot::Accessories => self.accessories = on,
            ClothingSlot::Underwear => self.underwear = on,
        }
    }

    #[cfg(test)]
    pub fn set_all(&mut self, on: bool, include_underwear: bool) {
        for slot in ClothingSlot::ALL {
            if slot == ClothingSlot::Underwear && !include_underwear {
                continue;
            }
            self.set(slot, on);
        }
    }
}

/// Preset slot removal orders (disabled slots are automatically skipped).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PriorityPreset {
    OuterwearFirst = 0,
    AccessoriesFirst = 1,
    TopFirst = 2,
    BottomsFirst = 3,
}

impl PriorityPreset {
    pub const ALL: [PriorityPreset; 4] = [
        PriorityPreset::OuterwearFirst,
        PriorityPreset::AccessoriesFirst,
        PriorityPreset::TopFirst,
        PriorityPreset::BottomsFirst,
    ];

    pub fn from_index(idx: usize) -> Self {
        Self::ALL.get(idx).copied().unwrap_or(PriorityPreset::OuterwearFirst)
    }

    pub const fn as_index(self) -> usize {
        self as usize
    }

    pub const fn label(self) -> &'static str {
        match self {
            PriorityPreset::OuterwearFirst => "Outerwear > Top > Gear > Pants > Shoes",
            PriorityPreset::AccessoriesFirst => "Gear > Outerwear > Top > Pants > Shoes",
            PriorityPreset::TopFirst => "Top > Outerwear > Pants > Shoes > Gear",
            PriorityPreset::BottomsFirst => "Pants > Shoes > Outerwear > Top > Gear",
        }
    }

    pub const fn key(self) -> &'static str {
        match self {
            PriorityPreset::OuterwearFirst => "outerwear_first",
            PriorityPreset::AccessoriesFirst => "accessories_first",
            PriorityPreset::TopFirst => "top_first",
            PriorityPreset::BottomsFirst => "bottoms_first",
        }
    }

    pub fn from_key(s: &str) -> Self {
        match s.trim() {
            "accessories_first" => PriorityPreset::AccessoriesFirst,
            "top_first" => PriorityPreset::TopFirst,
            "bottoms_first" => PriorityPreset::BottomsFirst,
            _ => PriorityPreset::OuterwearFirst,
        }
    }

    pub fn order(self) -> [ClothingSlot; 12] {
        match self {
            PriorityPreset::OuterwearFirst => [
                ClothingSlot::Outerwear,
                ClothingSlot::Top,
                ClothingSlot::Headwear,
                ClothingSlot::Masks,
                ClothingSlot::Eyewear,
                ClothingSlot::Gloves,
                ClothingSlot::Bags,
                ClothingSlot::Accessories,
                ClothingSlot::Jewelry,
                ClothingSlot::Bottoms,
                ClothingSlot::Shoes,
                ClothingSlot::Underwear,
            ],
            PriorityPreset::AccessoriesFirst => [
                ClothingSlot::Headwear,
                ClothingSlot::Masks,
                ClothingSlot::Eyewear,
                ClothingSlot::Gloves,
                ClothingSlot::Bags,
                ClothingSlot::Accessories,
                ClothingSlot::Jewelry,
                ClothingSlot::Outerwear,
                ClothingSlot::Top,
                ClothingSlot::Bottoms,
                ClothingSlot::Shoes,
                ClothingSlot::Underwear,
            ],
            PriorityPreset::TopFirst => [
                ClothingSlot::Top,
                ClothingSlot::Outerwear,
                ClothingSlot::Bottoms,
                ClothingSlot::Shoes,
                ClothingSlot::Headwear,
                ClothingSlot::Masks,
                ClothingSlot::Eyewear,
                ClothingSlot::Gloves,
                ClothingSlot::Bags,
                ClothingSlot::Accessories,
                ClothingSlot::Jewelry,
                ClothingSlot::Underwear,
            ],
            PriorityPreset::BottomsFirst => [
                ClothingSlot::Bottoms,
                ClothingSlot::Shoes,
                ClothingSlot::Outerwear,
                ClothingSlot::Top,
                ClothingSlot::Headwear,
                ClothingSlot::Masks,
                ClothingSlot::Eyewear,
                ClothingSlot::Gloves,
                ClothingSlot::Bags,
                ClothingSlot::Accessories,
                ClothingSlot::Jewelry,
                ClothingSlot::Underwear,
            ],
        }
    }
}

/// Parses a comma- or whitespace-separated list of hex item hashes (e.g. `"0x1234ABCD, 5678EF01"`).
pub fn parse_hex_hash_list(raw: &str) -> BTreeSet<u32> {
    let mut out = BTreeSet::new();
    for tok in raw.split(|c: char| c == ',' || c.is_whitespace()) {
        let t = tok.trim().trim_start_matches("0x").trim_start_matches("0X");
        if t.is_empty() {
            continue;
        }
        if let Ok(h) = u32::from_str_radix(t, 16) {
            if h != 0 {
                out.insert(h);
            }
        }
    }
    out
}

/// Preset NPC SFX range values in meters (`0` = Unlimited).
pub const NPC_SFX_RANGE_PRESETS: [u32; 7] = [10, 15, 20, 25, 30, 50, 0];

/// Cycles `npc_sfx_range_m` through `10 m -> 15 m -> 20 m -> 25 m -> 30 m -> 50 m -> Unlimited -> 10 m`.
pub fn cycle_npc_sfx_range(cur: u32) -> u32 {
    if cur == 0 {
        return NPC_SFX_RANGE_PRESETS[0];
    }
    for &p in &NPC_SFX_RANGE_PRESETS {
        if p == 0 {
            return 0;
        }
        if p > cur {
            return p;
        }
    }
    0
}

/// Returns `true` if `dist_m` is within `max_range_m` (`0` = Unlimited).
#[inline]
pub fn within_sfx_range(dist_m: f32, max_range_m: u32) -> bool {
    if dist_m.is_nan() {
        return false;
    }
    max_range_m == 0 || dist_m.max(0.0) <= max_range_m as f32
}

/// Persisted mod settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub enabled: bool,
    pub affect_player: bool,
    pub affect_npcs: bool,
    pub npc_radius_m: u32,
    pub chance_bladed: u8,
    pub chance_explosion: u8,
    pub chance_firearm: u8,
    pub chance_blunt: u8,
    pub priority: PriorityPreset,
    pub random_order: bool,
    pub damaged_before_removal: bool,
    /// Per-garment Clothing HP durability (`0` = instant 1-hit removal).
    pub jason_clothing_hp: u32,
    pub lucia_clothing_hp: u32,
    pub npc_clothing_hp: u32,
    /// Independent per-slot toggles for Jason, Lucia, and NPCs.
    pub jason_slots: SlotToggles,
    pub lucia_slots: SlotToggles,
    pub npc_slots: SlotToggles,
    pub excluded_hashes: BTreeSet<u32>,
    pub cooldown_ms: u32,
    pub min_damage_hp: u32,
    pub notify_damage: bool,
    pub notify_removal: bool,
    /// Independent tear/rip SFX toggle for Jason & Lucia.
    pub player_play_sfx: bool,
    /// Independent tear/rip SFX toggle for nearby NPCs.
    pub npc_play_sfx: bool,
    /// Max audible range in meters for NPC tear/rip SFX (`0` = Unlimited; default `25 m`).
    pub npc_sfx_range_m: u32,
    /// Low-overhead 3D directional stereo panning & inverse-square rolloff for NPC tear SFX.
    pub npc_sfx_3d: bool,
    pub auto_restore_on_death_reload: bool,
    /// Keeps 1 unobtrusive gender-matched resident anchor on Jason/Lucia when the last
    /// wearable garment is stripped so equipping armor or Hat/Glasses/Mask never triggers
    /// RAGE9's 0-clothing default-outfit reset.
    pub anti_reset_anchor: bool,
    /// Automatically repairs combat clothing damage & clears any leftover anti-reset anchor
    /// when opening the native Safehouse Wardrobe so Wardrobe outfit saving always succeeds.
    pub auto_repair_on_wardrobe_open: bool,
    /// Opt-in: equips randomized gender-matched native RAGE9 body details (`bodynipples` /
    /// `bodygenitals`) on stripped adult NPCs (inherits each NPC's own native skin tone).
    pub npc_anatomical_details: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            affect_player: true,
            affect_npcs: false,
            npc_radius_m: 20,
            chance_bladed: DamageCategory::BladedMelee.default_chance(),
            chance_explosion: DamageCategory::ExplosionFire.default_chance(),
            chance_firearm: DamageCategory::Firearm.default_chance(),
            chance_blunt: DamageCategory::BluntMelee.default_chance(),
            priority: PriorityPreset::OuterwearFirst,
            random_order: false,
            damaged_before_removal: true,
            jason_clothing_hp: TargetProfile::Jason.default_clothing_hp(),
            lucia_clothing_hp: TargetProfile::Lucia.default_clothing_hp(),
            npc_clothing_hp: TargetProfile::Npc.default_clothing_hp(),
            jason_slots: SlotToggles::default(),
            lucia_slots: SlotToggles::default(),
            npc_slots: SlotToggles::default(),
            excluded_hashes: BTreeSet::new(),
            cooldown_ms: 1500,
            min_damage_hp: 3,
            notify_damage: true,
            notify_removal: true,
            player_play_sfx: true,
            npc_play_sfx: true,
            npc_sfx_range_m: 25,
            npc_sfx_3d: true,
            auto_restore_on_death_reload: true,
            anti_reset_anchor: true,
            auto_repair_on_wardrobe_open: true,
            npc_anatomical_details: false,
        }
    }
}

impl Config {
    pub fn clamp(mut self) -> Self {
        self.npc_radius_m = self.npc_radius_m.clamp(5, 60);
        self.chance_bladed = self.chance_bladed.min(100);
        self.chance_explosion = self.chance_explosion.min(100);
        self.chance_firearm = self.chance_firearm.min(100);
        self.chance_blunt = self.chance_blunt.min(100);
        self.jason_clothing_hp = self.jason_clothing_hp.min(500);
        self.lucia_clothing_hp = self.lucia_clothing_hp.min(500);
        self.npc_clothing_hp = self.npc_clothing_hp.min(500);
        self.cooldown_ms = self.cooldown_ms.clamp(250, 10_000);
        self.min_damage_hp = self.min_damage_hp.clamp(1, 50);
        if self.npc_sfx_range_m != 0 {
            self.npc_sfx_range_m = self.npc_sfx_range_m.clamp(5, 120);
        }
        self
    }

    /// Returns `true` if tear/rip SFX should fire for `is_player` at distance `dist_m`.
    /// When an NPC is outside `npc_sfx_range_m` (`!= 0`), returns `false` immediately.
    #[inline]
    pub fn should_play_sfx(&self, is_player: bool, dist_m: f32) -> bool {
        if is_player {
            self.player_play_sfx
        } else {
            self.npc_play_sfx && within_sfx_range(dist_m, self.npc_sfx_range_m)
        }
    }

    pub const fn clothing_hp(&self, profile: TargetProfile) -> u32 {
        match profile {
            TargetProfile::Jason => self.jason_clothing_hp,
            TargetProfile::Lucia => self.lucia_clothing_hp,
            TargetProfile::Npc => self.npc_clothing_hp,
        }
    }

    pub fn set_clothing_hp(&mut self, profile: TargetProfile, hp: u32) {
        let clamped = hp.min(500);
        match profile {
            TargetProfile::Jason => self.jason_clothing_hp = clamped,
            TargetProfile::Lucia => self.lucia_clothing_hp = clamped,
            TargetProfile::Npc => self.npc_clothing_hp = clamped,
        }
    }

    pub const fn slots(&self, profile: TargetProfile) -> &SlotToggles {
        match profile {
            TargetProfile::Jason => &self.jason_slots,
            TargetProfile::Lucia => &self.lucia_slots,
            TargetProfile::Npc => &self.npc_slots,
        }
    }

    pub fn slots_mut(&mut self, profile: TargetProfile) -> &mut SlotToggles {
        match profile {
            TargetProfile::Jason => &mut self.jason_slots,
            TargetProfile::Lucia => &mut self.lucia_slots,
            TargetProfile::Npc => &mut self.npc_slots,
        }
    }

    pub const fn base_chance(&self, cat: DamageCategory) -> u8 {
        match cat {
            DamageCategory::BladedMelee => self.chance_bladed,
            DamageCategory::ExplosionFire => self.chance_explosion,
            DamageCategory::Firearm => self.chance_firearm,
            DamageCategory::BluntMelee => self.chance_blunt,
        }
    }

    pub fn set_chance(&mut self, cat: DamageCategory, pct: u8) {
        let clamped = pct.min(100);
        match cat {
            DamageCategory::BladedMelee => self.chance_bladed = clamped,
            DamageCategory::ExplosionFire => self.chance_explosion = clamped,
            DamageCategory::Firearm => self.chance_firearm = clamped,
            DamageCategory::BluntMelee => self.chance_blunt = clamped,
        }
    }

    /// Serializes `[mod]` key-value pairs in TOML format for round-trip testing.
    #[cfg(test)]
    pub fn to_toml(&self) -> String {
        let hashes: Vec<String> = self.excluded_hashes.iter().map(|h| format!("{h:08X}")).collect();
        let mut out = format!(
            "[mod]\n\
enabled = {}\n\
affect_player = {}\n\
affect_npcs = {}\n\
npc_radius_m = {}\n\
chance_bladed = {}\n\
chance_explosion = {}\n\
chance_firearm = {}\n\
chance_blunt = {}\n\
priority = \"{}\"\n\
random_order = {}\n\
damaged_before_removal = {}\n\
jason_clothing_hp = {}\n\
lucia_clothing_hp = {}\n\
npc_clothing_hp = {}\n",
            self.enabled,
            self.affect_player,
            self.affect_npcs,
            self.npc_radius_m,
            self.chance_bladed,
            self.chance_explosion,
            self.chance_firearm,
            self.chance_blunt,
            self.priority.key(),
            self.random_order,
            self.damaged_before_removal,
            self.jason_clothing_hp,
            self.lucia_clothing_hp,
            self.npc_clothing_hp,
        );
        for profile in [TargetProfile::Jason, TargetProfile::Lucia, TargetProfile::Npc] {
            let toggles = self.slots(profile);
            for slot in ClothingSlot::ALL {
                out.push_str(&format!("{} = {}\n", slot.profile_key(profile), toggles.enabled(slot)));
            }
        }
        out.push_str(&format!(
            "excluded_hashes = \"{}\"\n\
cooldown_ms = {}\n\
min_damage_hp = {}\n\
notify_damage = {}\n\
notify_removal = {}\n\
player_play_sfx = {}\n\
npc_play_sfx = {}\n\
npc_sfx_range_m = {}\n\
npc_sfx_3d = {}\n\
auto_restore_on_death_reload = {}\n\
anti_reset_anchor = {}\n\
auto_repair_on_wardrobe_open = {}\n\
npc_anatomical_details = {}\n",
            hashes.join(","),
            self.cooldown_ms,
            self.min_damage_hp,
            self.notify_damage,
            self.notify_removal,
            self.player_play_sfx,
            self.npc_play_sfx,
            self.npc_sfx_range_m,
            self.npc_sfx_3d,
            self.auto_restore_on_death_reload,
            self.anti_reset_anchor,
            self.auto_repair_on_wardrobe_open,
            self.npc_anatomical_details,
        ));
        out
    }

    /// Parses `[mod]` key-value pairs from a TOML string. Supports backwards-compatible
    /// legacy `clothing_hp`, `slot_*`, and `strip_underwear` keys.
    #[cfg(test)]
    pub fn from_toml(text: &str) -> Self {
        let mut cfg = Self::default();
        let mut pairs: Vec<(&str, &str)> = Vec::new();
        let mut in_mod = true;
        for raw in text.lines() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                in_mod = line == "[mod]";
                continue;
            }
            if !in_mod {
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                pairs.push((k.trim(), v.trim().trim_matches('"')));
            }
        }
        let parse_bool = |s: &str| match s {
            "true" | "1" | "yes" => Some(true),
            "false" | "0" | "no" => Some(false),
            _ => None,
        };

        // Pass 1: legacy shared keys (applied as baseline before explicit overrides).
        for &(key, val) in &pairs {
            match key {
                "clothing_hp" => if let Ok(n) = val.parse::<u32>() {
                    cfg.jason_clothing_hp = n;
                    cfg.lucia_clothing_hp = n;
                    cfg.npc_clothing_hp = n;
                },
                "strip_underwear" => if let Some(b) = parse_bool(val) {
                    cfg.jason_slots.underwear = b;
                    cfg.lucia_slots.underwear = b;
                    cfg.npc_slots.underwear = b;
                },
                "play_sfx" => if let Some(b) = parse_bool(val) {
                    cfg.player_play_sfx = b;
                    cfg.npc_play_sfx = b;
                },
                _ => {
                    for slot in ClothingSlot::ALL {
                        if key == slot.legacy_key() {
                            if let Some(b) = parse_bool(val) {
                                cfg.jason_slots.set(slot, b);
                                cfg.lucia_slots.set(slot, b);
                                cfg.npc_slots.set(slot, b);
                            }
                        }
                    }
                }
            }
        }

        // Pass 2: explicit keys & per-profile overrides.
        for &(key, val) in &pairs {
            match key {
                "enabled" => if let Some(b) = parse_bool(val) { cfg.enabled = b; },
                "affect_player" => if let Some(b) = parse_bool(val) { cfg.affect_player = b; },
                "affect_npcs" => if let Some(b) = parse_bool(val) { cfg.affect_npcs = b; },
                "npc_radius_m" => if let Ok(n) = val.parse::<u32>() { cfg.npc_radius_m = n; },
                "chance_bladed" => if let Ok(n) = val.parse::<u8>() { cfg.chance_bladed = n; },
                "chance_explosion" => if let Ok(n) = val.parse::<u8>() { cfg.chance_explosion = n; },
                "chance_firearm" => if let Ok(n) = val.parse::<u8>() { cfg.chance_firearm = n; },
                "chance_blunt" => if let Ok(n) = val.parse::<u8>() { cfg.chance_blunt = n; },
                "priority" => cfg.priority = PriorityPreset::from_key(val),
                "random_order" => if let Some(b) = parse_bool(val) { cfg.random_order = b; },
                "damaged_before_removal" => if let Some(b) = parse_bool(val) { cfg.damaged_before_removal = b; },
                "jason_clothing_hp" => if let Ok(n) = val.parse::<u32>() { cfg.jason_clothing_hp = n; },
                "lucia_clothing_hp" => if let Ok(n) = val.parse::<u32>() { cfg.lucia_clothing_hp = n; },
                "npc_clothing_hp" => if let Ok(n) = val.parse::<u32>() { cfg.npc_clothing_hp = n; },
                "excluded_hashes" => cfg.excluded_hashes = parse_hex_hash_list(val),
                "cooldown_ms" => if let Ok(n) = val.parse::<u32>() { cfg.cooldown_ms = n; },
                "min_damage_hp" => if let Ok(n) = val.parse::<u32>() { cfg.min_damage_hp = n; },
                "notify_damage" => if let Some(b) = parse_bool(val) { cfg.notify_damage = b; },
                "notify_removal" => if let Some(b) = parse_bool(val) { cfg.notify_removal = b; },
                "player_play_sfx" => if let Some(b) = parse_bool(val) { cfg.player_play_sfx = b; },
                "npc_play_sfx" => if let Some(b) = parse_bool(val) { cfg.npc_play_sfx = b; },
                "npc_sfx_range_m" => if let Ok(n) = val.parse::<u32>() { cfg.npc_sfx_range_m = n; },
                "npc_sfx_3d" => if let Some(b) = parse_bool(val) { cfg.npc_sfx_3d = b; },
                "auto_restore_on_death_reload" => if let Some(b) = parse_bool(val) { cfg.auto_restore_on_death_reload = b; },
                "anti_reset_anchor" => if let Some(b) = parse_bool(val) { cfg.anti_reset_anchor = b; },
                "auto_repair_on_wardrobe_open" => if let Some(b) = parse_bool(val) { cfg.auto_repair_on_wardrobe_open = b; },
                "npc_anatomical_details" => if let Some(b) = parse_bool(val) { cfg.npc_anatomical_details = b; },
                _ => {
                    for profile in [TargetProfile::Jason, TargetProfile::Lucia, TargetProfile::Npc] {
                        if let Some(rest) = key.strip_prefix(profile.key_prefix()).and_then(|s| s.strip_prefix('_')) {
                            for slot in ClothingSlot::ALL {
                                if rest == slot.legacy_key() {
                                    if let Some(b) = parse_bool(val) {
                                        cfg.slots_mut(profile).set(slot, b);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        cfg.clamp()
    }
}

/// Computes effective damage chance (0..=100%) scaled gently by hit severity:
/// - Light grazing hit (`damage_hp < 15`): base chance
/// - Solid hit (`15..40` HP): +10% relative boost
/// - Heavy hit (`>= 40` HP): +25% relative boost
/// A 0% configured chance ALWAYS stays 0%.
pub fn effective_chance_pct(cfg: &Config, category: DamageCategory, damage_hp: f32) -> u8 {
    let base = cfg.base_chance(category) as u32;
    if base == 0 {
        return 0;
    }
    let scaled = if damage_hp >= 40.0 {
        (base * 125 + 50) / 100
    } else if damage_hp >= 15.0 {
        (base * 110 + 50) / 100
    } else {
        base
    };
    scaled.min(100) as u8
}

/// Classifies a weapon name + group into a combat damage category.
pub fn classify_weapon_group(group: &str, name: &str) -> DamageCategory {
    let g = group.to_ascii_lowercase();
    let n = name.to_ascii_lowercase();
    if g == "heavy"
        || g == "thrown"
        || n.contains("grenade")
        || n.contains("molotov")
        || n.contains("rpg")
        || n.contains("rocket")
        || n.contains("launcher")
        || n.contains("bomb")
        || n.contains("flare")
        || n.contains("mine")
        || n.contains("c4")
    {
        return DamageCategory::ExplosionFire;
    }
    if matches!(
        g.as_str(),
        "pistol" | "revolver" | "smg" | "rifle" | "shotgun" | "machine gun" | "sniper" | "stun gun"
    ) {
        return DamageCategory::Firearm;
    }
    if is_bladed_weapon_name(&n) {
        return DamageCategory::BladedMelee;
    }
    DamageCategory::BluntMelee
}

/// Returns true if a weapon name indicates a sharp/bladed melee weapon.
pub fn is_bladed_weapon_name(lower_name: &str) -> bool {
    const BLADES: &[&str] = &[
        "knife", "machete", "hatchet", "axe", "dagger", "switchblade",
        "cleaver", "bottle", "sword", "blade", "katana", "razor", "scissor",
        "bayonet", "shanker", "shiv",
    ];
    BLADES.iter().any(|k| lower_name.contains(k))
}

/// Classifies a RAGE9 `CWeaponInfo` weapon group hash directly.
pub const fn classify_weapon_group_hash(group_hash: u32) -> Option<DamageCategory> {
    match group_hash {
        0x451B_04BC
        | 0x18D5_FA97
        | 0xBE5B_8969
        | 0x39D5_C192
        | 0x3343_1399
        | 0xC6E9_A5C5
        | 0xB7BB_D827
        | 0x2926_8262 => Some(DamageCategory::Firearm),
        0x5C4C_5883 | 0xA27A_4F9F => Some(DamageCategory::ExplosionFire),
        0xD493_21D4 => Some(DamageCategory::BluntMelee),
        _ => None,
    }
}

/// Snapshot of a single nearby ped's combat/weapon state relative to a damaged victim.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AttackerObservation {
    pub distance_m: f32,
    pub fired_recently: bool,
    pub is_shooting: bool,
    pub is_fighting: bool,
    pub armed_firearm: bool,
    pub weapon_category: Option<DamageCategory>,
}

/// Multi-signal damage classifier following GTA V / RAGE9 combat priority.
pub fn classify_hit_multi(
    on_fire: bool,
    nearby_fire: bool,
    damage_hp: f32,
    attackers: &[AttackerObservation],
) -> DamageCategory {
    if on_fire || nearby_fire {
        return DamageCategory::ExplosionFire;
    }

    let mut best_shooter: Option<&AttackerObservation> = None;
    for a in attackers {
        if a.distance_m <= 120.0 && (a.fired_recently || a.is_shooting) {
            let better = match best_shooter {
                None => true,
                Some(b) => {
                    (a.fired_recently && !b.fired_recently)
                        || (a.fired_recently == b.fired_recently && a.distance_m < b.distance_m)
                }
            };
            if better {
                best_shooter = Some(a);
            }
        }
    }
    if let Some(shooter) = best_shooter {
        return match shooter.weapon_category {
            Some(DamageCategory::ExplosionFire) => DamageCategory::ExplosionFire,
            _ => DamageCategory::Firearm,
        };
    }

    let mut close_fighter: Option<&AttackerObservation> = None;
    for a in attackers {
        if a.distance_m <= 4.5 && a.is_fighting {
            if close_fighter.map_or(true, |b| a.distance_m < b.distance_m) {
                close_fighter = Some(a);
            }
        }
    }
    if let Some(fighter) = close_fighter {
        return match fighter.weapon_category {
            Some(DamageCategory::BladedMelee) => DamageCategory::BladedMelee,
            Some(DamageCategory::Firearm) => DamageCategory::Firearm,
            _ => DamageCategory::BluntMelee,
        };
    }

    if attackers
        .iter()
        .any(|a| a.distance_m <= 4.5 && a.weapon_category == Some(DamageCategory::BladedMelee))
    {
        return DamageCategory::BladedMelee;
    }

    if attackers.iter().any(|a| {
        a.distance_m <= 100.0
            && (a.armed_firearm || a.weapon_category == Some(DamageCategory::Firearm))
    }) {
        return DamageCategory::Firearm;
    }

    if damage_hp >= 65.0
        || attackers
            .iter()
            .any(|a| a.distance_m <= 60.0 && a.weapon_category == Some(DamageCategory::ExplosionFire))
    {
        return DamageCategory::ExplosionFire;
    }

    DamageCategory::BluntMelee
}

/// A worn removable clothing piece with its item hash and classified slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WornPiece {
    pub hash: u32,
    pub variant: u32,
    pub slot: ClothingSlot,
}

/// Minimal xorshift64* PRNG for `#![no_std]` probability rolls & random slot order.
#[derive(Clone, Debug)]
pub struct Rng {
    state: u64,
}

impl Rng {
    pub const fn new(seed: u64) -> Self {
        Self {
            state: if seed == 0 { 0x9E37_79B9_7F4A_7C15 } else { seed },
        }
    }

    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.state = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    pub fn next_usize(&mut self, bound: usize) -> usize {
        if bound == 0 {
            0
        } else {
            (self.next_u64() as usize) % bound
        }
    }

    pub fn roll_pct(&mut self, chance_pct: u8) -> bool {
        if chance_pct == 0 {
            return false;
        }
        if chance_pct >= 100 {
            return true;
        }
        (self.next_u64() % 100) < (chance_pct as u64)
    }
}

/// Selects the next clothing piece to damage or remove, strictly respecting
/// the active profile's per-slot toggles (`slots.enabled(p.slot)`).
pub fn select_target_piece(
    worn: &[WornPiece],
    item_hp: &BTreeMap<u32, f32>,
    slots: &SlotToggles,
    priority: PriorityPreset,
    random_order: bool,
    rng: &mut Rng,
) -> Option<WornPiece> {
    let eligible: Vec<WornPiece> = worn
        .iter()
        .copied()
        .filter(|p| slots.enabled(p.slot))
        .collect();
    if eligible.is_empty() {
        return None;
    }

    if random_order {
        let idx = rng.next_usize(eligible.len());
        return eligible.get(idx).copied();
    }

    for slot in priority.order() {
        if !slots.enabled(slot) {
            continue;
        }
        // Finish already-damaged garments in this slot before starting a fresh one.
        if let Some(p) = eligible
            .iter()
            .copied()
            .find(|p| p.slot == slot && item_hp.contains_key(&p.hash))
        {
            return Some(p);
        }
        if let Some(p) = eligible.iter().copied().find(|p| p.slot == slot) {
            return Some(p);
        }
    }
    None
}

/// Outcome of applying a successful clothing-damage hit to a selected piece.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitOutcome {
    /// Garment took damage / frayed but still has remaining HP.
    Damaged {
        piece: WornPiece,
        remaining_hp: u32,
        max_hp: u32,
    },
    /// Garment HP depleted (or instant removal) -> stripped from the ped.
    Removed(WornPiece),
}

/// Applies `damage_hp` to `piece` against the profile's `max_clothing_hp` pool.
///
/// - `max_clothing_hp == 0`: instant 1-hit removal (or 2-hit fray -> remove when
///   `damaged_before_removal` is ON).
/// - `max_clothing_hp > 0`: subtracts `damage_hp` from the garment's remaining HP.
///   When HP reaches `<= 0`: removes immediately unless `damaged_before_removal` is ON
///   and the garment was completely pristine before this hit (in which case it frays
///   at `1 HP` so the next hit strips it).
pub fn apply_hit_damage(
    piece: WornPiece,
    damage_hp: f32,
    max_clothing_hp: u32,
    damaged_before_removal: bool,
    item_hp: &mut BTreeMap<u32, f32>,
) -> HitOutcome {
    let dmg = damage_hp.max(1.0);
    if max_clothing_hp == 0 {
        if !damaged_before_removal {
            item_hp.remove(&piece.hash);
            return HitOutcome::Removed(piece);
        }
        if item_hp.contains_key(&piece.hash) {
            item_hp.remove(&piece.hash);
            return HitOutcome::Removed(piece);
        }
        item_hp.insert(piece.hash, 1.0);
        return HitOutcome::Damaged {
            piece,
            remaining_hp: 1,
            max_hp: 0,
        };
    }

    let was_pristine = !item_hp.contains_key(&piece.hash);
    let current = item_hp
        .get(&piece.hash)
        .copied()
        .unwrap_or(max_clothing_hp as f32);
    let next = current - dmg;

    if next <= 0.0 {
        if damaged_before_removal && was_pristine {
            item_hp.insert(piece.hash, 1.0);
            HitOutcome::Damaged {
                piece,
                remaining_hp: 1,
                max_hp: max_clothing_hp,
            }
        } else {
            item_hp.remove(&piece.hash);
            HitOutcome::Removed(piece)
        }
    } else {
        item_hp.insert(piece.hash, next);
        let rem = (next as u32).max(1);
        HitOutcome::Damaged {
            piece,
            remaining_hp: rem,
            max_hp: max_clothing_hp,
        }
    }
}

/// Per-ped cooldown / anti-spam gate.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CooldownGate {
    last_trigger_ms: Option<u64>,
}

impl CooldownGate {
    pub fn ready(&self, now_ms: u64, cooldown_ms: u32) -> bool {
        match self.last_trigger_ms {
            None => true,
            Some(prev) => now_ms.saturating_sub(prev) >= cooldown_ms as u64,
        }
    }

    pub fn record(&mut self, now_ms: u64) {
        self.last_trigger_ms = Some(now_ms);
    }

    pub fn reset(&mut self) {
        self.last_trigger_ms = None;
    }
}

/// Settle delay after respawn/reload before applying the pristine outfit so the
/// game finishes hospital fade-in / load transition without overwriting our restore.
pub const RESPAWN_SETTLE_MS: u64 = 1500;
/// Minimum tick gap (ms) treated as a loading screen / savegame reload pause.
pub const RELOAD_GAP_MS: u64 = 4000;

/// Action returned by [`AutoRestoreMachine::poll_ready`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestoreTrigger {
    None,
    ClearOnly,
    RestoreOutfit,
}

/// Deterministic state machine tracking player death/respawn and save-reload transitions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AutoRestoreMachine {
    saw_death: bool,
    pending_at_ms: Option<u64>,
    pending_apply_outfit: bool,
}

impl AutoRestoreMachine {
    pub fn on_player_died(&mut self) {
        self.saw_death = true;
    }

    pub fn on_player_spawned(
        &mut self,
        now_ms: u64,
        enabled: bool,
        had_damage: bool,
        same_model: bool,
    ) {
        self.saw_death = false;
        if !enabled {
            return;
        }
        self.pending_at_ms = Some(now_ms.saturating_add(RESPAWN_SETTLE_MS));
        self.pending_apply_outfit = had_damage && same_model;
    }

    pub fn on_poll_gap(&mut self, gap_ms: u64, now_ms: u64, enabled: bool, had_damage: bool) {
        if !enabled || gap_ms < RELOAD_GAP_MS {
            return;
        }
        self.saw_death = false;
        self.pending_at_ms = Some(now_ms.saturating_add(RESPAWN_SETTLE_MS));
        self.pending_apply_outfit = had_damage;
    }

    pub fn poll_ready(&mut self, now_ms: u64, is_alive: bool, enabled: bool) -> RestoreTrigger {
        if !enabled {
            self.pending_at_ms = None;
            self.pending_apply_outfit = false;
            return RestoreTrigger::None;
        }
        let Some(at) = self.pending_at_ms else {
            return RestoreTrigger::None;
        };
        if !is_alive || now_ms < at {
            return RestoreTrigger::None;
        }
        self.pending_at_ms = None;
        let apply = self.pending_apply_outfit;
        self.pending_apply_outfit = false;
        if apply {
            RestoreTrigger::RestoreOutfit
        } else {
            RestoreTrigger::ClearOnly
        }
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// Returns `true` when removing the current piece would drop a protagonist to 0 remaining
/// wearable items and no anchor accessory is worn yet, so attaching a resident anchor is needed
/// to prevent RAGE9's 0-clothing default-outfit reset on armor/accessory changes.
pub const fn needs_anti_reset_anchor(
    enabled: bool,
    remaining_wearables: usize,
    already_has_anchor: bool,
) -> bool {
    enabled && remaining_wearables == 0 && !already_has_anchor
}

/// Returns which leftover anti-reset anchor hashes currently worn on the player should be
/// automatically stripped now that the player is wearing normal clothing (`wearable_count > 0`).
///
/// - Never strips an anchor while the player is bare (`wearable_count == 0`).
/// - Preserves any anchor hash that was already present in `original_pre_combat_hashes`
///   (unless it matches `injected_anchor`).
/// - Always clears our own `injected_anchor` and the two primary CCD-injected anchors
///   (`0x71FA_0D78` Lucia's restricted prison anklet, `0xBD78_0BCC` Jason's bangle) whenever
///   normal clothing returns (including leftovers from prior sessions), plus any of the 5
///   known anchors that appeared after combat began.
pub fn auto_clear_anchors_for_clothed_player(
    worn_hashes: &[u32],
    wearable_count: usize,
    injected_anchor: Option<u32>,
    player_damaged: bool,
    original_pre_combat_hashes: Option<&[u32]>,
    known_anchors: &[u32],
    primary_injected_anchors: &[u32],
) -> Vec<u32> {
    if wearable_count == 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    for &h in worn_hashes {
        if !known_anchors.contains(&h) || out.contains(&h) {
            continue;
        }
        let was_original = original_pre_combat_hashes.is_some_and(|orig| orig.contains(&h));
        let is_ours = injected_anchor == Some(h);
        let is_primary = primary_injected_anchors.contains(&h);
        let clear = is_ours || (!was_original && (is_primary || player_damaged));
        if clear {
            out.push(h);
        }
    }
    out
}

/// Returns all known anti-reset anchor hashes currently worn on the player (for explicit
/// 1-click `Repair Outfit & Clear Anchor (Fix Wardrobe Save)` and Wardrobe-open repair).
pub fn collect_worn_anchors(worn_hashes: &[u32], known_anchors: &[u32]) -> Vec<u32> {
    let mut out = Vec::new();
    for &h in worn_hashes {
        if known_anchors.contains(&h) && !out.contains(&h) {
            out.push(h);
        }
    }
    out
}

/// Action returned by [`WardrobeRepairMachine::poll`] when the native Safehouse Wardrobe opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WardrobeAction {
    None,
    /// Player has combat damage + a pristine snapshot -> restore snapshot & clear anchors.
    RestoreAndClear,
    /// Player has no snapshot (or isn't damaged), but wears a leftover anchor -> strip anchors.
    ClearAnchorsOnly,
}

/// Rising-edge detector for GTA VI's native Safehouse Wardrobe (`SHOP_MENU` `0x4CE0_2008`):
/// triggers repair/anchor-clear ONCE when the Wardrobe opens (never fighting the player while
/// browsing tabs), with a short debounce against UI transitions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WardrobeRepairMachine {
    was_open: bool,
    last_repair_ms: Option<u64>,
}

impl WardrobeRepairMachine {
    const DEBOUNCE_MS: u64 = 1500;

    pub fn poll(
        &mut self,
        now_ms: u64,
        wardrobe_open: bool,
        enabled: bool,
        player_damaged: bool,
        has_snapshot: bool,
        has_leftover_anchor: bool,
    ) -> WardrobeAction {
        let rising_edge = wardrobe_open && !self.was_open;
        self.was_open = wardrobe_open;
        if !enabled || !rising_edge {
            return WardrobeAction::None;
        }
        if let Some(prev) = self.last_repair_ms {
            if now_ms.saturating_sub(prev) < Self::DEBOUNCE_MS {
                return WardrobeAction::None;
            }
        }
        let action = if player_damaged && has_snapshot {
            WardrobeAction::RestoreAndClear
        } else if has_leftover_anchor || player_damaged {
            WardrobeAction::ClearAnchorsOnly
        } else {
            WardrobeAction::None
        };
        if action != WardrobeAction::None {
            self.last_repair_ms = Some(now_ms);
        }
        action
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_outfit() -> Vec<WornPiece> {
        alloc::vec![
            WornPiece { hash: 0x1001, variant: 1, slot: ClothingSlot::Shoes },
            WornPiece { hash: 0x1002, variant: 1, slot: ClothingSlot::Bottoms },
            WornPiece { hash: 0x1003, variant: 1, slot: ClothingSlot::Top },
            WornPiece { hash: 0x1004, variant: 1, slot: ClothingSlot::Outerwear },
            WornPiece { hash: 0x1005, variant: 1, slot: ClothingSlot::Masks },
            WornPiece { hash: 0x1006, variant: 1, slot: ClothingSlot::Jewelry },
            WornPiece { hash: 0x1007, variant: 1, slot: ClothingSlot::Accessories },
            WornPiece { hash: 0x1008, variant: 1, slot: ClothingSlot::Underwear },
        ]
    }

    #[test]
    fn damage_type_probability_scaling_and_min_max_snap() {
        let mut cfg = Config::default();
        assert_eq!(effective_chance_pct(&cfg, DamageCategory::BladedMelee, 10.0), 45);
        assert_eq!(effective_chance_pct(&cfg, DamageCategory::BladedMelee, 25.0), 50);
        assert_eq!(effective_chance_pct(&cfg, DamageCategory::BladedMelee, 50.0), 56);
        assert_eq!(effective_chance_pct(&cfg, DamageCategory::ExplosionFire, 10.0), 55);
        assert_eq!(effective_chance_pct(&cfg, DamageCategory::Firearm, 10.0), 20);
        assert_eq!(effective_chance_pct(&cfg, DamageCategory::BluntMelee, 10.0), 15);

        // Snap to Min (0%) and Max (100%).
        cfg.set_chance(DamageCategory::Firearm, 0);
        assert_eq!(effective_chance_pct(&cfg, DamageCategory::Firearm, 80.0), 0);
        cfg.set_chance(DamageCategory::Firearm, 100);
        assert_eq!(effective_chance_pct(&cfg, DamageCategory::Firearm, 5.0), 100);
    }

    #[test]
    fn weapon_and_hit_classification() {
        assert_eq!(classify_weapon_group("Melee", "Machete"), DamageCategory::BladedMelee);
        assert_eq!(classify_weapon_group("Melee", "Baseball Bat"), DamageCategory::BluntMelee);
        assert_eq!(classify_weapon_group("Rifle", "Carbine Rifle"), DamageCategory::Firearm);
        assert_eq!(classify_weapon_group("Heavy", "RPG"), DamageCategory::ExplosionFire);

        let bystander = AttackerObservation {
            distance_m: 1.5,
            fired_recently: false,
            is_shooting: false,
            is_fighting: false,
            armed_firearm: false,
            weapon_category: None,
        };
        let npc_shooter = AttackerObservation {
            distance_m: 60.0,
            fired_recently: true,
            is_shooting: false,
            is_fighting: false,
            armed_firearm: true,
            weapon_category: None,
        };
        assert_eq!(
            classify_hit_multi(false, false, 18.0, &[bystander, npc_shooter]),
            DamageCategory::Firearm
        );
        assert_eq!(classify_weapon_group_hash(0x18D5_FA97), Some(DamageCategory::Firearm));
    }

    #[test]
    fn separate_profile_slots_for_jason_lucia_and_npcs() {
        let mut rng = Rng::new(42);
        let item_hp = BTreeMap::new();
        let worn = sample_outfit();
        let mut cfg = Config::default();
        cfg.jason_slots.outerwear = false;
        cfg.lucia_slots.outerwear = true;
        cfg.npc_slots.set_all(false, true);
        cfg.npc_slots.top = true;

        let jason_pick = select_target_piece(&worn, &item_hp, cfg.slots(TargetProfile::Jason), cfg.priority, false, &mut rng).unwrap();
        assert_eq!(jason_pick.slot, ClothingSlot::Top);

        let lucia_pick = select_target_piece(&worn, &item_hp, cfg.slots(TargetProfile::Lucia), cfg.priority, false, &mut rng).unwrap();
        assert_eq!(lucia_pick.slot, ClothingSlot::Outerwear);

        let npc_pick = select_target_piece(&worn, &item_hp, cfg.slots(TargetProfile::Npc), cfg.priority, false, &mut rng).unwrap();
        assert_eq!(npc_pick.slot, ClothingSlot::Top);
    }

    #[test]
    fn clothing_hp_durability_and_instant_mode() {
        let piece = WornPiece { hash: 0x1004, variant: 1, slot: ClothingSlot::Outerwear };
        let mut item_hp = BTreeMap::new();

        // 50 HP garment: 20 HP hit -> 30 HP left; 20 HP hit -> 10 HP left; 15 HP hit -> Removed.
        assert_eq!(
            apply_hit_damage(piece, 20.0, 50, true, &mut item_hp),
            HitOutcome::Damaged { piece, remaining_hp: 30, max_hp: 50 }
        );
        assert_eq!(
            apply_hit_damage(piece, 20.0, 50, true, &mut item_hp),
            HitOutcome::Damaged { piece, remaining_hp: 10, max_hp: 50 }
        );
        assert_eq!(
            apply_hit_damage(piece, 15.0, 50, true, &mut item_hp),
            HitOutcome::Removed(piece)
        );
        assert!(!item_hp.contains_key(&piece.hash));

        // Massive 1-shot hit on pristine garment with damaged_before_removal=true frays first, then removes.
        assert_eq!(
            apply_hit_damage(piece, 80.0, 25, true, &mut item_hp),
            HitOutcome::Damaged { piece, remaining_hp: 1, max_hp: 25 }
        );
        assert_eq!(
            apply_hit_damage(piece, 5.0, 25, true, &mut item_hp),
            HitOutcome::Removed(piece)
        );

        // Instant mode (clothing_hp=0, damaged_before_removal=false) strips in 1 hit.
        assert_eq!(
            apply_hit_damage(piece, 5.0, 0, false, &mut item_hp),
            HitOutcome::Removed(piece)
        );
    }

    #[test]
    fn random_order_respects_profile_slot_toggles() {
        let mut rng = Rng::new(1337);
        let item_hp = BTreeMap::new();
        let worn = sample_outfit();
        let mut slots = SlotToggles::default();
        slots.masks = false;
        slots.jewelry = false;
        let mut seen = BTreeSet::new();
        for _ in 0..50 {
            let pick = select_target_piece(&worn, &item_hp, &slots, PriorityPreset::OuterwearFirst, true, &mut rng).unwrap();
            assert_ne!(pick.slot, ClothingSlot::Underwear);
            assert_ne!(pick.slot, ClothingSlot::Masks);
            assert_ne!(pick.slot, ClothingSlot::Jewelry);
            seen.insert(pick.slot);
        }
        assert!(seen.len() >= 4, "random order should cover enabled slots, saw {seen:?}");
    }

    #[test]
    fn cooldown_anti_spam_throttling() {
        let mut gate = CooldownGate::default();
        assert!(gate.ready(1000, 1500));
        gate.record(1000);
        assert!(!gate.ready(2499, 1500));
        assert!(gate.ready(2500, 1500));
    }

    #[test]
    fn config_toml_round_trip_and_legacy_migration() {
        let mut orig = Config {
            enabled: false,
            affect_player: true,
            affect_npcs: true,
            npc_radius_m: 35,
            chance_bladed: 60,
            chance_explosion: 80,
            chance_firearm: 25,
            chance_blunt: 10,
            priority: PriorityPreset::TopFirst,
            random_order: true,
            damaged_before_removal: false,
            jason_clothing_hp: 75,
            lucia_clothing_hp: 40,
            npc_clothing_hp: 15,
            jason_slots: SlotToggles::default(),
            lucia_slots: SlotToggles::default(),
            npc_slots: SlotToggles::default(),
            excluded_hashes: BTreeSet::from([0x1234_ABCD, 0xDEAD_BEEF]),
            cooldown_ms: 2250,
            min_damage_hp: 5,
            notify_damage: false,
            notify_removal: true,
            player_play_sfx: true,
            npc_play_sfx: false,
            npc_sfx_range_m: 30,
            npc_sfx_3d: false,
            auto_restore_on_death_reload: false,
            anti_reset_anchor: false,
            auto_repair_on_wardrobe_open: false,
            npc_anatomical_details: true,
        };
        orig.jason_slots.masks = false;
        orig.lucia_slots.jewelry = false;
        orig.npc_slots.underwear = true;

        let toml = orig.to_toml();
        let parsed = Config::from_toml(&toml);
        assert_eq!(parsed, orig);

        // Legacy keys migrate cleanly to all three profiles while respecting explicit overrides.
        let legacy = "[mod]\nclothing_hp = 60\nslot_masks = false\nstrip_underwear = true\nplay_sfx = false\nlucia_clothing_hp = 35\njason_slot_masks = true\nplayer_play_sfx = true\n";
        let migrated = Config::from_toml(legacy);
        assert_eq!(migrated.jason_clothing_hp, 60);
        assert_eq!(migrated.lucia_clothing_hp, 35);
        assert_eq!(migrated.npc_clothing_hp, 60);
        assert!(migrated.jason_slots.masks);
        assert!(!migrated.lucia_slots.masks);
        assert!(!migrated.npc_slots.masks);
        assert!(migrated.jason_slots.underwear && migrated.lucia_slots.underwear && migrated.npc_slots.underwear);
        assert!(migrated.player_play_sfx);
        assert!(!migrated.npc_play_sfx);
    }

    #[test]
    fn player_and_npc_sfx_toggles_and_range_culling_are_independent() {
        let mut cfg = Config::default();
        assert!(cfg.player_play_sfx);
        assert!(cfg.npc_play_sfx);
        assert_eq!(cfg.npc_sfx_range_m, 25);
        assert!(cfg.npc_sfx_3d);

        // Player ON, NPC OFF -> player plays, NPC suppressed at any distance.
        cfg.player_play_sfx = true;
        cfg.npc_play_sfx = false;
        assert!(cfg.should_play_sfx(true, 0.0));
        assert!(!cfg.should_play_sfx(false, 2.0));

        // Player OFF, NPC ON -> player suppressed, NPC respects npc_sfx_range_m.
        cfg.player_play_sfx = false;
        cfg.npc_play_sfx = true;
        cfg.npc_sfx_range_m = 20;
        assert!(!cfg.should_play_sfx(true, 0.0));
        assert!(cfg.should_play_sfx(false, 19.9));
        assert!(cfg.should_play_sfx(false, 20.0));
        assert!(!cfg.should_play_sfx(false, 20.1));

        // Unlimited range (`0`) allows any finite distance.
        cfg.npc_sfx_range_m = 0;
        assert!(cfg.should_play_sfx(false, 95.0));
        assert!(!cfg.should_play_sfx(false, f32::NAN));

        // Range preset cycle order: 10 -> 15 -> 20 -> 25 -> 30 -> 50 -> 0 -> 10.
        assert_eq!(cycle_npc_sfx_range(10), 15);
        assert_eq!(cycle_npc_sfx_range(15), 20);
        assert_eq!(cycle_npc_sfx_range(20), 25);
        assert_eq!(cycle_npc_sfx_range(25), 30);
        assert_eq!(cycle_npc_sfx_range(30), 50);
        assert_eq!(cycle_npc_sfx_range(50), 0);
        assert_eq!(cycle_npc_sfx_range(0), 10);
    }

    #[test]
    fn auto_restore_machine_handles_death_respawn_reload_and_toggle_off() {
        let mut sm = AutoRestoreMachine::default();

        sm.on_player_died();
        sm.on_player_spawned(10_000, true, true, true);
        assert_eq!(sm.poll_ready(10_500, true, true), RestoreTrigger::None);
        assert_eq!(sm.poll_ready(11_500, false, true), RestoreTrigger::None);
        assert_eq!(sm.poll_ready(11_500, true, true), RestoreTrigger::RestoreOutfit);
        assert_eq!(sm.poll_ready(12_000, true, true), RestoreTrigger::None);

        sm.on_player_spawned(20_000, true, true, false);
        assert_eq!(sm.poll_ready(21_500, true, true), RestoreTrigger::ClearOnly);

        sm.on_poll_gap(4_500, 30_000, true, true);
        assert_eq!(sm.poll_ready(31_500, true, true), RestoreTrigger::RestoreOutfit);

        sm.on_player_died();
        sm.on_player_spawned(40_000, false, true, true);
        assert_eq!(sm.poll_ready(50_000, true, false), RestoreTrigger::None);
    }

    #[test]
    fn config_clamps_out_of_range_values() {
        let bad = "[mod]\nchance_bladed = 250\njason_clothing_hp = 9999\nnpc_radius_m = 999\ncooldown_ms = 5\nmin_damage_hp = 0\nnpc_sfx_range_m = 999\n";
        let parsed = Config::from_toml(bad);
        assert_eq!(parsed.chance_bladed, 100);
        assert_eq!(parsed.jason_clothing_hp, 500);
        assert_eq!(parsed.npc_radius_m, 60);
        assert_eq!(parsed.cooldown_ms, 250);
        assert_eq!(parsed.min_damage_hp, 1);
        assert_eq!(parsed.npc_sfx_range_m, 120);

        // `0` means Unlimited and must NOT be clamped up to 5.
        let unlim = Config::from_toml("[mod]\nnpc_sfx_range_m = 0\n");
        assert_eq!(unlim.npc_sfx_range_m, 0);
    }

    #[test]
    fn anti_reset_anchor_triggers_only_when_zero_wearables_remain_without_anchor() {
        assert!(needs_anti_reset_anchor(true, 0, false));
        assert!(!needs_anti_reset_anchor(true, 1, false));
        assert!(!needs_anti_reset_anchor(true, 0, true));
        assert!(!needs_anti_reset_anchor(false, 0, false));
    }

    #[test]
    fn auto_clear_leftover_anchor_strips_when_clothed_and_keeps_while_bare() {
        const KNOWN: [u32; 5] = [0xBD78_0BCC, 0x3C0C_BB33, 0x82F4_0164, 0x71FA_0D78, 0x2416_B112];
        const PRIMARY: [u32; 2] = [0xBD78_0BCC, 0x71FA_0D78];

        // While bare (0 wearables), NEVER auto-clear the anchor.
        assert!(auto_clear_anchors_for_clothed_player(
            &[0x71FA_0D78],
            0,
            Some(0x71FA_0D78),
            true,
            None,
            &KNOWN,
            &PRIMARY,
        )
        .is_empty());

        // Once normal clothes return (wearable_count > 0), Lucia's injected prison anklet MUST be cleared!
        assert_eq!(
            auto_clear_anchors_for_clothed_player(
                &[0x1111_0001, 0x71FA_0D78],
                1,
                Some(0x71FA_0D78),
                true,
                Some(&[0x1111_0001]),
                &KNOWN,
                &PRIMARY,
            ),
            alloc::vec![0x71FA_0D78]
        );

        // Even after a restart/reload (injected_anchor == None, player_damaged == false),
        // a leftover primary anchor (0x71FA_0D78 or 0xBD78_0BCC) worn with clothes is auto-cleared!
        assert_eq!(
            auto_clear_anchors_for_clothed_player(
                &[0x1111_0001, 0xBD78_0BCC],
                2,
                None,
                false,
                None,
                &KNOWN,
                &PRIMARY,
            ),
            alloc::vec![0xBD78_0BCC]
        );

        // A ring the player genuinely wore BEFORE combat is preserved if not injected by us.
        assert!(auto_clear_anchors_for_clothed_player(
            &[0x1111_0001, 0x2416_B112],
            2,
            None,
            true,
            Some(&[0x1111_0001, 0x2416_B112]),
            &KNOWN,
            &PRIMARY,
        )
        .is_empty());

        // Explicit 1-click collect_worn_anchors finds ALL 5 anchor hashes unconditionally.
        assert_eq!(
            collect_worn_anchors(&[0x1111_0001, 0x71FA_0D78, 0x2416_B112], &KNOWN),
            alloc::vec![0x71FA_0D78, 0x2416_B112]
        );
    }

    #[test]
    fn wardrobe_open_machine_triggers_once_on_rising_edge_and_debounces() {
        let mut sm = WardrobeRepairMachine::default();

        // Closed -> nothing.
        assert_eq!(sm.poll(1000, false, true, true, true, true), WardrobeAction::None);

        // Rising edge with combat damage + snapshot -> RestoreAndClear!
        assert_eq!(
            sm.poll(2000, true, true, true, true, true),
            WardrobeAction::RestoreAndClear
        );

        // Staying open while browsing tabs -> NEVER re-triggers!
        assert_eq!(sm.poll(2200, true, true, true, true, true), WardrobeAction::None);
        assert_eq!(sm.poll(5000, true, true, true, true, true), WardrobeAction::None);

        // Close Wardrobe -> reopen within debounce (1500 ms after last_repair_ms=2000) is past now at 5200.
        assert_eq!(sm.poll(5100, false, true, false, false, true), WardrobeAction::None);
        // Reopen with leftover anchor only (no damage/snapshot) -> ClearAnchorsOnly!
        assert_eq!(
            sm.poll(5200, true, true, false, false, true),
            WardrobeAction::ClearAnchorsOnly
        );

        // Close & reopen immediately within 1500 ms debounce -> suppressed.
        assert_eq!(sm.poll(5500, false, true, false, false, true), WardrobeAction::None);
        assert_eq!(sm.poll(6000, true, true, false, false, true), WardrobeAction::None);

        // Toggle OFF -> never triggers.
        assert_eq!(sm.poll(8000, false, false, true, true, true), WardrobeAction::None);
        assert_eq!(sm.poll(9000, true, false, true, true, true), WardrobeAction::None);
    }
}
