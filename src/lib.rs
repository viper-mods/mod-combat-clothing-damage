//! Combat Clothing Damage: dynamic combat clothing tearing & removal for Jason,
//! Lucia, and optional nearby NPCs.
//!
//! Uses RAGE9's native outfit item APIs (`Outfit::of`, `Ped::take_off`, `Outfit::apply`)
//! with O(1) on-demand `PIECES` catalog lookup for streamed NPC outfits so it works
//! reliably on both protagonists and NPCs while staying 100% compatible with Appearance
//! Menu, Modmee, Outfit Tools, VISF, and CBBE.

#![cfg_attr(not(test), no_std)]
#![cfg_attr(test, allow(dead_code))]

extern crate alloc;

mod catalog;
mod config;
mod sfx;
mod skin_tone;

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::RefCell;

#[cfg(not(test))]
use viper::appearance::{ModelOutfit, APPLY_TIMEOUT_MS};
use viper::appearance::{Item, Outfit};
use viper::events::GameEvent;
use viper::menu::{Event, Menu, MenuHandler, Page, Row};
#[cfg(not(test))]
use viper::ScriptHandle;
use viper::{DeathState, EntityKind, Flow, Game, Mod, Model, Ped, Result, TaskKind, Vec3};

#[cfg(not(test))]
use crate::catalog::{
    ensure_bare_lower_tag_allowed, is_bare_lower_tagged, GROUP_FEMALE_4TONE, GROUP_MALE_4TONE,
    GROUP_MALE_ALT, MODEL_FEMALE_4TONE, MODEL_MALE_4TONE, USUAL_VARIANT,
};
use crate::catalog::{
    allow_items_batched, areola_for_nipples, ensure_set_group_published, is_known_anchor_hash,
    is_wardrobe_or_shop_open, ped_adult_gender_of, plan_npc_anatomy, resident_anchor_for,
    AnatomyAdd, BodyCoverage, ClothingIndex, ToneSource, INJECTED_ANCHOR_HASHES,
    KNOWN_ANCHOR_HASHES,
};
#[cfg(not(test))]
use crate::config::classify_weapon_group_hash;
use crate::config::{
    apply_hit_damage, auto_clear_anchors_for_clothed_player, classify_hit_multi,
    classify_weapon_group, collect_worn_anchors, cycle_npc_sfx_range, effective_chance_pct,
    needs_anti_reset_anchor, parse_hex_hash_list, select_target_piece, AttackerObservation,
    AutoRestoreMachine, ClothingSlot, Config, CooldownGate, DamageCategory, HitOutcome,
    PriorityPreset, RestoreTrigger, Rng, TargetProfile, WardrobeAction, WardrobeRepairMachine,
    WornPiece,
};
use crate::sfx::{
    compute_spatial_gains, AudioArbiter, AudioListener, PendingRipAudio, RipCue, SpatialGains,
};

/// Verified GTA VI protagonist models (Jason & Lucia).
const MODEL_JASON: Model = Model::from_hash(0xFBF1_DAE4_1545_B75D);
const MODEL_LUCIA: Model = Model::from_hash(0x6B13_B6B4_3F95_9856);

const POLL_MS: u64 = 150;
const RECENT_SHOT_WINDOW_MS: u64 = 2000;
const MAX_SCAN_DIST_M: f32 = 120.0;
const MAX_TRACKED_NPCS: usize = 24;
/// Delay after `PED_APPLY_OUTFIT_REQUEST` before releasing the script `Outfit` handle
/// (matches Appearance Menu & Outfit Tools so RAGE9 finishes consuming the request cleanly).
const OUTFIT_FREE_MS: u64 = 2000;
/// Periodic interval (ms) for checking if a pre-existing leftover anti-reset anchor is worn
/// alongside normal clothing (uses fast `PED_IS_WEARING` with zero outfit-handle overhead).
const ANCHOR_SWEEP_MS: u64 = 1500;

const PAGE_MAIN: u32 = 1;
const PAGE_CHANCES: u32 = 2;
const PAGE_HP: u32 = 3;
const PAGE_SLOTS_JASON: u32 = 4;
const PAGE_SLOTS_LUCIA: u32 = 5;
const PAGE_SLOTS_NPC: u32 = 6;
const PAGE_CHANCE_BASE: u32 = 10; // 10..=13 for the 4 DamageCategory items
const PAGE_HP_BASE: u32 = 20; // 20=Jason, 21=Lucia, 22=NPC

#[cfg(not(test))]
viper::register!(register);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct PedKey {
    addr: usize,
    slot: u32,
}

impl PedKey {
    fn of(ped: &Ped<'_>) -> Self {
        let e = ped.entity();
        Self {
            addr: e.address(),
            slot: e.slot(),
        }
    }
}

/// Precomputed per-tick ped snapshot (avoids repeated `position()` calls on the hot path).
#[derive(Clone, Copy)]
struct ScannedPed<'g> {
    ped: Ped<'g>,
    key: PedKey,
    pos: Vec3,
    dist_to_player: f32,
}

struct PedTrack {
    last_health: f32,
    cooldown: CooldownGate,
    /// Remaining Clothing HP per garment item hash.
    item_hp: BTreeMap<u32, f32>,
    /// Only populated for the player (never cloned for NPCs).
    original_items: Option<Vec<Item>>,
    stripped_count: u32,
    last_seen_ms: u64,
}

impl PedTrack {
    fn new(health: f32, now_ms: u64) -> Self {
        Self {
            last_health: health,
            cooldown: CooldownGate::default(),
            item_hp: BTreeMap::new(),
            original_items: None,
            stripped_count: 0,
            last_seen_ms: now_ms,
        }
    }
}

/// Delay after a fallback strip before retrying exact skin-tone upgrade once the set group
/// finishes streaming in the background.
const TONE_UPGRADE_FIRST_MS: u64 = 1000;
const TONE_UPGRADE_RETRY_MS: u64 = 1200;
const TONE_UPGRADE_MAX_RETRIES: u8 = 5;

/// Tracks an adult NPC who temporarily received a guaranteed-resident base piece (Lucia/Jason)
/// while their skin-tone set group (`0x90E5_D421` / `0x3333_5AD2`) was still streaming, so we
/// automatically swap it to their exact skin-tone-matched piece(s) ~1 s later.
#[derive(Clone, Debug)]
struct PendingToneUpgrade {
    replacements: Vec<(u32, AnatomyAdd)>,
    tone_label: Option<(&'static str, ToneSource)>,
    next_try_ms: u64,
    retries_left: u8,
}

impl PendingToneUpgrade {
    fn new(
        replacements: Vec<(u32, AnatomyAdd)>,
        tone_label: Option<(&'static str, ToneSource)>,
        now: u64,
    ) -> Self {
        Self {
            replacements,
            tone_label,
            next_try_ms: now.saturating_add(TONE_UPGRADE_FIRST_MS),
            retries_left: TONE_UPGRADE_MAX_RETRIES,
        }
    }

    fn merge(&mut self, more: Vec<(u32, AnatomyAdd)>, tone_label: Option<(&'static str, ToneSource)>, now: u64) {
        for (fb, slot) in more {
            if let Some(existing) = self.replacements.iter_mut().find(|(h, _)| *h == fb) {
                existing.1 = slot;
            } else {
                self.replacements.push((fb, slot));
            }
        }
        if self.tone_label.is_none() {
            self.tone_label = tone_label;
        }
        self.retries_left = TONE_UPGRADE_MAX_RETRIES;
        self.next_try_ms = self.next_try_ms.min(now.saturating_add(TONE_UPGRADE_FIRST_MS));
    }
}

/// Result of attempting to add one [`AnatomyAdd`] slot via a caller-provided `try_add` closure.
#[derive(Clone, Debug, PartialEq, Eq)]
struct SlotAddOutcome {
    accepted: Option<Item>,
    areola_added: Option<Item>,
    used_fallback: bool,
}

/// Pure candidate-resolution logic for [`AnatomyAdd`]:
/// 1. Tries each `preferred` skin-tone-matched candidate in priority order.
/// 2. If a `preferred` candidate succeeds and `attach_areola && !ped_has_areola`, attaches its
///    matching `SLOT_AREOLAS` (`0x0458_B227`) piece.
/// 3. Only if EVERY `preferred` candidate is refused does it fall back to `fallback`, setting
///    `used_fallback = true` whenever `preferred` was non-empty (triggering a deferred upgrade).
fn resolve_anatomy_slot_add<F>(
    slot: &AnatomyAdd,
    present_hashes: &mut BTreeSet<u32>,
    areola_variant: u32,
    mut try_add: F,
) -> SlotAddOutcome
where
    F: FnMut(Item) -> bool,
{
    if present_hashes.contains(&slot.fallback.hash)
        || slot.preferred.iter().any(|p| present_hashes.contains(&p.hash))
    {
        return SlotAddOutcome {
            accepted: None,
            areola_added: None,
            used_fallback: false,
        };
    }

    for &pref in &slot.preferred {
        if try_add(pref) {
            present_hashes.insert(pref.hash);
            let mut areola_added = None;
            if slot.attach_areola && !slot.ped_has_areola {
                if let Some(areola_hash) = areola_for_nipples(pref.hash) {
                    if !present_hashes.contains(&areola_hash) {
                        let areola_item = Item {
                            hash: areola_hash,
                            variant: areola_variant,
                        };
                        if try_add(areola_item) {
                            present_hashes.insert(areola_hash);
                            areola_added = Some(areola_item);
                        }
                    }
                }
            }
            return SlotAddOutcome {
                accepted: Some(pref),
                areola_added,
                used_fallback: false,
            };
        }
    }

    if try_add(slot.fallback) {
        present_hashes.insert(slot.fallback.hash);
        return SlotAddOutcome {
            accepted: Some(slot.fallback),
            areola_added: None,
            used_fallback: !slot.preferred.is_empty(),
        };
    }

    SlotAddOutcome {
        accepted: None,
        areola_added: None,
        used_fallback: false,
    }
}

struct StripApplyResult {
    deferred_upgrades: Vec<(u32, AnatomyAdd)>,
    added_hashes: Vec<u32>,
}

struct State {
    cfg: Config,
    catalog: ClothingIndex,
    weapons: BTreeMap<u32, (String, String)>,
    weapons_loaded: bool,
    tracked: BTreeMap<PedKey, PedTrack>,
    /// Per-ped `(last_fired_ms, observed_at_now_ms)` for epoch-independent gunshot detection.
    shot_tracker: BTreeMap<PedKey, (u32, u64)>,
    /// Pristine player outfit snapshot `(model, items)` preserved across respawn/reload ped swaps.
    player_snapshot: Option<(Model, Vec<Item>)>,
    /// Whether the player's clothing has been damaged or removed since the last snapshot/restore.
    player_damaged: bool,
    /// Resident anti-reset anchor hash injected by this mod on bare strip (`0xBD78_0BCC` / `0x71FA_0D78`).
    injected_anchor: Option<u32>,
    /// Last timestamp we checked for a leftover anti-reset anchor while the player wears clothes.
    last_anchor_sweep_ms: u64,
    /// Rising-edge detector for native Safehouse Wardrobe auto-repair & anchor clearing.
    wardrobe_repair: WardrobeRepairMachine,
    /// Last seen player ped key (detects silent ped-handle resets across save reloads).
    last_player_key: Option<PedKey>,
    /// Last poll timestamp (detects loading screen / savegame reload gaps).
    last_tick_ms: Option<u64>,
    /// Total NPC clothing pieces stripped (for lightweight diagnostic logging).
    npc_strips_total: u32,
    /// Total adult NPCs that received native anatomical details (diagnostic counter).
    npc_anatomy_total: u32,
    /// Deduplication cache of `(hash, variant)` items already whitelisted via `ALLOW`.
    allowed_items: BTreeSet<(u32, u32)>,
    /// Outfit set groups already requested asynchronously via `OutfitRecord_Request`.
    requested_set_groups: BTreeSet<u32>,
    /// Whether the core 4-tone female (`0x90E5_D421`) & male (`0x3333_5AD2`) packs were preloaded.
    tone_packs_preloaded: bool,
    /// NPCs awaiting automatic upgrade from temporary base fallback to exact skin-tone pieces.
    pending_tone_upgrades: BTreeMap<PedKey, PendingToneUpgrade>,
    /// Piece hashes already logged as refused (prevents `viper.log` spam).
    logged_refusals: BTreeSet<u32>,
    /// Cross-tick audio arbiter (prevents distant NPC fray from cutting off a tear-off).
    audio_arbiter: AudioArbiter,
    auto_restore: AutoRestoreMachine,
    rng: Rng,
    restoring: bool,
}

impl State {
    fn new(cfg: Config) -> Self {
        Self {
            cfg,
            catalog: ClothingIndex::default(),
            weapons: BTreeMap::new(),
            weapons_loaded: false,
            tracked: BTreeMap::new(),
            shot_tracker: BTreeMap::new(),
            player_snapshot: None,
            player_damaged: false,
            injected_anchor: None,
            last_anchor_sweep_ms: 0,
            wardrobe_repair: WardrobeRepairMachine::default(),
            last_player_key: None,
            last_tick_ms: None,
            npc_strips_total: 0,
            npc_anatomy_total: 0,
            allowed_items: BTreeSet::new(),
            requested_set_groups: BTreeSet::new(),
            tone_packs_preloaded: false,
            pending_tone_upgrades: BTreeMap::new(),
            logged_refusals: BTreeSet::new(),
            audio_arbiter: AudioArbiter::default(),
            auto_restore: AutoRestoreMachine::default(),
            rng: Rng::new(0xC0BA_7C10_7419_DA3A),
            restoring: false,
        }
    }

    /// Proactively requests the core 4-tone female (`0x90E5_D421`) & male (`0x3333_5AD2`) outfit
    /// set groups + owner model default outfits ONCE when `affect_npcs && npc_anatomical_details`
    /// is active so skin-tone-matched pieces are already resident before the very first NPC strip!
    #[cfg(not(test))]
    fn ensure_tone_packs_preloaded(&mut self, g: &Game<'_>) {
        if self.tone_packs_preloaded || !self.cfg.affect_npcs || !self.cfg.npc_anatomical_details {
            return;
        }
        self.tone_packs_preloaded = true;
        let _ = ensure_set_group_published(GROUP_FEMALE_4TONE, &mut self.requested_set_groups);
        let _ = ensure_set_group_published(GROUP_MALE_4TONE, &mut self.requested_set_groups);
        let _ = ensure_set_group_published(GROUP_MALE_ALT, &mut self.requested_set_groups);
        let _ = ModelOutfit::default_for(g, Model::from_hash(MODEL_FEMALE_4TONE));
        let _ = ModelOutfit::default_for(g, Model::from_hash(MODEL_MALE_4TONE));
        viper::log!(
            "combat-clothing-damage: preloaded core 4-tone female ({GROUP_FEMALE_4TONE:#010x}) & male ({GROUP_MALE_4TONE:#010x}) NPC anatomy packs"
        );
    }

    #[cfg(test)]
    fn ensure_tone_packs_preloaded(&mut self, _g: &Game<'_>) {}

    /// Automatically upgrades stripped NPCs that temporarily received a Lucia/Jason base fallback
    /// once their skin-tone set group finishes streaming (~1-2 s later).
    #[cfg(not(test))]
    fn process_pending_tone_upgrades(&mut self, g: &Game<'_>, scanned: &[ScannedPed<'_>], now: u64) {
        if self.pending_tone_upgrades.is_empty() || !self.cfg.npc_anatomical_details {
            return;
        }
        let due_keys: Vec<PedKey> = self
            .pending_tone_upgrades
            .iter()
            .filter(|(_, u)| now >= u.next_try_ms)
            .map(|(&k, _)| k)
            .take(2)
            .collect();

        for key in due_keys {
            let Some(sp) = scanned.iter().find(|s| s.key == key).copied() else {
                continue;
            };
            let Some(mut upg) = self.pending_tone_upgrades.remove(&key) else {
                continue;
            };
            if sp.ped.death_state().ok() != Some(DeathState::Alive) {
                continue;
            }
            for (_, slot) in &upg.replacements {
                if let Some(grp) = slot.set_group {
                    let _ = ensure_set_group_published(grp, &mut self.requested_set_groups);
                }
            }
            let Ok(cur_outfit) = Outfit::of(g, &sp.ped) else {
                continue;
            };
            let cur_items = cur_outfit.items(g);
            cur_outfit.release(g);

            // Keep only slots whose temporary fallback piece is still worn.
            upg.replacements
                .retain(|(fb_hash, _)| cur_items.iter().any(|it| it.hash == *fb_hash));
            if upg.replacements.is_empty() {
                continue;
            }

            let upgraded_slots = apply_tone_upgrade(
                g,
                &sp.ped,
                &cur_items,
                &upg.replacements,
                &mut self.allowed_items,
            );
            if upgraded_slots > 0 {
                if let Some((label, src)) = upg.tone_label {
                    viper::log!(
                        "combat-clothing-damage: upgraded NPC anatomy to exact skin tone {label}({}) ({upgraded_slots} slot(s))",
                        src.label(),
                    );
                }
            }
            if upgraded_slots < upg.replacements.len() && upg.retries_left > 1 {
                upg.retries_left -= 1;
                upg.next_try_ms = now.saturating_add(TONE_UPGRADE_RETRY_MS);
                self.pending_tone_upgrades.insert(key, upg);
            }
        }
    }

    #[cfg(test)]
    fn process_pending_tone_upgrades(&mut self, _g: &Game<'_>, _scanned: &[ScannedPed<'_>], _now: u64) {}

    fn player_profile(ped: &Ped<'_>) -> TargetProfile {
        match ped.entity().model().ok() {
            Some(m) if m == MODEL_LUCIA => TargetProfile::Lucia,
            Some(m) if m == MODEL_JASON => TargetProfile::Jason,
            _ => TargetProfile::Jason,
        }
    }

    fn ensure_weapons(&mut self, g: &Game<'_>) {
        if self.weapons_loaded {
            return;
        }
        let list = g.weapons();
        if !list.is_empty() {
            for w in list {
                self.weapons.insert(w.weapon.hash(), (w.group, w.name));
            }
            self.weapons_loaded = true;
        }
    }

    fn save_config(&self, g: &Game<'_>) {
        let s = g.settings();
        let _ = s.set("enabled", self.cfg.enabled);
        let _ = s.set("affect_player", self.cfg.affect_player);
        let _ = s.set("affect_npcs", self.cfg.affect_npcs);
        let _ = s.set("npc_radius_m", self.cfg.npc_radius_m as i64);
        let _ = s.set("chance_bladed", self.cfg.chance_bladed as i64);
        let _ = s.set("chance_explosion", self.cfg.chance_explosion as i64);
        let _ = s.set("chance_firearm", self.cfg.chance_firearm as i64);
        let _ = s.set("chance_blunt", self.cfg.chance_blunt as i64);
        let _ = s.set("priority", self.cfg.priority.key());
        let _ = s.set("random_order", self.cfg.random_order);
        let _ = s.set("damaged_before_removal", self.cfg.damaged_before_removal);
        let _ = s.set("jason_clothing_hp", self.cfg.jason_clothing_hp as i64);
        let _ = s.set("lucia_clothing_hp", self.cfg.lucia_clothing_hp as i64);
        let _ = s.set("npc_clothing_hp", self.cfg.npc_clothing_hp as i64);
        for profile in [TargetProfile::Jason, TargetProfile::Lucia, TargetProfile::Npc] {
            let toggles = self.cfg.slots(profile);
            for slot in ClothingSlot::ALL {
                let key = slot.profile_key(profile);
                let _ = s.set(&key, toggles.enabled(slot));
            }
        }
        let _ = s.set("cooldown_ms", self.cfg.cooldown_ms as i64);
        let _ = s.set("min_damage_hp", self.cfg.min_damage_hp as i64);
        let _ = s.set("notify_damage", self.cfg.notify_damage);
        let _ = s.set("notify_removal", self.cfg.notify_removal);
        let _ = s.set("player_play_sfx", self.cfg.player_play_sfx);
        let _ = s.set("npc_play_sfx", self.cfg.npc_play_sfx);
        let _ = s.set("npc_sfx_range_m", self.cfg.npc_sfx_range_m as i64);
        let _ = s.set("npc_sfx_3d", self.cfg.npc_sfx_3d);
        let _ = s.set("play_sfx", self.cfg.player_play_sfx || self.cfg.npc_play_sfx);
        let _ = s.set(
            "auto_restore_on_death_reload",
            self.cfg.auto_restore_on_death_reload,
        );
        let _ = s.set("anti_reset_anchor", self.cfg.anti_reset_anchor);
        let _ = s.set(
            "auto_repair_on_wardrobe_open",
            self.cfg.auto_repair_on_wardrobe_open,
        );
        let _ = s.set("npc_anatomical_details", self.cfg.npc_anatomical_details);
        let _ = s.save();
    }

    fn on_game_event(&mut self, g: &Game<'_>, ev: &GameEvent<'_>) {
        match ev {
            GameEvent::PlayerDied => {
                self.auto_restore.on_player_died();
            }
            GameEvent::PlayerSpawned { ped } => {
                let now = g.now_ms();
                let cur_model = ped.entity().model().ok();
                let same_model = match (&self.player_snapshot, cur_model) {
                    (Some((snap_model, _)), Some(m)) => *snap_model == m,
                    _ => false,
                };
                self.auto_restore.on_player_spawned(
                    now,
                    self.cfg.auto_restore_on_death_reload,
                    self.player_damaged,
                    same_model,
                );
            }
            _ => {}
        }
    }

    fn clear_player_damage_state(&mut self, player_key: PedKey) {
        self.player_damaged = false;
        self.player_snapshot = None;
        self.injected_anchor = None;
        if let Some(t) = self.tracked.get_mut(&player_key) {
            t.item_hp.clear();
            t.original_items = None;
            t.stripped_count = 0;
            t.cooldown.reset();
        }
    }

    /// Auto-clears any leftover anti-reset anchor (`0x71FA_0D78`, `0xBD78_0BCC`, etc.) the moment
    /// the player is wearing normal clothing (`wearable_count > 0`) so it never lingers after
    /// combat or blocks Safehouse Wardrobe saving. Uses fast `PED_IS_WEARING` pre-check so normal
    /// ticks allocate zero `Outfit` handles.
    fn sweep_leftover_anchors(&mut self, g: &Game<'_>, player_ped: &Ped<'_>, now: u64) {
        if self.restoring {
            return;
        }
        let check_now = self.injected_anchor.is_some()
            || now.saturating_sub(self.last_anchor_sweep_ms) >= ANCHOR_SWEEP_MS;
        if !check_now {
            return;
        }
        self.last_anchor_sweep_ms = now;

        // Fast zero-allocation pre-check: does the player even wear any candidate anchor right now?
        let mut maybe_wearing = false;
        if let Some(inj) = self.injected_anchor {
            if player_ped.is_wearing(inj).unwrap_or(false) {
                maybe_wearing = true;
            }
        }
        if !maybe_wearing {
            for &h in &INJECTED_ANCHOR_HASHES {
                if player_ped.is_wearing(h).unwrap_or(false) {
                    maybe_wearing = true;
                    break;
                }
            }
        }
        if !maybe_wearing && self.player_damaged {
            for &h in &KNOWN_ANCHOR_HASHES {
                if player_ped.is_wearing(h).unwrap_or(false) {
                    maybe_wearing = true;
                    break;
                }
            }
        }
        if !maybe_wearing {
            if let Some(inj) = self.injected_anchor {
                if !player_ped.is_wearing(inj).unwrap_or(false) {
                    self.injected_anchor = None;
                }
            }
            return;
        }

        let Ok(outfit) = Outfit::of(g, player_ped) else {
            return;
        };
        let items = outfit.items(g);
        outfit.release(g);

        let worn_hashes: Vec<u32> = items.iter().map(|i| i.hash).collect();
        let wearable_count = worn_hashes
            .iter()
            .filter(|&&h| self.catalog.slot_of(h, &self.cfg.excluded_hashes).is_some())
            .count();
        let orig_hashes: Option<Vec<u32>> = self
            .player_snapshot
            .as_ref()
            .map(|(_, snap)| snap.iter().map(|i| i.hash).collect());
        let to_clear = auto_clear_anchors_for_clothed_player(
            &worn_hashes,
            wearable_count,
            self.injected_anchor,
            self.player_damaged,
            orig_hashes.as_deref(),
            &KNOWN_ANCHOR_HASHES,
            &INJECTED_ANCHOR_HASHES,
        );
        for h in to_clear {
            if player_ped.take_off(h).is_ok() {
                if self.injected_anchor == Some(h) {
                    self.injected_anchor = None;
                }
                viper::log!(
                    "combat-clothing-damage: auto-cleared leftover anti-reset anchor {h:#010x} ({wearable_count} garments worn)"
                );
            }
        }
    }

    fn tick(state: &Rc<RefCell<State>>, g: &Game<'_>) {
        let now = g.now_ms();
        enum DeferredAction {
            None,
            AutoRestore,
            WardrobeRestore,
            WardrobeClearAnchors,
        }

        let deferred = {
            let mut st = state.borrow_mut();
            if let Some(prev) = st.last_tick_ms {
                let gap = now.saturating_sub(prev);
                let enabled = st.cfg.auto_restore_on_death_reload;
                let had_damage = st.player_damaged;
                st.auto_restore.on_poll_gap(gap, now, enabled, had_damage);
            }
            st.last_tick_ms = Some(now);

            if !st.cfg.enabled {
                return;
            }
            if !st.catalog.ensure_loaded() {
                return;
            }
            st.ensure_weapons(g);

            let _ = st.rng.next_u64() ^ now;

            let Ok(player) = g.player() else {
                return;
            };
            let player_ped: Ped<'_> = *player;
            let player_key = PedKey::of(&player_ped);
            let is_alive = player_ped.death_state().ok() == Some(DeathState::Alive);

            if let Some(prev_key) = st.last_player_key {
                if prev_key != player_key {
                    let cur_model = player_ped.entity().model().ok();
                    let same_model = match (&st.player_snapshot, cur_model) {
                        (Some((snap_model, _)), Some(m)) => *snap_model == m,
                        _ => false,
                    };
                    let enabled = st.cfg.auto_restore_on_death_reload;
                    let had_damage = st.player_damaged;
                    st.auto_restore
                        .on_player_spawned(now, enabled, had_damage, same_model);
                }
            }
            st.last_player_key = Some(player_key);

            // Auto-repair & clear leftover anti-reset anchors when the native Safehouse Wardrobe opens
            // so GTA VI's "Current outfit can't be saved" / "Restricted ~1~ can't be saved" never hits!
            let wardrobe_open = is_alive && is_wardrobe_or_shop_open();
            let has_leftover_anchor = wardrobe_open
                && (st.injected_anchor.is_some()
                    || KNOWN_ANCHOR_HASHES
                        .iter()
                        .any(|&h| player_ped.is_wearing(h).unwrap_or(false)));
            let wardrobe_enabled = st.cfg.auto_repair_on_wardrobe_open;
            let player_damaged = st.player_damaged;
            let has_snapshot = st.player_snapshot.is_some();
            let wardrobe_action = st.wardrobe_repair.poll(
                now,
                wardrobe_open,
                wardrobe_enabled,
                player_damaged,
                has_snapshot,
                has_leftover_anchor,
            );
            if wardrobe_action == WardrobeAction::RestoreAndClear {
                DeferredAction::WardrobeRestore
            } else if wardrobe_action == WardrobeAction::ClearAnchorsOnly {
                DeferredAction::WardrobeClearAnchors
            } else {
                // Auto-clear leftover injected anchors whenever normal clothes return after combat.
                if is_alive && !wardrobe_open {
                    st.sweep_leftover_anchors(g, &player_ped, now);
                }

                let enabled = st.cfg.auto_restore_on_death_reload;
                let trigger = st.auto_restore.poll_ready(now, is_alive, enabled);
                if trigger == RestoreTrigger::ClearOnly {
                    st.clear_player_damage_state(player_key);
                    st.tracked.retain(|&k, _| k == player_key);
                }

                if trigger == RestoreTrigger::RestoreOutfit {
                    DeferredAction::AutoRestore
                } else {
                    let Ok(player_pos) = player_ped.position() else {
                        return;
                    };

                    // Single spatial pass: compute position & distance once per ped, cull beyond 120 m.
                    let mut scanned: Vec<ScannedPed<'_>> = Vec::with_capacity(48);
                    for ent in g.entities(EntityKind::Ped) {
                        let Some(ped) = ent.as_ped() else { continue };
                        let key = PedKey::of(&ped);
                        let pos = if key == player_key {
                            player_pos
                        } else {
                            let Ok(p) = ped.position() else { continue };
                            p
                        };
                        let dist = if key == player_key {
                            0.0
                        } else {
                            pos.distance(player_pos)
                        };
                        if dist <= MAX_SCAN_DIST_M {
                            scanned.push(ScannedPed {
                                ped,
                                key,
                                pos,
                                dist_to_player: dist,
                            });
                        }
                    }

                    st.update_shot_tracker(&scanned, now);
                    let mut pending_audio: Option<PendingRipAudio> = None;

                    if st.cfg.affect_player && is_alive && !wardrobe_open {
                        let profile = Self::player_profile(&player_ped);
                        st.process_ped(
                            g,
                            &player_ped,
                            player_key,
                            player_pos,
                            0.0,
                            profile,
                            now,
                            &scanned,
                            &mut pending_audio,
                        );
                    }

                    if st.cfg.affect_npcs {
                        st.ensure_tone_packs_preloaded(g);
                        st.process_pending_tone_upgrades(g, &scanned, now);
                        let max_dist = st.cfg.npc_radius_m as f32;
                        let mut npc_indices: Vec<(f32, usize)> = scanned
                            .iter()
                            .enumerate()
                            .filter(|(_, s)| s.key != player_key && s.dist_to_player <= max_dist)
                            .map(|(i, s)| (s.dist_to_player, i))
                            .collect();
                        npc_indices.sort_by(|a, b| a.0.total_cmp(&b.0));
                        for (_, idx) in npc_indices.into_iter().take(MAX_TRACKED_NPCS) {
                            let s = scanned[idx];
                            st.process_ped(
                                g,
                                &s.ped,
                                s.key,
                                s.pos,
                                s.dist_to_player,
                                TargetProfile::Npc,
                                now,
                                &scanned,
                                &mut pending_audio,
                            );
                        }
                    }

                    if let Some(audio) = pending_audio {
                        if st.audio_arbiter.accept(now, audio) {
                            let gains = if audio.is_player {
                                SpatialGains::CENTER_FULL
                            } else {
                                let cam = g.rendered_camera();
                                let listener = if cam.position.is_finite() {
                                    let fwd = viper::camera::direction(cam.rotation);
                                    AudioListener::from_pos_and_forward(cam.position, fwd)
                                } else {
                                    let fwd = player_ped
                                        .heading()
                                        .ok()
                                        .map(viper_rt::math::forward)
                                        .unwrap_or(Vec3::new(0.0, 1.0, 0.0));
                                    AudioListener::from_pos_and_forward(player_pos, fwd)
                                };
                                compute_spatial_gains(
                                    listener,
                                    audio.source_pos,
                                    audio.dist_m,
                                    st.cfg.npc_sfx_range_m,
                                    st.cfg.npc_sfx_3d,
                                )
                            };
                            if gains.audible {
                                sfx::play_rip_stereo(audio.cue, gains);
                            }
                        }
                    }

                    let st_mut = &mut *st;
                    st_mut
                        .tracked
                        .retain(|&k, t| k == player_key || now.saturating_sub(t.last_seen_ms) < 15_000);
                    st_mut
                        .pending_tone_upgrades
                        .retain(|k, _| st_mut.tracked.contains_key(k));
                    st_mut
                        .shot_tracker
                        .retain(|_, &mut (_, seen)| now.saturating_sub(seen) < 15_000);
                    DeferredAction::None
                }
            }
        };

        match deferred {
            DeferredAction::None => {}
            DeferredAction::AutoRestore => {
                let _ = State::repair_outfit_and_clear_anchors(state, g, true, "Combat clothing auto-restored!");
            }
            DeferredAction::WardrobeRestore => {
                let _ = State::repair_outfit_and_clear_anchors(
                    state,
                    g,
                    true,
                    "Wardrobe opened: combat outfit repaired & anchor cleared!",
                );
            }
            DeferredAction::WardrobeClearAnchors => {
                let _ = State::repair_outfit_and_clear_anchors(
                    state,
                    g,
                    true,
                    "Wardrobe opened: cleared leftover anchor for saving!",
                );
            }
        }
    }

    fn update_shot_tracker(&mut self, scanned: &[ScannedPed<'_>], now: u64) {
        for s in scanned {
            let Ok(ts) = s.ped.last_fired_ms() else {
                continue;
            };
            if ts == 0 {
                continue;
            }
            match self.shot_tracker.get_mut(&s.key) {
                Some((prev_ts, seen_at)) => {
                    if *prev_ts != ts {
                        *prev_ts = ts;
                        *seen_at = now;
                    }
                }
                None => {
                    let fresh = (now as u32).wrapping_sub(ts) <= RECENT_SHOT_WINDOW_MS as u32;
                    let seen_at = if fresh {
                        now
                    } else {
                        now.saturating_sub(RECENT_SHOT_WINDOW_MS + 1)
                    };
                    self.shot_tracker.insert(s.key, (ts, seen_at));
                }
            }
        }
    }

    fn ped_fired_recently(&self, key: PedKey, now: u64) -> bool {
        self.shot_tracker
            .get(&key)
            .is_some_and(|&(_, seen_at)| now.saturating_sub(seen_at) <= RECENT_SHOT_WINDOW_MS)
    }

    fn weapon_category_of(&self, weapon_hash: u32) -> Option<DamageCategory> {
        if let Some((grp, name)) = self.weapons.get(&weapon_hash) {
            if !grp.is_empty() {
                return Some(classify_weapon_group(grp, name));
            }
            let by_name = classify_weapon_group("", name);
            if by_name != DamageCategory::BluntMelee {
                return Some(by_name);
            }
        }
        #[cfg(not(test))]
        {
            if let Some(group_hash) = lookup_weapon_group_hash(weapon_hash) {
                if let Some(cat) = classify_weapon_group_hash(group_hash) {
                    return Some(cat);
                }
            }
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    fn process_ped(
        &mut self,
        g: &Game<'_>,
        ped: &Ped<'_>,
        key: PedKey,
        pos: Vec3,
        dist_to_player: f32,
        profile: TargetProfile,
        now: u64,
        scanned: &[ScannedPed<'_>],
        pending_audio: &mut Option<PendingRipAudio>,
    ) {
        let is_player = profile != TargetProfile::Npc;
        let Ok((cur_hp, _max_hp)) = ped.entity().health() else {
            return;
        };

        if !self.tracked.contains_key(&key) {
            self.tracked.insert(key, PedTrack::new(cur_hp, now));
            return;
        }

        let delta = {
            let Some(track) = self.tracked.get_mut(&key) else {
                return;
            };
            track.last_seen_ms = now;
            let prev = track.last_health;
            track.last_health = cur_hp;
            if prev <= 0.0 || cur_hp >= prev {
                return;
            }
            prev - cur_hp
        };

        if delta < self.cfg.min_damage_hp as f32 {
            return;
        }

        let ready = self
            .tracked
            .get(&key)
            .map_or(false, |t| t.cooldown.ready(now, self.cfg.cooldown_ms));
        if !ready {
            return;
        }

        let category = self.detect_damage_category(g, ped, key, pos, delta, now, scanned);
        let chance = effective_chance_pct(&self.cfg, category, delta);
        if !self.rng.roll_pct(chance) {
            return;
        }

        let Ok(outfit) = Outfit::of(g, ped) else {
            return;
        };
        let items = outfit.items(g);
        outfit.release(g);

        let worn: Vec<WornPiece> = items
            .iter()
            .filter_map(|&it| {
                self.catalog
                    .slot_of(it.hash, &self.cfg.excluded_hashes)
                    .map(|slot| WornPiece {
                        hash: it.hash,
                        variant: it.variant,
                        slot,
                    })
            })
            .collect();

        let slots = *self.cfg.slots(profile);
        let max_clothing_hp = self.cfg.clothing_hp(profile);
        let priority = self.cfg.priority;
        let random_order = self.cfg.random_order;
        let damaged_before_removal = self.cfg.damaged_before_removal;

        let Some(track) = self.tracked.get_mut(&key) else {
            return;
        };
        let Some(target) = select_target_piece(
            &worn,
            &track.item_hp,
            &slots,
            priority,
            random_order,
            &mut self.rng,
        ) else {
            return;
        };

        let already_has_anchor = items.iter().any(|it| is_known_anchor_hash(it.hash));
        let remaining_wearables = worn.iter().filter(|p| p.hash != target.hash).count();

        if is_player {
            if track.original_items.is_none() {
                track.original_items = Some(items.clone());
            }
            if self.player_snapshot.is_none() {
                if let Ok(model) = ped.entity().model() {
                    self.player_snapshot = Some((model, items.clone()));
                }
            }
            self.player_damaged = true;
        }

        let outcome = apply_hit_damage(
            target,
            delta,
            max_clothing_hp,
            damaged_before_removal,
            &mut track.item_hp,
        );
        track.cooldown.record(now);

        match outcome {
            HitOutcome::Damaged {
                piece,
                remaining_hp,
                max_hp,
            } => {
                if self.cfg.should_play_sfx(is_player, dist_to_player) {
                    PendingRipAudio::merge(
                        pending_audio,
                        PendingRipAudio {
                            cue: RipCue::Fray,
                            dist_m: dist_to_player,
                            source_pos: pos,
                            is_player,
                        },
                    );
                }
                if is_player && self.cfg.notify_damage {
                    let msg = if max_hp > 0 {
                        format!(
                            "Clothing damaged: {} frayed by {} ({remaining_hp}/{max_hp} HP)!",
                            piece.slot.short_label(),
                            category.label()
                        )
                    } else {
                        format!(
                            "Clothing damaged: {} frayed by {}!",
                            piece.slot.short_label(),
                            category.label()
                        )
                    };
                    let _ = g.notify(&msg);
                }
            }
            HitOutcome::Removed(piece) => {
                let mut unhide_hashes: Vec<u32> = Vec::new();
                let mut add_items: Vec<AnatomyAdd> = Vec::new();
                let mut applying_npc_anatomy = false;
                let mut detected_tone: Option<(&'static str, ToneSource)> = None;
                let mut injecting_player_anchor: Option<u32> = None;

                if is_player {
                    if needs_anti_reset_anchor(
                        self.cfg.anti_reset_anchor,
                        remaining_wearables,
                        already_has_anchor,
                    ) {
                        if let Some(anchor) = resident_anchor_for(profile) {
                            add_items.push(AnatomyAdd::fixed(anchor));
                            injecting_player_anchor = Some(anchor.hash);
                        }
                    }
                } else if self.cfg.npc_anatomical_details {
                    let removed_cov = self.catalog.coverage_of(piece.hash);
                    if removed_cov.chest || removed_cov.lower {
                        let remaining_items: Vec<Item> = items
                            .iter()
                            .copied()
                            .filter(|it| it.hash != piece.hash)
                            .collect();
                        let mut remaining_cov = BodyCoverage::default();
                        for it in &remaining_items {
                            remaining_cov = remaining_cov.union(self.catalog.coverage_of(it.hash));
                        }
                        if (removed_cov.chest && !remaining_cov.chest)
                            || (removed_cov.lower && !remaining_cov.lower)
                        {
                            if let Some(is_female) = ped
                                .entity()
                                .model()
                                .ok()
                                .and_then(|m| ped_adult_gender_of(ped.entity().address(), m))
                            {
                                self.catalog.ensure_anatomical_loaded();
                                let requested_groups = &mut self.requested_set_groups;
                                let plan = plan_npc_anatomy(
                                    is_female,
                                    removed_cov,
                                    remaining_cov,
                                    &remaining_items,
                                    &self.catalog.anatomical,
                                    |group| ensure_set_group_published(group, requested_groups),
                                );
                                if !plan.is_empty() {
                                    unhide_hashes = plan.unhide_hashes;
                                    add_items = plan.add_items;
                                    detected_tone = plan.detected_tone;
                                    applying_npc_anatomy = true;
                                }
                            }
                        }
                    }
                }

                let mut anatomy_applied = false;
                let mut added_hashes: Vec<u32> = Vec::new();
                let mut queued_upgrade = false;
                let stripped_ok = if !unhide_hashes.is_empty() || !add_items.is_empty() {
                    match apply_strip_with_items(
                        g,
                        ped,
                        &items,
                        piece.hash,
                        &unhide_hashes,
                        &add_items,
                        &mut self.allowed_items,
                        &mut self.logged_refusals,
                    ) {
                        Some(res) => {
                            anatomy_applied = applying_npc_anatomy;
                            added_hashes = res.added_hashes;
                            if !res.deferred_upgrades.is_empty() {
                                queued_upgrade = true;
                                match self.pending_tone_upgrades.get_mut(&key) {
                                    Some(existing) => {
                                        existing.merge(res.deferred_upgrades, detected_tone, now)
                                    }
                                    None => {
                                        self.pending_tone_upgrades.insert(
                                            key,
                                            PendingToneUpgrade::new(
                                                res.deferred_upgrades,
                                                detected_tone,
                                                now,
                                            ),
                                        );
                                    }
                                }
                            }
                            if let Some(anchor_hash) = injecting_player_anchor {
                                self.injected_anchor = Some(anchor_hash);
                            }
                            true
                        }
                        None => ped.take_off(piece.hash).is_ok(),
                    }
                } else {
                    ped.take_off(piece.hash).is_ok()
                };

                if stripped_ok {
                    if let Some(t) = self.tracked.get_mut(&key) {
                        t.stripped_count = t.stripped_count.saturating_add(1);
                    }
                    if self.cfg.should_play_sfx(is_player, dist_to_player) {
                        PendingRipAudio::merge(
                            pending_audio,
                            PendingRipAudio {
                                cue: RipCue::TearOff,
                                dist_m: dist_to_player,
                                source_pos: pos,
                                is_player,
                            },
                        );
                    }
                    if is_player {
                        if self.cfg.notify_removal {
                            let _ = g.notify(&format!(
                                "Clothing torn off: {} destroyed by {}!",
                                piece.slot.short_label(),
                                category.label()
                            ));
                        }
                    } else {
                        self.npc_strips_total = self.npc_strips_total.saturating_add(1);
                        if anatomy_applied {
                            self.npc_anatomy_total = self.npc_anatomy_total.saturating_add(1);
                        }
                        if self.npc_strips_total == 1
                            || self.npc_strips_total % 10 == 0
                            || (anatomy_applied
                                && (self.npc_anatomy_total <= 5 || self.npc_anatomy_total % 10 == 0))
                        {
                            let tone_str = match detected_tone {
                                Some((lbl, src)) => format!("{lbl}({})", src.label()),
                                None => String::from("default"),
                            };
                            viper::log!(
                                "combat-clothing-damage: stripped NPC {} ({:#010x}) via {} (strips: {}, anatomy: {}, tone: {}, added: {:08X?}{})",
                                piece.slot.short_label(),
                                piece.hash,
                                category.label(),
                                self.npc_strips_total,
                                self.npc_anatomy_total,
                                tone_str,
                                added_hashes,
                                if queued_upgrade { ", upgrade queued" } else { "" },
                            );
                        }
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn detect_damage_category(
        &self,
        g: &Game<'_>,
        victim: &Ped<'_>,
        victim_key: PedKey,
        vpos: Vec3,
        delta: f32,
        now: u64,
        scanned: &[ScannedPed<'_>],
    ) -> DamageCategory {
        // Fast path: burning or standing in fire requires zero attacker scanning.
        if victim.entity().is_on_fire().unwrap_or(false)
            || g.fire_count_in_range(vpos, 4.5).ok().is_some_and(|c| c > 0)
        {
            return DamageCategory::ExplosionFire;
        }

        let mut attackers: Vec<AttackerObservation> = Vec::with_capacity(8);
        for other in scanned {
            if other.key == victim_key {
                continue;
            }
            let d = other.pos.distance(vpos);
            if d > MAX_SCAN_DIST_M {
                continue;
            }

            let fired_recently = self.ped_fired_recently(other.key, now);
            let is_fighting = d <= 5.0
                && other
                    .ped
                    .task_of(TaskKind::FIGHT)
                    .is_ok_and(|t| t.status(g).is_active());
            let is_shooting = if fired_recently {
                true
            } else {
                other
                    .ped
                    .task_of(TaskKind::SHOOT)
                    .is_ok_and(|t| t.status(g).is_active())
            };
            let armed_firearm = ped_is_armed_firearm(&other.ped);
            let weapon_category = if fired_recently || is_shooting || is_fighting || armed_firearm || d <= 5.0 {
                other
                    .ped
                    .weapon_in_hand()
                    .ok()
                    .flatten()
                    .and_then(|w| self.weapon_category_of(w.hash()))
            } else {
                None
            };

            if fired_recently
                || is_shooting
                || is_fighting
                || armed_firearm
                || weapon_category.is_some()
                || d <= 4.5
            {
                attackers.push(AttackerObservation {
                    distance_m: d,
                    fired_recently,
                    is_shooting,
                    is_fighting,
                    armed_firearm,
                    weapon_category,
                });
            }
        }

        classify_hit_multi(false, false, delta, &attackers)
    }

    /// Restores the pre-combat pristine outfit snapshot if damaged AND strips any leftover
    /// unowned anti-reset anchor (`0xBD78_0BCC`, `0x71FA_0D78`, `0x3C0C_BB33`, `0x82F4_0164`,
    /// `0x2416_B112`) even if the player already changed clothes after combat — ensuring
    /// native Safehouse Wardrobe saving always succeeds cleanly.
    fn repair_outfit_and_clear_anchors(
        state: &Rc<RefCell<State>>,
        g: &Game<'_>,
        silent_if_none: bool,
        success_msg: &'static str,
    ) -> Result<()> {
        let player = g.player()?;
        let ped: Ped<'_> = *player;
        let key = PedKey::of(&ped);
        let cur_model = ped.entity().model().ok();

        // Collect all currently worn anti-reset anchor hashes so we can strip any leftovers
        // even when no combat snapshot exists (e.g. player changed clothes after combat).
        let worn_anchors: Vec<u32> = if let Ok(cur_outfit) = Outfit::of(g, &ped) {
            let cur_hashes: Vec<u32> = cur_outfit.items(g).into_iter().map(|i| i.hash).collect();
            cur_outfit.release(g);
            collect_worn_anchors(&cur_hashes, &KNOWN_ANCHOR_HASHES)
        } else {
            KNOWN_ANCHOR_HASHES
                .iter()
                .copied()
                .filter(|&h| ped.is_wearing(h).unwrap_or(false))
                .collect()
        };

        let (orig_items, injected) = {
            let mut st = state.borrow_mut();
            if st.restoring {
                if !silent_if_none {
                    let _ = g.notify("Outfit repair already in progress...");
                }
                return Ok(());
            }
            let from_track = st.tracked.get_mut(&key).and_then(|t| {
                t.item_hp.clear();
                t.cooldown.reset();
                t.stripped_count = 0;
                t.original_items.take()
            });
            let from_snapshot = st.player_snapshot.take().and_then(|(m, items)| {
                if cur_model.is_none_or(|cm| cm == m) {
                    Some(items)
                } else {
                    None
                }
            });
            st.player_damaged = false;
            let inj = st.injected_anchor.take();
            (from_track.or(from_snapshot), inj)
        };

        // Always strip any currently worn leftover anti-reset anchors immediately.
        let mut stripped_anchors = 0usize;
        for &h in &worn_anchors {
            if ped.take_off(h).is_ok() {
                stripped_anchors += 1;
            }
        }
        if stripped_anchors > 0 {
            viper::log!(
                "combat-clothing-damage: cleared {} leftover anti-reset anchor(s) ({:?})",
                stripped_anchors,
                worn_anchors,
            );
        }

        let Some(raw_items) = orig_items else {
            if stripped_anchors > 0 {
                let notify_auto = state.borrow().cfg.notify_removal;
                if !silent_if_none || notify_auto {
                    let _ = g.notify(if silent_if_none {
                        success_msg
                    } else {
                        "Cleared leftover anchor — Wardrobe saving is ready!"
                    });
                }
            } else if !silent_if_none {
                let _ = g.notify("Outfit is already intact (no leftover anchors).");
            }
            return Ok(());
        };

        // Never re-inject our anti-reset anchor or Lucia's restricted story anklet into a restored outfit.
        let items: Vec<Item> = raw_items
            .into_iter()
            .filter(|it| {
                Some(it.hash) != injected && !INJECTED_ANCHOR_HASHES.contains(&it.hash)
            })
            .collect();

        {
            let mut st = state.borrow_mut();
            let unseen: Vec<Item> = items
                .iter()
                .copied()
                .filter(|it| st.allowed_items.insert((it.hash, it.variant)))
                .collect();
            drop(st);
            let _ = allow_items_batched(&unseen);
        }

        let outfit = Outfit::new(g)?;
        let mut added = 0usize;
        for item in items {
            if outfit.add(g, item).is_ok() {
                added += 1;
            }
        }
        if added == 0 {
            outfit.release(g);
            if !silent_if_none {
                let _ = g.notify("Nothing to restore.");
            }
            return Ok(());
        }

        state.borrow_mut().restoring = true;
        let st_done = state.clone();
        let notify_auto = state.borrow().cfg.notify_removal;
        let res = outfit.apply(g, &ped, move |g, result| {
            outfit.release(g);
            st_done.borrow_mut().restoring = false;
            match result {
                Ok(()) => {
                    if !silent_if_none || notify_auto {
                        let _ = g.notify(success_msg);
                    }
                }
                Err(e) => {
                    if !silent_if_none {
                        let _ = g.notify(&format!("Could not repair outfit: {e}"));
                    }
                }
            }
            Ok(())
        });
        if let Err(e) = res {
            outfit.release(g);
            state.borrow_mut().restoring = false;
            return Err(e);
        }
        Ok(())
    }
}

fn cycle_u32(val: u32, min: u32, max: u32, step: u32) -> u32 {
    if val >= max { min } else { (val + step).min(max) }
}

fn hp_detail(hp: u32) -> String {
    if hp == 0 {
        String::from("Instant (0 HP)")
    } else {
        format!("{hp} HP")
    }
}

fn sfx_range_detail(range_m: u32) -> String {
    if range_m == 0 {
        String::from("Unlimited")
    } else {
        format!("{range_m} m")
    }
}

struct SharedMenu(Rc<RefCell<State>>);

impl SharedMenu {
    fn main_rows(&self) -> Vec<Row> {
        let st = self.0.borrow();
        let c = &st.cfg;
        alloc::vec![
            Row::toggle("Enabled", c.enabled)
                .description("Master switch for combat clothing damage."),
            Row::toggle("Affect Player (Jason / Lucia)", c.affect_player)
                .description("Tear and remove player clothing when taking combat hits."),
            Row::toggle("Affect Nearby NPCs", c.affect_npcs)
                .description("Also apply combat clothing damage to nearby NPCs."),
            Row::action("NPC Scan Radius")
                .detail(format!("{} m", c.npc_radius_m))
                .description("Press Select to cycle NPC scan radius (10-60 m)."),
            Row::submenu("Damage Chances (%)")
                .description("Adjust per-weapon chances with instant 0% (Min) / 100% (Max)."),
            Row::submenu("Clothing Durability (HP)")
                .description("Separate Clothing HP pools for Jason, Lucia, and NPCs."),
            Row::submenu("Jason Clothing Slots")
                .description("Enable or disable individual damageable slots for Jason."),
            Row::submenu("Lucia Clothing Slots")
                .description("Enable or disable individual damageable slots for Lucia."),
            Row::submenu("NPC Clothing Slots")
                .description("Enable or disable individual damageable slots for NPCs."),
            Row::action("Priority Order")
                .detail(c.priority.label())
                .description("Press Select to cycle slot priority when Random Order is off."),
            Row::toggle("Random Order", c.random_order)
                .description("Pick any enabled worn clothing piece at random."),
            Row::toggle("Damaged Before Removal", c.damaged_before_removal)
                .description("First hit tears/frays a garment before removal."),
            Row::action("Hit Cooldown")
                .detail(format!("{} ms", c.cooldown_ms))
                .description("Press Select to cycle per-ped cooldown (500-5000 ms)."),
            Row::action("Min Damage Threshold")
                .detail(format!("{} HP", c.min_damage_hp))
                .description("Press Select to cycle minimum HP loss per hit (1-25 HP)."),
            Row::toggle("Damage Notifications", c.notify_damage)
                .description("Show notification when clothing is damaged/frayed."),
            Row::toggle("Removal Notifications", c.notify_removal)
                .description("Show notification when clothing is torn off."),
            Row::toggle("Player Tear / Rip SFX", c.player_play_sfx)
                .description("Play crisp procedural cloth-rip audio on Jason & Lucia hits."),
            Row::toggle("NPC Tear / Rip SFX", c.npc_play_sfx)
                .description("Play cloth-rip audio when nearby NPC clothing is damaged or torn off."),
            Row::action("NPC SFX Range")
                .detail(sfx_range_detail(c.npc_sfx_range_m))
                .description("Max distance for NPC tear SFX (10 / 15 / 20 / 25 / 30 / 50 m / Unlimited)."),
            Row::toggle("NPC 3D Positional Audio", c.npc_sfx_3d)
                .description("Camera-relative stereo panning & smooth inverse-square distance rolloff for NPC rips."),
            Row::toggle("Auto-Restore on Death / Reload", c.auto_restore_on_death_reload)
                .description("Automatically restore clothing after death/respawn or save reload."),
            Row::toggle("Anti-Reset Anchor Protection", c.anti_reset_anchor)
                .description("Keeps a tiny unobtrusive anchor when bare so armor/hat/mask never resets outfit (auto-cleared when clothes return)."),
            Row::toggle("Auto-Repair on Wardrobe Open", c.auto_repair_on_wardrobe_open)
                .description("Automatically repair combat damage & strip leftover anchors when opening Safehouse Wardrobe so saving succeeds."),
            Row::toggle("NPC Anatomical Details (Beta)", c.npc_anatomical_details)
                .description("Opt-in: equips skin-tone-matched native body details on stripped adult NPCs."),
            Row::action("Repair Outfit & Clear Anchor (Fix Wardrobe Save)")
                .description("Restores pre-combat outfit if damaged and strips any leftover anti-reset anchor so Wardrobe saving succeeds."),
        ]
    }

    fn chances_rows(&self) -> Vec<Row> {
        let st = self.0.borrow();
        let c = &st.cfg;
        alloc::vec![
            Row::submenu(DamageCategory::BladedMelee.menu_title())
                .detail(format!("{}%", c.chance_bladed))
                .description("Open controls for Bladed / Sharp Melee (+5%, -5%, 0% Min, 100% Max)."),
            Row::submenu(DamageCategory::ExplosionFire.menu_title())
                .detail(format!("{}%", c.chance_explosion))
                .description("Open controls for Explosions / Fire (+5%, -5%, 0% Min, 100% Max)."),
            Row::submenu(DamageCategory::Firearm.menu_title())
                .detail(format!("{}%", c.chance_firearm))
                .description("Open controls for Firearms / Bullets (+5%, -5%, 0% Min, 100% Max)."),
            Row::submenu(DamageCategory::BluntMelee.menu_title())
                .detail(format!("{}%", c.chance_blunt))
                .description("Open controls for Fists / Blunt Melee (+5%, -5%, 0% Min, 100% Max)."),
            Row::action("Set All to 0% (Min)")
                .description("Instantly set all 4 damage type chances to 0%."),
            Row::action("Set All to 100% (Max)")
                .description("Instantly set all 4 damage type chances to 100%."),
            Row::action("Reset All to Defaults")
                .description("Restore default chances (45% / 55% / 20% / 15%)."),
        ]
    }

    fn chance_detail_rows(&self, cat: DamageCategory) -> Vec<Row> {
        let cur = self.0.borrow().cfg.base_chance(cat);
        alloc::vec![
            Row::action("Increase (+5%)")
                .detail(format!("{cur}%"))
                .description("Increase this damage type's chance by 5%."),
            Row::action("Decrease (-5%)")
                .detail(format!("{cur}%"))
                .description("Decrease this damage type's chance by 5%."),
            Row::action("Set to 0% (Min)")
                .detail("0%")
                .description("Instantly snap this damage type to 0%."),
            Row::action("Set to 100% (Max)")
                .detail("100%")
                .description("Instantly snap this damage type to 100%."),
            Row::action("Reset to Default")
                .detail(format!("{}%", cat.default_chance()))
                .description("Reset this damage type back to its default percentage."),
        ]
    }

    fn hp_rows(&self) -> Vec<Row> {
        let st = self.0.borrow();
        let c = &st.cfg;
        alloc::vec![
            Row::submenu("Jason Clothing HP")
                .detail(hp_detail(c.jason_clothing_hp))
                .description("Adjust per-garment HP durability for Jason (0 = instant)."),
            Row::submenu("Lucia Clothing HP")
                .detail(hp_detail(c.lucia_clothing_hp))
                .description("Adjust per-garment HP durability for Lucia (0 = instant)."),
            Row::submenu("NPC Clothing HP")
                .detail(hp_detail(c.npc_clothing_hp))
                .description("Adjust per-garment HP durability for NPCs (0 = instant)."),
        ]
    }

    fn hp_detail_rows(&self, profile: TargetProfile) -> Vec<Row> {
        let cur = self.0.borrow().cfg.clothing_hp(profile);
        alloc::vec![
            Row::action("Increase (+10 HP)")
                .detail(hp_detail(cur))
                .description("Increase Clothing HP by 10 (up to 500 HP)."),
            Row::action("Decrease (-10 HP)")
                .detail(hp_detail(cur))
                .description("Decrease Clothing HP by 10 (down to 0 = instant)."),
            Row::action("Set to 0 HP (Instant)")
                .detail("Instant (0 HP)")
                .description("Remove garments in 1 hit (or 2 hits if Damaged Before Removal is ON)."),
            Row::action("Set to 100 HP")
                .detail("100 HP")
                .description("High durability: garments absorb 100 HP of damage before ripping off."),
            Row::action("Reset to Default")
                .detail(hp_detail(profile.default_clothing_hp()))
                .description("Restore default Clothing HP for this character."),
        ]
    }

    fn slots_rows(&self, profile: TargetProfile) -> Vec<Row> {
        let st = self.0.borrow();
        let toggles = st.cfg.slots(profile);
        ClothingSlot::ALL
            .iter()
            .map(|&slot| {
                let desc = match slot {
                    ClothingSlot::Underwear => {
                        "Allow underwear/bras/lingerie to be damaged (off by default)."
                    }
                    ClothingSlot::Accessories => {
                        "Belts, holsters, headphones, straps, badges (anchor/custom pieces always excluded)."
                    }
                    _ => "Allow this clothing slot to be damaged and removed in combat.",
                };
                Row::toggle(slot.label(), toggles.enabled(slot)).description(desc)
            })
            .collect()
    }

    fn main_page(&self) -> Page {
        Page::new(PAGE_MAIN, "Combat Clothing Damage", self.main_rows())
    }

    fn chances_page(&self) -> Page {
        Page::new(PAGE_CHANCES, "Damage Chances (%)", self.chances_rows())
    }

    fn chance_detail_page(&self, idx: usize) -> Page {
        let cat = DamageCategory::ALL[idx];
        Page::new(
            PAGE_CHANCE_BASE + idx as u32,
            cat.menu_title(),
            self.chance_detail_rows(cat),
        )
    }

    fn hp_page(&self) -> Page {
        Page::new(PAGE_HP, "Clothing Durability (HP)", self.hp_rows())
    }

    fn hp_detail_page(&self, profile: TargetProfile, idx: u32) -> Page {
        Page::new(
            PAGE_HP_BASE + idx,
            format!("{} Clothing HP", profile.label()),
            self.hp_detail_rows(profile),
        )
    }

    fn slots_page(&self, page_id: u32, profile: TargetProfile) -> Page {
        Page::new(
            page_id,
            format!("{} Clothing Slots", profile.label()),
            self.slots_rows(profile),
        )
    }
}

impl MenuHandler for SharedMenu {
    fn open(&mut self, _g: &Game<'_>) -> Result<Page> {
        Ok(self.main_page())
    }

    fn event(&mut self, g: &Game<'_>, menu: &mut Menu, event: Event) -> Result<()> {
        match event {
            Event::Toggled { page: PAGE_MAIN, row, on } => {
                let mut st = self.0.borrow_mut();
                match row {
                    0 => st.cfg.enabled = on,
                    1 => st.cfg.affect_player = on,
                    2 => st.cfg.affect_npcs = on,
                    10 => st.cfg.random_order = on,
                    11 => st.cfg.damaged_before_removal = on,
                    14 => st.cfg.notify_damage = on,
                    15 => st.cfg.notify_removal = on,
                    16 => st.cfg.player_play_sfx = on,
                    17 => st.cfg.npc_play_sfx = on,
                    19 => st.cfg.npc_sfx_3d = on,
                    20 => st.cfg.auto_restore_on_death_reload = on,
                    21 => st.cfg.anti_reset_anchor = on,
                    22 => st.cfg.auto_repair_on_wardrobe_open = on,
                    23 => st.cfg.npc_anatomical_details = on,
                    _ => return Ok(()),
                }
                st.save_config(g);
            }
            Event::Toggled { page, row, on }
                if matches!(page, PAGE_SLOTS_JASON | PAGE_SLOTS_LUCIA | PAGE_SLOTS_NPC) =>
            {
                let profile = match page {
                    PAGE_SLOTS_JASON => TargetProfile::Jason,
                    PAGE_SLOTS_LUCIA => TargetProfile::Lucia,
                    _ => TargetProfile::Npc,
                };
                if let Some(&slot) = ClothingSlot::ALL.get(row) {
                    let mut st = self.0.borrow_mut();
                    st.cfg.slots_mut(profile).set(slot, on);
                    st.save_config(g);
                }
            }
            Event::Selected { page: PAGE_MAIN, row } => match row {
                3 => {
                    {
                        let mut st = self.0.borrow_mut();
                        st.cfg.npc_radius_m = cycle_u32(st.cfg.npc_radius_m, 10, 60, 10);
                        st.save_config(g);
                    }
                    if let Some(p) = menu.page_mut() {
                        p.set_rows(self.main_rows());
                    }
                }
                4 => menu.push(self.chances_page()),
                5 => menu.push(self.hp_page()),
                6 => menu.push(self.slots_page(PAGE_SLOTS_JASON, TargetProfile::Jason)),
                7 => menu.push(self.slots_page(PAGE_SLOTS_LUCIA, TargetProfile::Lucia)),
                8 => menu.push(self.slots_page(PAGE_SLOTS_NPC, TargetProfile::Npc)),
                9 => {
                    {
                        let mut st = self.0.borrow_mut();
                        let next = (st.cfg.priority.as_index() + 1) % PriorityPreset::ALL.len();
                        st.cfg.priority = PriorityPreset::from_index(next);
                        st.save_config(g);
                    }
                    if let Some(p) = menu.page_mut() {
                        p.set_rows(self.main_rows());
                    }
                }
                12 => {
                    {
                        let mut st = self.0.borrow_mut();
                        st.cfg.cooldown_ms = cycle_u32(st.cfg.cooldown_ms, 500, 5000, 500);
                        st.save_config(g);
                    }
                    if let Some(p) = menu.page_mut() {
                        p.set_rows(self.main_rows());
                    }
                }
                13 => {
                    {
                        let mut st = self.0.borrow_mut();
                        st.cfg.min_damage_hp = cycle_u32(st.cfg.min_damage_hp, 1, 25, 2);
                        st.save_config(g);
                    }
                    if let Some(p) = menu.page_mut() {
                        p.set_rows(self.main_rows());
                    }
                }
                18 => {
                    {
                        let mut st = self.0.borrow_mut();
                        st.cfg.npc_sfx_range_m = cycle_npc_sfx_range(st.cfg.npc_sfx_range_m);
                        st.save_config(g);
                    }
                    if let Some(p) = menu.page_mut() {
                        p.set_rows(self.main_rows());
                    }
                }
                24 => {
                    State::repair_outfit_and_clear_anchors(
                        &self.0,
                        g,
                        false,
                        "Outfit repaired & anchor cleared — Wardrobe saving is ready!",
                    )?;
                }
                _ => {}
            },
            Event::Selected { page: PAGE_CHANCES, row } => match row {
                0..=3 => menu.push(self.chance_detail_page(row)),
                4 => {
                    {
                        let mut st = self.0.borrow_mut();
                        for cat in DamageCategory::ALL {
                            st.cfg.set_chance(cat, 0);
                        }
                        st.save_config(g);
                    }
                    if let Some(p) = menu.page_mut() {
                        p.set_rows(self.chances_rows());
                    }
                }
                5 => {
                    {
                        let mut st = self.0.borrow_mut();
                        for cat in DamageCategory::ALL {
                            st.cfg.set_chance(cat, 100);
                        }
                        st.save_config(g);
                    }
                    if let Some(p) = menu.page_mut() {
                        p.set_rows(self.chances_rows());
                    }
                }
                6 => {
                    {
                        let mut st = self.0.borrow_mut();
                        for cat in DamageCategory::ALL {
                            st.cfg.set_chance(cat, cat.default_chance());
                        }
                        st.save_config(g);
                    }
                    if let Some(p) = menu.page_mut() {
                        p.set_rows(self.chances_rows());
                    }
                }
                _ => {}
            },
            Event::Selected { page, row }
                if (PAGE_CHANCE_BASE..PAGE_CHANCE_BASE + 4).contains(&page) =>
            {
                let cat = DamageCategory::ALL[(page - PAGE_CHANCE_BASE) as usize];
                {
                    let mut st = self.0.borrow_mut();
                    let cur = st.cfg.base_chance(cat);
                    let next = match row {
                        0 => cur.saturating_add(5).min(100),
                        1 => cur.saturating_sub(5),
                        2 => 0,
                        3 => 100,
                        4 => cat.default_chance(),
                        _ => cur,
                    };
                    st.cfg.set_chance(cat, next);
                    st.save_config(g);
                }
                if let Some(p) = menu.page_mut() {
                    p.set_rows(self.chance_detail_rows(cat));
                }
            }
            Event::Selected { page: PAGE_HP, row } => match row {
                0 => menu.push(self.hp_detail_page(TargetProfile::Jason, 0)),
                1 => menu.push(self.hp_detail_page(TargetProfile::Lucia, 1)),
                2 => menu.push(self.hp_detail_page(TargetProfile::Npc, 2)),
                _ => {}
            },
            Event::Selected { page, row }
                if (PAGE_HP_BASE..PAGE_HP_BASE + 3).contains(&page) =>
            {
                let profile = match page - PAGE_HP_BASE {
                    0 => TargetProfile::Jason,
                    1 => TargetProfile::Lucia,
                    _ => TargetProfile::Npc,
                };
                {
                    let mut st = self.0.borrow_mut();
                    let cur = st.cfg.clothing_hp(profile);
                    let next = match row {
                        0 => cur.saturating_add(10).min(500),
                        1 => cur.saturating_sub(10),
                        2 => 0,
                        3 => 100,
                        4 => profile.default_clothing_hp(),
                        _ => cur,
                    };
                    st.cfg.set_clothing_hp(profile, next);
                    st.save_config(g);
                }
                if let Some(p) = menu.page_mut() {
                    p.set_rows(self.hp_detail_rows(profile));
                }
            }
            _ => {}
        }
        Ok(())
    }
}

fn load_config(m: &mut Mod) -> Config {
    let mut cfg = Config::default();
    if let Some(b) = m.setting_bool("enabled") { cfg.enabled = b; }
    if let Some(b) = m.setting_bool("affect_player") { cfg.affect_player = b; }
    if let Some(b) = m.setting_bool("affect_npcs") { cfg.affect_npcs = b; }
    if let Some(n) = m.setting_u64("npc_radius_m") { cfg.npc_radius_m = n as u32; }
    if let Some(n) = m.setting_u64("chance_bladed") { cfg.chance_bladed = n as u8; }
    if let Some(n) = m.setting_u64("chance_explosion") { cfg.chance_explosion = n as u8; }
    if let Some(n) = m.setting_u64("chance_firearm") { cfg.chance_firearm = n as u8; }
    if let Some(n) = m.setting_u64("chance_blunt") { cfg.chance_blunt = n as u8; }
    if let Some(s) = m.setting("priority") { cfg.priority = PriorityPreset::from_key(s); }
    if let Some(b) = m.setting_bool("random_order") { cfg.random_order = b; }
    if let Some(b) = m.setting_bool("damaged_before_removal") { cfg.damaged_before_removal = b; }

    // Legacy shared `clothing_hp` fallback, then per-profile overrides.
    if let Some(n) = m.setting_u64("clothing_hp") {
        let hp = n as u32;
        cfg.jason_clothing_hp = hp;
        cfg.lucia_clothing_hp = hp;
        cfg.npc_clothing_hp = hp;
    }
    if let Some(n) = m.setting_u64("jason_clothing_hp") { cfg.jason_clothing_hp = n as u32; }
    if let Some(n) = m.setting_u64("lucia_clothing_hp") { cfg.lucia_clothing_hp = n as u32; }
    if let Some(n) = m.setting_u64("npc_clothing_hp") { cfg.npc_clothing_hp = n as u32; }

    // Legacy shared `strip_underwear` & `slot_*` fallback, then per-profile overrides.
    if let Some(b) = m.setting_bool("strip_underwear") {
        cfg.jason_slots.underwear = b;
        cfg.lucia_slots.underwear = b;
        cfg.npc_slots.underwear = b;
    }
    for slot in ClothingSlot::ALL {
        if let Some(b) = m.setting_bool(slot.legacy_key()) {
            cfg.jason_slots.set(slot, b);
            cfg.lucia_slots.set(slot, b);
            cfg.npc_slots.set(slot, b);
        }
    }
    for profile in [TargetProfile::Jason, TargetProfile::Lucia, TargetProfile::Npc] {
        for slot in ClothingSlot::ALL {
            let key = slot.profile_key(profile);
            if let Some(b) = m.setting_bool(&key) {
                cfg.slots_mut(profile).set(slot, b);
            }
        }
    }

    if let Some(s) = m.setting("excluded_hashes") {
        cfg.excluded_hashes = parse_hex_hash_list(s);
    }
    if let Some(n) = m.setting_u64("cooldown_ms") { cfg.cooldown_ms = n as u32; }
    if let Some(n) = m.setting_u64("min_damage_hp") { cfg.min_damage_hp = n as u32; }
    if let Some(b) = m.setting_bool("notify_damage") { cfg.notify_damage = b; }
    if let Some(b) = m.setting_bool("notify_removal") { cfg.notify_removal = b; }
    // Legacy shared `play_sfx` fallback, then independent Player / NPC overrides.
    if let Some(b) = m.setting_bool("play_sfx") {
        cfg.player_play_sfx = b;
        cfg.npc_play_sfx = b;
    }
    if let Some(b) = m.setting_bool("player_play_sfx") { cfg.player_play_sfx = b; }
    if let Some(b) = m.setting_bool("npc_play_sfx") { cfg.npc_play_sfx = b; }
    if let Some(n) = m.setting_u64("npc_sfx_range_m") { cfg.npc_sfx_range_m = n as u32; }
    if let Some(b) = m.setting_bool("npc_sfx_3d") { cfg.npc_sfx_3d = b; }
    if let Some(b) = m.setting_bool("auto_restore_on_death_reload") {
        cfg.auto_restore_on_death_reload = b;
    }
    if let Some(b) = m.setting_bool("anti_reset_anchor") {
        cfg.anti_reset_anchor = b;
    }
    if let Some(b) = m.setting_bool("auto_repair_on_wardrobe_open") {
        cfg.auto_repair_on_wardrobe_open = b;
    }
    if let Some(b) = m.setting_bool("npc_anatomical_details") {
        cfg.npc_anatomical_details = b;
    }
    cfg.clamp()
}

#[cfg(not(test))]
fn outfit_request_id(o: Outfit) -> [u64; 2] {
    let mut a = viper_rt::command::Args::new();
    a.u32(o.handle());
    // SAFETY: (u32 outfit) -> 12-byte request id in two slots.
    let r = unsafe { viper_rt::command::call(&viper_rt::layout::game::OUTFIT_REQUEST_ID, &a, 2) };
    [r.0[0], r.0[1] & 0xFFFF_FFFF]
}

#[cfg(not(test))]
fn outfit_request_is_loaded(id: [u64; 2]) -> bool {
    let mut a = viper_rt::command::Args::new();
    a.u64(id[0]).u64(id[1]);
    // SAFETY: (12-byte request id in two slots) -> bool.
    unsafe { viper_rt::command::call(&viper_rt::layout::game::OUTFIT_REQUEST_IS_LOADED, &a, 1) }
        .bool()
}

#[cfg(not(test))]
fn apply_outfit_request_id(id: [u64; 2], ped: ScriptHandle) -> bool {
    let mut a = viper_rt::command::Args::new();
    a.handle(ped).u64(id[0]).u64(id[1]).bool(false);
    // SAFETY: (Handle ped, 12-byte request id in two slots, bool) -> bool.
    unsafe { viper_rt::command::call(&viper_rt::layout::game::PED_APPLY_OUTFIT_REQUEST, &a, 1) }
        .bool()
}

/// Applies `(current_items - remove_hash)` with any `unhide_hashes` switched to `USUAL_VARIANT`
/// and each [`AnatomyAdd`] slot resolved in priority order (exact skin-tone candidate ->
/// matching `SLOT_AREOLAS` -> guaranteed-resident fallback) via RAGE9's direct outfit-request
/// path (same pattern as Appearance Menu `fast.rs` & Outfit Tools `shared.rs`):
/// - Unconditionally enables `BARE_LOWER_TAG` (`0xE70F_1EC0_5867_9A99`) under `OUTFIT_LOCK`
///   whenever any ambient lower-body tone piece is included (protects against other mods turning
///   the content tag off between scenes!), plus batch-whitelists any unseen items via `ALLOW`.
/// - Falls back immediately to the guaranteed-resident base item if every preferred candidate is
///   refused by `OUTFIT_ADD_ITEM` (recording the slot in `deferred_upgrades` so it upgrades once
///   its set group finishes streaming).
/// - Uses ONE script `Outfit` handle, releasing cleanly after `OUTFIT_FREE_MS`.
#[cfg(not(test))]
#[allow(clippy::too_many_arguments)]
fn apply_strip_with_items(
    g: &Game<'_>,
    ped: &Ped<'_>,
    current_items: &[Item],
    remove_hash: u32,
    unhide_hashes: &[u32],
    add_items: &[AnatomyAdd],
    allowed_cache: &mut BTreeSet<(u32, u32)>,
    logged_refusals: &mut BTreeSet<u32>,
) -> Option<StripApplyResult> {
    let ped_handle = ped.entity().handle().ok()?;

    // Collect all unseen items to whitelist via `NEEDS` -> `ALLOW`, AND detect if any ambient
    // lower-body tone piece requires `BARE_LOWER_TAG` (`0xE70F_1EC0_5867_9A99`).
    let mut to_allow: Vec<Item> = Vec::with_capacity(current_items.len() + add_items.len() * 4);
    let mut needs_bare_lower_tag = false;
    for &it in current_items {
        if it.hash == remove_hash {
            continue;
        }
        let eff = if unhide_hashes.contains(&it.hash) {
            Item {
                hash: it.hash,
                variant: USUAL_VARIANT,
            }
        } else {
            it
        };
        if is_bare_lower_tagged(eff.hash) {
            needs_bare_lower_tag = true;
        }
        if allowed_cache.insert((eff.hash, eff.variant)) {
            to_allow.push(eff);
        }
    }
    for slot in add_items {
        for &pref in &slot.preferred {
            if is_bare_lower_tagged(pref.hash) {
                needs_bare_lower_tag = true;
            }
            if allowed_cache.insert((pref.hash, pref.variant)) {
                to_allow.push(pref);
            }
            if slot.attach_areola && !slot.ped_has_areola {
                if let Some(areola) = areola_for_nipples(pref.hash) {
                    let a = Item {
                        hash: areola,
                        variant: USUAL_VARIANT,
                    };
                    if allowed_cache.insert((a.hash, a.variant)) {
                        to_allow.push(a);
                    }
                }
            }
        }
        if is_bare_lower_tagged(slot.fallback.hash) {
            needs_bare_lower_tag = true;
        }
        if allowed_cache.insert((slot.fallback.hash, slot.fallback.variant)) {
            to_allow.push(slot.fallback);
        }
    }
    if !to_allow.is_empty() {
        let _ = allow_items_batched(&to_allow);
    }
    if needs_bare_lower_tag {
        // Always ensure `BARE_LOWER_TAG` is active right now even if `allowed_cache` already
        // saw these hashes earlier (Modmee / Hot CofVIe turn the tag back off between scenes!).
        let _ = ensure_bare_lower_tag_allowed();
    }

    let outfit = Outfit::new(g).ok()?;
    let mut added = 0usize;
    let mut present_hashes: BTreeSet<u32> = BTreeSet::new();

    for &it in current_items {
        if it.hash == remove_hash {
            continue;
        }
        let eff = if unhide_hashes.contains(&it.hash) {
            Item {
                hash: it.hash,
                variant: USUAL_VARIANT,
            }
        } else {
            it
        };
        if outfit.add(g, eff).is_ok() {
            added += 1;
            present_hashes.insert(eff.hash);
        }
    }

    let mut deferred_upgrades: Vec<(u32, AnatomyAdd)> = Vec::new();
    let mut added_hashes: Vec<u32> = Vec::new();
    for slot in add_items {
        let outcome = resolve_anatomy_slot_add(slot, &mut present_hashes, USUAL_VARIANT, |cand| {
            outfit.add(g, cand).is_ok()
        });
        if let Some(acc) = outcome.accepted {
            added += 1;
            added_hashes.push(acc.hash);
            if let Some(ar) = outcome.areola_added {
                added += 1;
                added_hashes.push(ar.hash);
            }
            if outcome.used_fallback {
                deferred_upgrades.push((acc.hash, slot.clone()));
                if let Some(&first_pref) = slot.preferred.first() {
                    if logged_refusals.insert(first_pref.hash) {
                        viper::log!(
                            "combat-clothing-damage: skin-tone piece {:08X}:{:08X} not ready yet -> temporary fallback {:08X} (upgrade queued)",
                            first_pref.hash,
                            first_pref.variant,
                            acc.hash,
                        );
                    }
                }
            }
        } else if let Some(&first_pref) = slot.preferred.first() {
            if logged_refusals.insert(first_pref.hash) {
                viper::log!(
                    "combat-clothing-damage: refused piece {:08X}:{:08X} (fallback {:08X}:{:08X})",
                    first_pref.hash,
                    first_pref.variant,
                    slot.fallback.hash,
                    slot.fallback.variant,
                );
            }
        }
    }

    if added == 0 {
        outfit.release(g);
        return None;
    }

    // SAFETY: inside VIper's hook with an `Outfit` handle we own.
    if !unsafe { viper_rt::engine::outfit_request(outfit.handle()) } {
        outfit.release(g);
        return None;
    }

    let req_id = outfit_request_id(outfit);
    if outfit_request_is_loaded(req_id) {
        let applied = g.ped_from_handle(ped_handle).is_some()
            && apply_outfit_request_id(req_id, ped_handle);
        if applied {
            g.after(OUTFIT_FREE_MS, move |g| {
                outfit.release(g);
                Ok(())
            });
            return Some(StripApplyResult {
                deferred_upgrades,
                added_hashes,
            });
        }
        outfit.release(g);
        return None;
    }

    g.when(
        APPLY_TIMEOUT_MS,
        move |_| outfit_request_is_loaded(req_id),
        move |g, loaded| {
            if loaded && g.ped_from_handle(ped_handle).is_some() {
                if apply_outfit_request_id(req_id, ped_handle) {
                    g.after(OUTFIT_FREE_MS, move |g| {
                        outfit.release(g);
                        Ok(())
                    });
                    return Ok(());
                }
            }
            outfit.release(g);
            Ok(())
        },
    );
    Some(StripApplyResult {
        deferred_upgrades,
        added_hashes,
    })
}

/// Atomically swaps temporary Lucia/Jason fallback piece(s) on a stripped NPC to their exact
/// skin-tone-matched preferred piece(s) (+ matching `SLOT_AREOLAS`!) once the set group has
/// published. Returns the number of slots upgraded (0 = still streaming; outfit NOT submitted).
#[cfg(not(test))]
fn apply_tone_upgrade(
    g: &Game<'_>,
    ped: &Ped<'_>,
    current_items: &[Item],
    replacements: &[(u32, AnatomyAdd)],
    allowed_cache: &mut BTreeSet<(u32, u32)>,
) -> usize {
    let Ok(ped_handle) = ped.entity().handle() else {
        return 0;
    };
    let mut to_allow: Vec<Item> = Vec::new();
    let mut needs_bare_lower = false;
    for (_, slot) in replacements {
        for &pref in &slot.preferred {
            if is_bare_lower_tagged(pref.hash) {
                needs_bare_lower = true;
            }
            if allowed_cache.insert((pref.hash, pref.variant)) {
                to_allow.push(pref);
            }
            if slot.attach_areola && !slot.ped_has_areola {
                if let Some(areola) = areola_for_nipples(pref.hash) {
                    let a = Item {
                        hash: areola,
                        variant: USUAL_VARIANT,
                    };
                    if allowed_cache.insert((a.hash, a.variant)) {
                        to_allow.push(a);
                    }
                }
            }
        }
    }
    if !to_allow.is_empty() {
        let _ = allow_items_batched(&to_allow);
    }
    if needs_bare_lower {
        let _ = ensure_bare_lower_tag_allowed();
    }

    let Ok(outfit) = Outfit::new(g) else {
        return 0;
    };
    let mut present_hashes: BTreeSet<u32> = BTreeSet::new();
    let mut upgraded_slots = 0usize;

    // First, try adding the exact skin-tone preferred piece(s) ONLY — if none succeed yet,
    // abort cleanly without touching the ped!
    let mut replaced_fallbacks: BTreeSet<u32> = BTreeSet::new();
    for (fb_hash, slot) in replacements {
        let mut accepted_pref = None;
        for &pref in &slot.preferred {
            if outfit.add(g, pref).is_ok() {
                present_hashes.insert(pref.hash);
                accepted_pref = Some(pref);
                break;
            }
        }
        if let Some(pref) = accepted_pref {
            upgraded_slots += 1;
            replaced_fallbacks.insert(*fb_hash);
            if slot.attach_areola && !slot.ped_has_areola {
                if let Some(areola_hash) = areola_for_nipples(pref.hash) {
                    if !current_items.iter().any(|it| it.hash == areola_hash)
                        && !present_hashes.contains(&areola_hash)
                    {
                        let a = Item {
                            hash: areola_hash,
                            variant: USUAL_VARIANT,
                        };
                        if outfit.add(g, a).is_ok() {
                            present_hashes.insert(areola_hash);
                        }
                    }
                }
            }
        }
    }

    if upgraded_slots == 0 {
        outfit.release(g);
        return 0;
    }

    // Re-add every other currently worn item EXCEPT the temporary fallback hashes we just upgraded.
    for &it in current_items {
        if replaced_fallbacks.contains(&it.hash) || present_hashes.contains(&it.hash) {
            continue;
        }
        if outfit.add(g, it).is_ok() {
            present_hashes.insert(it.hash);
        }
    }

    // SAFETY: inside VIper's hook with an `Outfit` handle we own.
    if !unsafe { viper_rt::engine::outfit_request(outfit.handle()) } {
        outfit.release(g);
        return 0;
    }
    let req_id = outfit_request_id(outfit);
    if outfit_request_is_loaded(req_id) {
        if g.ped_from_handle(ped_handle).is_some() && apply_outfit_request_id(req_id, ped_handle) {
            g.after(OUTFIT_FREE_MS, move |g| {
                outfit.release(g);
                Ok(())
            });
            return upgraded_slots;
        }
        outfit.release(g);
        return 0;
    }
    g.when(
        APPLY_TIMEOUT_MS,
        move |_| outfit_request_is_loaded(req_id),
        move |g, loaded| {
            if loaded && g.ped_from_handle(ped_handle).is_some() {
                if apply_outfit_request_id(req_id, ped_handle) {
                    g.after(OUTFIT_FREE_MS, move |g| {
                        outfit.release(g);
                        Ok(())
                    });
                    return Ok(());
                }
            }
            outfit.release(g);
            Ok(())
        },
    );
    upgraded_slots
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn apply_strip_with_items(
    _g: &Game<'_>,
    _ped: &Ped<'_>,
    _current_items: &[Item],
    _remove_hash: u32,
    _unhide_hashes: &[u32],
    _add_items: &[AnatomyAdd],
    _allowed_cache: &mut BTreeSet<(u32, u32)>,
    _logged_refusals: &mut BTreeSet<u32>,
) -> Option<StripApplyResult> {
    None
}

fn register(m: &mut Mod) {
    let cfg = load_config(m);
    let state = Rc::new(RefCell::new(State::new(cfg)));

    // Standardized Mod Menu action (auto-assigned F5-F12 in Key Bindings).
    m.mod_menu(SharedMenu(state.clone()));

    // Unbound hotkey action for repairing the player's outfit & clearing leftover anchors.
    let st_restore = state.clone();
    m.unbound_action("restore_outfit", move |g| {
        State::repair_outfit_and_clear_anchors(
            &st_restore,
            g,
            false,
            "Outfit repaired & anchor cleared — Wardrobe saving is ready!",
        )
    });

    // Death / respawn / reload observer for Auto-Restore on Death / Reload.
    let st_ev = state.clone();
    m.on_game_event(move |g, ev| {
        if let Ok(mut s) = st_ev.try_borrow_mut() {
            s.on_game_event(g, ev);
        }
        Ok(())
    });

    // Periodic combat damage monitor.
    let st_tick = state.clone();
    m.on_start(move |g| {
        let st = st_tick.clone();
        g.every(POLL_MS, move |g| {
            State::tick(&st, g);
            Ok(Flow::Continue)
        });
        Ok(())
    });

    // Clean teardown on hot reload.
    let st_unload = state.clone();
    m.on_unload(move |_g| {
        if let Ok(mut s) = st_unload.try_borrow_mut() {
            s.tracked.clear();
            s.shot_tracker.clear();
            s.allowed_items.clear();
            s.requested_set_groups.clear();
            s.tone_packs_preloaded = false;
            s.pending_tone_upgrades.clear();
            s.logged_refusals.clear();
            s.audio_arbiter.reset();
            s.auto_restore.reset();
            s.wardrobe_repair.reset();
            s.injected_anchor = None;
        }
        Ok(())
    });
}

/// Checks `IS_PED_ARMED(ped, 4)` (RAGE9 firearm bitmask: guns/projectiles only, excludes melee).
#[cfg(not(test))]
fn ped_is_armed_firearm(ped: &Ped<'_>) -> bool {
    let Ok(h) = ped.entity().handle() else {
        return false;
    };
    let mut a = viper_rt::command::Args::new();
    a.handle(h).u32(4);
    // SAFETY: `IS_PED_ARMED(Handle, u32 kinds) -> bool`; 4 = firearms only.
    unsafe { viper_rt::command::call(&viper_rt::layout::game::IS_PED_ARMED, &a, 1) }.bool()
}

#[cfg(test)]
fn ped_is_armed_firearm(_ped: &Ped<'_>) -> bool {
    false
}

/// Direct `CWeaponInfo` weapon-group hash lookup for weapons not listed in `Game::weapons()`.
#[cfg(not(test))]
fn lookup_weapon_group_hash(weapon_hash: u32) -> Option<u32> {
    use viper_rt::engine::rd;
    use viper_rt::layout::game as g;
    use viper_rt::link::game_addr;

    if weapon_hash == 0 {
        return None;
    }
    // SAFETY: `WEAPON_INFO_FIND` is a verified read-only lookup in `viper-layout`.
    let info = unsafe {
        let find: extern "C" fn(u32) -> usize =
            core::mem::transmute(game_addr(g::WEAPON_INFO_FIND.rva));
        find(weapon_hash)
    };
    if info == 0 {
        return None;
    }
    // SAFETY: `info` is a live `CWeaponInfo*` returned by `WeaponInfo_FindByHash`.
    let data = unsafe { rd::<usize>(info + g::WEAPON_INFO_DATA) };
    if data == 0 {
        return None;
    }
    let group = unsafe { rd::<u32>(data + g::WEAPON_DATA_GROUP) };
    (group != 0).then_some(group)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{BASE_FEMALE_GENITALS, BASE_FEMALE_NIPPLES, GROUP_FEMALE_4TONE, USUAL_VARIANT};

    #[test]
    fn anatomy_slot_resolution_attaches_matching_areola_and_queues_upgrade_on_refusal() {
        // 1. Deep-brown female nipples accepted -> also attaches matching Deep Brown areola (`0xB3AC_D627`),
        //    with `used_fallback == false`!
        let slot = AnatomyAdd {
            preferred: alloc::vec![Item { hash: 0x42D6_759A, variant: USUAL_VARIANT }],
            fallback: BASE_FEMALE_NIPPLES,
            attach_areola: true,
            ped_has_areola: false,
            set_group: Some(GROUP_FEMALE_4TONE),
        };
        let mut present = BTreeSet::new();
        let out = resolve_anatomy_slot_add(&slot, &mut present, USUAL_VARIANT, |_| true);
        assert_eq!(out.accepted, Some(Item { hash: 0x42D6_759A, variant: USUAL_VARIANT }));
        assert_eq!(out.areola_added, Some(Item { hash: 0xB3AC_D627, variant: USUAL_VARIANT }));
        assert!(!out.used_fallback);

        // 2. If ped already wears an areola, skips attaching a duplicate areola.
        let slot_has_areola = AnatomyAdd { ped_has_areola: true, ..slot.clone() };
        let mut present2 = BTreeSet::new();
        let out2 = resolve_anatomy_slot_add(&slot_has_areola, &mut present2, USUAL_VARIANT, |_| true);
        assert_eq!(out2.accepted, Some(Item { hash: 0x42D6_759A, variant: USUAL_VARIANT }));
        assert_eq!(out2.areola_added, None);

        // 3. When preferred piece is still streaming (refused), falls back cleanly to Lucia base
        //    AND marks `used_fallback == true` so deferred upgrade runs once published!
        let mut present3 = BTreeSet::new();
        let out3 = resolve_anatomy_slot_add(&slot, &mut present3, USUAL_VARIANT, |it| {
            it.hash == BASE_FEMALE_NIPPLES.hash
        });
        assert_eq!(out3.accepted, Some(BASE_FEMALE_NIPPLES));
        assert_eq!(out3.areola_added, None);
        assert!(out3.used_fallback);

        // 4. Pale/Vicki (`0xC4F3_ABEA`) refused -> automatically tries secondary LightCaucasian
        //    (`0x768F_20FB`) + LightCaucasian areola (`0x5B0D_65BE`) BEFORE falling back to Lucia!
        let pale_slot = AnatomyAdd {
            preferred: alloc::vec![
                Item { hash: 0xC4F3_ABEA, variant: USUAL_VARIANT },
                Item { hash: 0x768F_20FB, variant: USUAL_VARIANT },
            ],
            fallback: BASE_FEMALE_NIPPLES,
            attach_areola: true,
            ped_has_areola: false,
            set_group: Some(0x13EE_48C8),
        };
        let mut present4 = BTreeSet::new();
        let out4 = resolve_anatomy_slot_add(&pale_slot, &mut present4, USUAL_VARIANT, |it| {
            it.hash != 0xC4F3_ABEA
        });
        assert_eq!(out4.accepted, Some(Item { hash: 0x768F_20FB, variant: USUAL_VARIANT }));
        assert_eq!(out4.areola_added, Some(Item { hash: 0x5B0D_65BE, variant: USUAL_VARIANT }));
        assert!(!out4.used_fallback);
    }

    #[test]
    fn pending_tone_upgrade_merges_chest_and_lower_slots_cleanly() {
        let nip_slot = AnatomyAdd {
            preferred: alloc::vec![Item { hash: 0x42D6_759A, variant: USUAL_VARIANT }],
            fallback: BASE_FEMALE_NIPPLES,
            attach_areola: true,
            ped_has_areola: false,
            set_group: Some(GROUP_FEMALE_4TONE),
        };
        let gen_slot = AnatomyAdd {
            preferred: alloc::vec![Item { hash: 0xCDA1_A082, variant: USUAL_VARIANT }],
            fallback: BASE_FEMALE_GENITALS,
            attach_areola: false,
            ped_has_areola: false,
            set_group: Some(GROUP_FEMALE_4TONE),
        };

        let mut upg = PendingToneUpgrade::new(
            alloc::vec![(BASE_FEMALE_NIPPLES.hash, nip_slot)],
            Some(("DeepBrown", ToneSource::Head)),
            10_000,
        );
        assert_eq!(upg.next_try_ms, 10_000 + TONE_UPGRADE_FIRST_MS);
        assert_eq!(upg.retries_left, TONE_UPGRADE_MAX_RETRIES);

        upg.retries_left = 2;
        upg.merge(
            alloc::vec![(BASE_FEMALE_GENITALS.hash, gen_slot)],
            Some(("DeepBrown", ToneSource::BodyLower)),
            10_500,
        );
        assert_eq!(upg.replacements.len(), 2);
        assert_eq!(upg.retries_left, TONE_UPGRADE_MAX_RETRIES);
    }
}
