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

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::RefCell;

#[cfg(not(test))]
use viper::appearance::APPLY_TIMEOUT_MS;
use viper::appearance::{Item, Outfit};
use viper::events::GameEvent;
use viper::menu::{Event, Menu, MenuHandler, Page, Row};
#[cfg(not(test))]
use viper::ScriptHandle;
use viper::{DeathState, EntityKind, Flow, Game, Mod, Model, Ped, Result, TaskKind, Vec3};

#[cfg(not(test))]
use crate::catalog::USUAL_VARIANT;
use crate::catalog::{
    allow_items_batched, ensure_set_group_published, is_known_anchor_hash,
    is_wardrobe_or_shop_open, ped_adult_gender_of, plan_npc_anatomy, resident_anchor_for,
    BodyCoverage, ClothingIndex, INJECTED_ANCHOR_HASHES, KNOWN_ANCHOR_HASHES,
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
            logged_refusals: BTreeSet::new(),
            audio_arbiter: AudioArbiter::default(),
            auto_restore: AutoRestoreMachine::default(),
            rng: Rng::new(0xC0BA_7C10_7419_DA3A),
            restoring: false,
        }
    }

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

                    st.tracked
                        .retain(|&k, t| k == player_key || now.saturating_sub(t.last_seen_ms) < 15_000);
                    st.shot_tracker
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
                let mut add_items: Vec<(Item, Item)> = Vec::new();
                let mut applying_npc_anatomy = false;
                let mut injecting_player_anchor: Option<u32> = None;

                if is_player {
                    if needs_anti_reset_anchor(
                        self.cfg.anti_reset_anchor,
                        remaining_wearables,
                        already_has_anchor,
                    ) {
                        if let Some(anchor) = resident_anchor_for(profile) {
                            add_items.push((anchor, anchor));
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
                                    &mut self.rng,
                                    |group| ensure_set_group_published(group, requested_groups),
                                );
                                if !plan.is_empty() {
                                    unhide_hashes = plan.unhide_hashes;
                                    add_items = plan.add_items;
                                    applying_npc_anatomy = true;
                                }
                            }
                        }
                    }
                }

                let mut anatomy_applied = false;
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
                        Some(true) => {
                            anatomy_applied = applying_npc_anatomy;
                            if let Some(anchor_hash) = injecting_player_anchor {
                                self.injected_anchor = Some(anchor_hash);
                            }
                            true
                        }
                        _ => ped.take_off(piece.hash).is_ok(),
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
                            || (anatomy_applied && self.npc_anatomy_total == 1)
                        {
                            viper::log!(
                                "combat-clothing-damage: stripped NPC {} ({:#010x}) via {} (strips: {}, anatomy: {})",
                                piece.slot.short_label(),
                                piece.hash,
                                category.label(),
                                self.npc_strips_total,
                                self.npc_anatomy_total,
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
/// and each `(preferred, fallback)` item attached atomically via RAGE9's direct outfit-request
/// path (same pattern as Appearance Menu `fast.rs` & Outfit Tools `shared.rs`):
/// - Batch-whitelists story/nude-tagged items via `ALLOW` under `OUTFIT_LOCK` before `outfit.add`
///   so adult anatomical pieces and NPC items are never silently refused.
/// - Falls back immediately to the guaranteed-resident base item if a preferred candidate is
///   refused by `OUTFIT_ADD_ITEM`.
/// - Uses ONE script `Outfit` handle (instead of `Outfit::apply`'s 2-slot copy + `wears_exactly`
///   loop which times out on NPCs), applying synchronously when resident or as soon as loaded,
///   then releasing cleanly after `OUTFIT_FREE_MS`.
#[cfg(not(test))]
#[allow(clippy::too_many_arguments)]
fn apply_strip_with_items(
    g: &Game<'_>,
    ped: &Ped<'_>,
    current_items: &[Item],
    remove_hash: u32,
    unhide_hashes: &[u32],
    add_items: &[(Item, Item)],
    allowed_cache: &mut BTreeSet<(u32, u32)>,
    logged_refusals: &mut BTreeSet<u32>,
) -> Option<bool> {
    let ped_handle = ped.entity().handle().ok()?;

    // Collect all items we intend to add so we whitelist any story/nude-gated ones in ONE lock.
    let mut to_allow: Vec<Item> = Vec::with_capacity(current_items.len() + add_items.len() * 2);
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
        if allowed_cache.insert((eff.hash, eff.variant)) {
            to_allow.push(eff);
        }
    }
    for &(pref, fb) in add_items {
        if allowed_cache.insert((pref.hash, pref.variant)) {
            to_allow.push(pref);
        }
        if pref != fb && allowed_cache.insert((fb.hash, fb.variant)) {
            to_allow.push(fb);
        }
    }
    if !to_allow.is_empty() {
        let _ = allow_items_batched(&to_allow);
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

    for &(pref, fb) in add_items {
        if present_hashes.contains(&pref.hash) || present_hashes.contains(&fb.hash) {
            continue;
        }
        if outfit.add(g, pref).is_ok() {
            added += 1;
            present_hashes.insert(pref.hash);
        } else if pref != fb && outfit.add(g, fb).is_ok() {
            added += 1;
            present_hashes.insert(fb.hash);
        } else if logged_refusals.insert(pref.hash) {
            viper::log!(
                "combat-clothing-damage: refused piece {:08X}:{:08X} (fallback {:08X}:{:08X})",
                pref.hash,
                pref.variant,
                fb.hash,
                fb.variant,
            );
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
            return Some(true);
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
    Some(true)
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn apply_strip_with_items(
    _g: &Game<'_>,
    _ped: &Ped<'_>,
    _current_items: &[Item],
    _remove_hash: u32,
    _unhide_hashes: &[u32],
    _add_items: &[(Item, Item)],
    _allowed_cache: &mut BTreeSet<(u32, u32)>,
    _logged_refusals: &mut BTreeSet<u32>,
) -> Option<bool> {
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
