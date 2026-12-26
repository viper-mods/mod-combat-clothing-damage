//! Configuration, damage classification, granular per-slot toggles, slot selection,
//! cooldown throttling, and multi-stage clothing damage logic. Pure `no_std` + `alloc`
//! so all core mechanics can be exhaustively unit-tested on the host.

use alloc::collections::{BTreeMap, BTreeSet};
#[cfg(test)]
use alloc::format;
#[cfg(test)]
use alloc::string::String;
use alloc::vec::Vec;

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
    pub const fn label(self) -> &'static str {
        match self {
            DamageCategory::BladedMelee => "bladed melee",
            DamageCategory::ExplosionFire => "explosion / fire",
            DamageCategory::Firearm => "gunfire",
            DamageCategory::BluntMelee => "blunt / fists",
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

    pub const fn setting_key(self) -> &'static str {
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
}

/// Preset slot removal orders (disabled slots are automatically skipped).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PriorityPreset {
    /// Outerwear -> Top -> Headwear/Masks/Eyewear/Gloves/Bags/Acc/Jewelry -> Bottoms -> Shoes -> Underwear
    OuterwearFirst = 0,
    /// Masks/Headwear/Eyewear/Gloves/Bags/Acc/Jewelry -> Outerwear -> Top -> Bottoms -> Shoes -> Underwear
    AccessoriesFirst = 1,
    /// Top -> Outerwear -> Bottoms -> Shoes -> Accessories/Headwear/Masks/Jewelry -> Underwear
    TopFirst = 2,
    /// Bottoms -> Shoes -> Outerwear -> Top -> Accessories/Headwear/Masks/Jewelry -> Underwear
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
    pub slot_outerwear: bool,
    pub slot_top: bool,
    pub slot_bottoms: bool,
    pub slot_shoes: bool,
    pub slot_headwear: bool,
    pub slot_masks: bool,
    pub slot_eyewear: bool,
    pub slot_gloves: bool,
    pub slot_jewelry: bool,
    pub slot_bags: bool,
    pub slot_accessories: bool,
    pub slot_underwear: bool,
    pub excluded_hashes: BTreeSet<u32>,
    pub cooldown_ms: u32,
    pub min_damage_hp: u32,
    pub notify_damage: bool,
    pub notify_removal: bool,
    pub play_sfx: bool,
    pub auto_restore_on_death_reload: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            affect_player: true,
            affect_npcs: false,
            npc_radius_m: 20,
            chance_bladed: 45,
            chance_explosion: 55,
            chance_firearm: 20,
            chance_blunt: 15,
            priority: PriorityPreset::OuterwearFirst,
            random_order: false,
            damaged_before_removal: true,
            slot_outerwear: true,
            slot_top: true,
            slot_bottoms: true,
            slot_shoes: true,
            slot_headwear: true,
            slot_masks: true,
            slot_eyewear: true,
            slot_gloves: true,
            slot_jewelry: true,
            slot_bags: true,
            slot_accessories: true,
            slot_underwear: false,
            excluded_hashes: BTreeSet::new(),
            cooldown_ms: 1500,
            min_damage_hp: 3,
            notify_damage: true,
            notify_removal: true,
            play_sfx: true,
            auto_restore_on_death_reload: true,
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
        self.cooldown_ms = self.cooldown_ms.clamp(250, 10_000);
        self.min_damage_hp = self.min_damage_hp.clamp(1, 50);
        self
    }

    pub const fn slot_enabled(&self, slot: ClothingSlot) -> bool {
        match slot {
            ClothingSlot::Outerwear => self.slot_outerwear,
            ClothingSlot::Top => self.slot_top,
            ClothingSlot::Bottoms => self.slot_bottoms,
            ClothingSlot::Shoes => self.slot_shoes,
            ClothingSlot::Headwear => self.slot_headwear,
            ClothingSlot::Masks => self.slot_masks,
            ClothingSlot::Eyewear => self.slot_eyewear,
            ClothingSlot::Gloves => self.slot_gloves,
            ClothingSlot::Jewelry => self.slot_jewelry,
            ClothingSlot::Bags => self.slot_bags,
            ClothingSlot::Accessories => self.slot_accessories,
            ClothingSlot::Underwear => self.slot_underwear,
        }
    }

    pub fn set_slot_enabled(&mut self, slot: ClothingSlot, on: bool) {
        match slot {
            ClothingSlot::Outerwear => self.slot_outerwear = on,
            ClothingSlot::Top => self.slot_top = on,
            ClothingSlot::Bottoms => self.slot_bottoms = on,
            ClothingSlot::Shoes => self.slot_shoes = on,
            ClothingSlot::Headwear => self.slot_headwear = on,
            ClothingSlot::Masks => self.slot_masks = on,
            ClothingSlot::Eyewear => self.slot_eyewear = on,
            ClothingSlot::Gloves => self.slot_gloves = on,
            ClothingSlot::Jewelry => self.slot_jewelry = on,
            ClothingSlot::Bags => self.slot_bags = on,
            ClothingSlot::Accessories => self.slot_accessories = on,
            ClothingSlot::Underwear => self.slot_underwear = on,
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

    /// Serializes `[mod]` key-value pairs in TOML format for round-trip testing.
    #[cfg(test)]
    pub fn to_toml(&self) -> String {
        let hashes: Vec<String> = self.excluded_hashes.iter().map(|h| format!("{h:08X}")).collect();
        format!(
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
slot_outerwear = {}\n\
slot_top = {}\n\
slot_bottoms = {}\n\
slot_shoes = {}\n\
slot_headwear = {}\n\
slot_masks = {}\n\
slot_eyewear = {}\n\
slot_gloves = {}\n\
slot_jewelry = {}\n\
slot_bags = {}\n\
slot_accessories = {}\n\
slot_underwear = {}\n\
excluded_hashes = \"{}\"\n\
cooldown_ms = {}\n\
min_damage_hp = {}\n\
notify_damage = {}\n\
notify_removal = {}\n\
play_sfx = {}\n\
auto_restore_on_death_reload = {}\n",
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
            self.slot_outerwear,
            self.slot_top,
            self.slot_bottoms,
            self.slot_shoes,
            self.slot_headwear,
            self.slot_masks,
            self.slot_eyewear,
            self.slot_gloves,
            self.slot_jewelry,
            self.slot_bags,
            self.slot_accessories,
            self.slot_underwear,
            hashes.join(","),
            self.cooldown_ms,
            self.min_damage_hp,
            self.notify_damage,
            self.notify_removal,
            self.play_sfx,
            self.auto_restore_on_death_reload,
        )
    }

    /// Parses `[mod]` key-value pairs from a TOML string. Unknown keys are ignored.
    #[cfg(test)]
    pub fn from_toml(text: &str) -> Self {
        let mut cfg = Self::default();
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
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let key = k.trim();
            let val = v.trim().trim_matches('"');
            let parse_bool = |s: &str| match s {
                "true" | "1" | "yes" => Some(true),
                "false" | "0" | "no" => Some(false),
                _ => None,
            };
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
                "slot_outerwear" => if let Some(b) = parse_bool(val) { cfg.slot_outerwear = b; },
                "slot_top" => if let Some(b) = parse_bool(val) { cfg.slot_top = b; },
                "slot_bottoms" => if let Some(b) = parse_bool(val) { cfg.slot_bottoms = b; },
                "slot_shoes" => if let Some(b) = parse_bool(val) { cfg.slot_shoes = b; },
                "slot_headwear" => if let Some(b) = parse_bool(val) { cfg.slot_headwear = b; },
                "slot_masks" => if let Some(b) = parse_bool(val) { cfg.slot_masks = b; },
                "slot_eyewear" => if let Some(b) = parse_bool(val) { cfg.slot_eyewear = b; },
                "slot_gloves" => if let Some(b) = parse_bool(val) { cfg.slot_gloves = b; },
                "slot_jewelry" => if let Some(b) = parse_bool(val) { cfg.slot_jewelry = b; },
                "slot_bags" => if let Some(b) = parse_bool(val) { cfg.slot_bags = b; },
                "slot_accessories" => if let Some(b) = parse_bool(val) { cfg.slot_accessories = b; },
                "slot_underwear" | "strip_underwear" => if let Some(b) = parse_bool(val) { cfg.slot_underwear = b; },
                "excluded_hashes" => cfg.excluded_hashes = parse_hex_hash_list(val),
                "cooldown_ms" => if let Ok(n) = val.parse::<u32>() { cfg.cooldown_ms = n; },
                "min_damage_hp" => if let Ok(n) = val.parse::<u32>() { cfg.min_damage_hp = n; },
                "notify_damage" => if let Some(b) = parse_bool(val) { cfg.notify_damage = b; },
                "notify_removal" => if let Some(b) = parse_bool(val) { cfg.notify_removal = b; },
                "play_sfx" => if let Some(b) = parse_bool(val) { cfg.play_sfx = b; },
                "auto_restore_on_death_reload" => if let Some(b) = parse_bool(val) { cfg.auto_restore_on_death_reload = b; },
                _ => {}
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
/// Used as a fallback when an NPC's weapon hash is not in the player inventory catalog.
pub const fn classify_weapon_group_hash(group_hash: u32) -> Option<DamageCategory> {
    match group_hash {
        // Machine gun, Pistol, Revolver, Rifle, Shotgun, SMG, Sniper, Stun gun
        0x451B_04BC
        | 0x18D5_FA97
        | 0xBE5B_8969
        | 0x39D5_C192
        | 0x3343_1399
        | 0xC6E9_A5C5
        | 0xB7BB_D827
        | 0x2926_8262 => Some(DamageCategory::Firearm),
        // Thrown, Heavy (explosives / launchers)
        0x5C4C_5883 | 0xA27A_4F9F => Some(DamageCategory::ExplosionFire),
        // Melee
        0xD493_21D4 => Some(DamageCategory::BluntMelee),
        _ => None,
    }
}

/// Snapshot of a single nearby ped's combat/weapon state relative to a damaged victim.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AttackerObservation {
    pub distance_m: f32,
    /// True if this ped's `last_fired_ms` ticked within the recent gunshot window.
    pub fired_recently: bool,
    /// True if this ped is actively running `TaskKind::SHOOT`.
    pub is_shooting: bool,
    /// True if this ped is actively running `TaskKind::FIGHT`.
    pub is_fighting: bool,
    /// True if `IS_PED_ARMED(ped, 4)` (firearm bitmask) is set.
    pub armed_firearm: bool,
    /// Classified weapon category from catalog or `CWeaponInfo`, if known.
    pub weapon_category: Option<DamageCategory>,
}

/// Multi-signal damage classifier following GTA V / RAGE9 combat priority:
/// 1. Fire / active fire near victim -> `ExplosionFire`
/// 2. Active shooter (`fired_recently` or `is_shooting`) within 120m -> `ExplosionFire` if heavy/thrown, else `Firearm`
/// 3. Active close-quarters fighter (`is_fighting` within 4.5m) -> `BladedMelee` or `BluntMelee`
/// 4. Close-quarters bladed attacker (`<= 4.5m`) -> `BladedMelee`
/// 5. Ranged firearm-armed ped (`<= 100m`, `armed_firearm` or `Firearm` weapon) -> `Firearm`
/// 6. Fallback: massive burst (`>= 65 HP`) -> `ExplosionFire`, else `BluntMelee`.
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
/// per-slot toggles (`cfg.slot_enabled(p.slot)`).
pub fn select_target_piece(
    worn: &[WornPiece],
    damaged_items: &BTreeMap<u32, u8>,
    cfg: &Config,
    rng: &mut Rng,
) -> Option<WornPiece> {
    let eligible: Vec<WornPiece> = worn
        .iter()
        .copied()
        .filter(|p| cfg.slot_enabled(p.slot))
        .collect();
    if eligible.is_empty() {
        return None;
    }

    if cfg.random_order {
        let idx = rng.next_usize(eligible.len());
        return eligible.get(idx).copied();
    }

    for slot in cfg.priority.order() {
        if !cfg.slot_enabled(slot) {
            continue;
        }
        if cfg.damaged_before_removal {
            if let Some(p) = eligible
                .iter()
                .copied()
                .find(|p| p.slot == slot && damaged_items.get(&p.hash).copied().unwrap_or(0) > 0)
            {
                return Some(p);
            }
        }
        if let Some(p) = eligible.iter().copied().find(|p| p.slot == slot) {
            return Some(p);
        }
    }
    None
}

/// Outcome of applying a successful clothing-damage roll to a selected piece.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitOutcome {
    /// First stage in two-stage mode: garment is torn/frayed but still worn.
    Damaged(WornPiece),
    /// Garment is stripped from the ped.
    Removed(WornPiece),
}

/// Advances the damage state for `piece` according to `damaged_before_removal`.
pub fn apply_hit_stage(
    piece: WornPiece,
    damaged_items: &mut BTreeMap<u32, u8>,
    damaged_before_removal: bool,
) -> HitOutcome {
    if !damaged_before_removal {
        damaged_items.remove(&piece.hash);
        return HitOutcome::Removed(piece);
    }
    let stage = damaged_items.get(&piece.hash).copied().unwrap_or(0);
    if stage == 0 {
        damaged_items.insert(piece.hash, 1);
        HitOutcome::Damaged(piece)
    } else {
        damaged_items.remove(&piece.hash);
        HitOutcome::Removed(piece)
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
    /// Clear damage tracking only (e.g. model changed or no clothing was damaged).
    ClearOnly,
    /// Restore pristine outfit snapshot and clear damage tracking.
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

    /// Called on `GameEvent::PlayerSpawned` (after death, hospital respawn, save reload,
    /// mission restart, or character switch).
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

    /// Called when a large gap between poll ticks indicates a loading screen / savegame reload.
    pub fn on_poll_gap(&mut self, gap_ms: u64, now_ms: u64, enabled: bool, had_damage: bool) {
        if !enabled || gap_ms < RELOAD_GAP_MS {
            return;
        }
        self.saw_death = false;
        self.pending_at_ms = Some(now_ms.saturating_add(RESPAWN_SETTLE_MS));
        self.pending_apply_outfit = had_damage;
    }

    /// Evaluates whether a scheduled auto-restore is ready to fire now.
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
    fn damage_type_probability_scaling() {
        let cfg = Config::default();
        assert_eq!(effective_chance_pct(&cfg, DamageCategory::BladedMelee, 10.0), 45);
        assert_eq!(effective_chance_pct(&cfg, DamageCategory::BladedMelee, 25.0), 50);
        assert_eq!(effective_chance_pct(&cfg, DamageCategory::BladedMelee, 50.0), 56);
        assert_eq!(effective_chance_pct(&cfg, DamageCategory::ExplosionFire, 10.0), 55);
        assert_eq!(effective_chance_pct(&cfg, DamageCategory::ExplosionFire, 60.0), 69);
        assert_eq!(effective_chance_pct(&cfg, DamageCategory::Firearm, 10.0), 20);
        assert_eq!(effective_chance_pct(&cfg, DamageCategory::BluntMelee, 10.0), 15);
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

        let armed_cop = AttackerObservation {
            distance_m: 30.0,
            fired_recently: false,
            is_shooting: false,
            is_fighting: false,
            armed_firearm: true,
            weapon_category: None,
        };
        let brawler = AttackerObservation {
            distance_m: 1.8,
            fired_recently: false,
            is_shooting: false,
            is_fighting: true,
            armed_firearm: false,
            weapon_category: Some(DamageCategory::BluntMelee),
        };
        assert_eq!(
            classify_hit_multi(false, false, 12.0, &[brawler, armed_cop]),
            DamageCategory::BluntMelee
        );
        assert_eq!(classify_weapon_group_hash(0x18D5_FA97), Some(DamageCategory::Firearm));
    }

    #[test]
    fn per_slot_toggles_exclude_disabled_slots() {
        let mut rng = Rng::new(42);
        let damaged = BTreeMap::new();
        let mut worn = sample_outfit();
        let cfg = Config {
            slot_masks: false,
            slot_jewelry: false,
            slot_accessories: false,
            ..Config::default()
        };

        let expected = [
            ClothingSlot::Outerwear,
            ClothingSlot::Top,
            ClothingSlot::Bottoms,
            ClothingSlot::Shoes,
        ];
        for slot in expected {
            let pick = select_target_piece(&worn, &damaged, &cfg, &mut rng).expect("piece");
            assert_eq!(pick.slot, slot);
            worn.retain(|p| p.hash != pick.hash);
        }
        // Masks, Jewelry, Accessories, and Underwear are all disabled -> None.
        assert_eq!(select_target_piece(&worn, &damaged, &cfg, &mut rng), None);
    }

    #[test]
    fn priority_order_respects_preset_and_underwear_toggle() {
        let mut rng = Rng::new(42);
        let damaged = BTreeMap::new();
        let mut worn = sample_outfit();
        let cfg = Config::default();

        let expected = [
            ClothingSlot::Outerwear,
            ClothingSlot::Top,
            ClothingSlot::Masks,
            ClothingSlot::Accessories,
            ClothingSlot::Jewelry,
            ClothingSlot::Bottoms,
            ClothingSlot::Shoes,
        ];
        for slot in expected {
            let pick = select_target_piece(&worn, &damaged, &cfg, &mut rng).expect("piece");
            assert_eq!(pick.slot, slot);
            worn.retain(|p| p.hash != pick.hash);
        }
        assert_eq!(select_target_piece(&worn, &damaged, &cfg, &mut rng), None);

        let cfg_undies = Config { slot_underwear: true, ..cfg };
        let pick = select_target_piece(&worn, &damaged, &cfg_undies, &mut rng).expect("underwear");
        assert_eq!(pick.slot, ClothingSlot::Underwear);
    }

    #[test]
    fn random_order_respects_slot_toggles() {
        let mut rng = Rng::new(1337);
        let damaged = BTreeMap::new();
        let worn = sample_outfit();
        let cfg = Config {
            random_order: true,
            slot_masks: false,
            slot_jewelry: false,
            ..Config::default()
        };
        let mut seen = BTreeSet::new();
        for _ in 0..50 {
            let pick = select_target_piece(&worn, &damaged, &cfg, &mut rng).expect("piece");
            assert_ne!(pick.slot, ClothingSlot::Underwear);
            assert_ne!(pick.slot, ClothingSlot::Masks);
            assert_ne!(pick.slot, ClothingSlot::Jewelry);
            seen.insert(pick.slot);
        }
        assert!(seen.len() >= 4, "random order should cover enabled slots, saw {seen:?}");
    }

    #[test]
    fn two_stage_damage_then_removal_and_direct_removal() {
        let piece = WornPiece { hash: 0x1004, variant: 1, slot: ClothingSlot::Outerwear };
        let mut damaged = BTreeMap::new();
        assert_eq!(apply_hit_stage(piece, &mut damaged, true), HitOutcome::Damaged(piece));
        assert_eq!(apply_hit_stage(piece, &mut damaged, true), HitOutcome::Removed(piece));
        assert_eq!(apply_hit_stage(piece, &mut damaged, false), HitOutcome::Removed(piece));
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
    fn config_toml_round_trip_with_slots_and_excluded_hashes() {
        let orig = Config {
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
            slot_outerwear: true,
            slot_top: false,
            slot_bottoms: true,
            slot_shoes: false,
            slot_headwear: false,
            slot_masks: false,
            slot_eyewear: true,
            slot_gloves: false,
            slot_jewelry: false,
            slot_bags: true,
            slot_accessories: false,
            slot_underwear: true,
            excluded_hashes: BTreeSet::from([0x1234_ABCD, 0xDEAD_BEEF]),
            cooldown_ms: 2250,
            min_damage_hp: 5,
            notify_damage: false,
            notify_removal: true,
            play_sfx: false,
            auto_restore_on_death_reload: false,
        };
        let toml = orig.to_toml();
        let parsed = Config::from_toml(&toml);
        assert_eq!(parsed, orig);
    }

    #[test]
    fn auto_restore_machine_handles_death_respawn_reload_and_toggle_off() {
        let mut sm = AutoRestoreMachine::default();

        // 1. Death -> Respawn with same model & prior damage -> waits settle window, then RestoreOutfit.
        sm.on_player_died();
        sm.on_player_spawned(10_000, true, true, true);
        assert_eq!(sm.poll_ready(10_500, true, true), RestoreTrigger::None);
        assert_eq!(sm.poll_ready(11_500, false, true), RestoreTrigger::None); // not alive yet
        assert_eq!(sm.poll_ready(11_500, true, true), RestoreTrigger::RestoreOutfit);
        assert_eq!(sm.poll_ready(12_000, true, true), RestoreTrigger::None); // one-shot

        // 2. Character switch (different model) -> ClearOnly (never applies wrong character's outfit).
        sm.on_player_spawned(20_000, true, true, false);
        assert_eq!(sm.poll_ready(21_500, true, true), RestoreTrigger::ClearOnly);

        // 3. Loading screen / savegame reload gap (>= 4000ms) with damage -> RestoreOutfit.
        sm.on_poll_gap(500, 25_000, true, true);
        assert_eq!(sm.poll_ready(30_000, true, true), RestoreTrigger::None);
        sm.on_poll_gap(4_500, 30_000, true, true);
        assert_eq!(sm.poll_ready(31_499, true, true), RestoreTrigger::None);
        assert_eq!(sm.poll_ready(31_500, true, true), RestoreTrigger::RestoreOutfit);

        // 4. Toggle OFF preserves damage state (never schedules or triggers auto-restore).
        sm.on_player_died();
        sm.on_player_spawned(40_000, false, true, true);
        sm.on_poll_gap(6_000, 40_000, false, true);
        assert_eq!(sm.poll_ready(50_000, true, false), RestoreTrigger::None);
    }

    #[test]
    fn config_clamps_out_of_range_values() {
        let bad = "[mod]\nchance_bladed = 250\nnpc_radius_m = 999\ncooldown_ms = 5\nmin_damage_hp = 0\n";
        let parsed = Config::from_toml(bad);
        assert_eq!(parsed.chance_bladed, 100);
        assert_eq!(parsed.npc_radius_m, 60);
        assert_eq!(parsed.cooldown_ms, 250);
        assert_eq!(parsed.min_damage_hp, 1);
    }
}
