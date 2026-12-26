//! Combat Clothing Damage: dynamic combat clothing tearing & removal for Jason,
//! Lucia, and optional nearby NPCs.
//!
//! Uses RAGE9's native outfit item APIs (`Outfit::of`, `Ped::take_off`, `Outfit::apply`)
//! so it stays 100% compatible with Appearance Menu, Modmee, Outfit Tools, VISF, and CBBE.

#![cfg_attr(not(test), no_std)]
#![cfg_attr(test, allow(dead_code))]

extern crate alloc;

mod catalog;
mod config;
mod sfx;

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::RefCell;

use viper::appearance::{Item, Outfit};
use viper::events::GameEvent;
use viper::menu::{Event, Menu, MenuHandler, Page, Row};
use viper::{DeathState, EntityKind, Flow, Game, Mod, Model, Ped, Result, TaskKind};

use crate::catalog::ClothingIndex;
#[cfg(not(test))]
use crate::config::classify_weapon_group_hash;
use crate::config::{
    apply_hit_stage, classify_hit_multi, classify_weapon_group, effective_chance_pct,
    parse_hex_hash_list, select_target_piece, AttackerObservation, AutoRestoreMachine,
    ClothingSlot, Config, CooldownGate, DamageCategory, HitOutcome, PriorityPreset,
    RestoreTrigger, Rng, WornPiece,
};
use crate::sfx::RipCue;

const POLL_MS: u64 = 150;
const RECENT_SHOT_WINDOW_MS: u64 = 2000;
const MAX_TRACKED_NPCS: usize = 24;
const PAGE_MAIN: u32 = 1;
const PAGE_CHANCES: u32 = 2;
const PAGE_SLOTS: u32 = 3;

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

struct PedTrack {
    last_health: f32,
    cooldown: CooldownGate,
    damaged_items: BTreeMap<u32, u8>,
    original_items: Option<Vec<Item>>,
    stripped_count: u32,
    last_seen_ms: u64,
}

impl PedTrack {
    fn new(health: f32, now_ms: u64) -> Self {
        Self {
            last_health: health,
            cooldown: CooldownGate::default(),
            damaged_items: BTreeMap::new(),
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
    /// Last seen player ped key (detects silent ped-handle resets across save reloads).
    last_player_key: Option<PedKey>,
    /// Last poll timestamp (detects loading screen / savegame reload gaps).
    last_tick_ms: Option<u64>,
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
            last_player_key: None,
            last_tick_ms: None,
            auto_restore: AutoRestoreMachine::default(),
            rng: Rng::new(0xC0BA_7C10_7419_DA3A),
            restoring: false,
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
        for slot in ClothingSlot::ALL {
            let _ = s.set(slot.setting_key(), self.cfg.slot_enabled(slot));
        }
        let _ = s.set("strip_underwear", self.cfg.slot_underwear);
        let _ = s.set("cooldown_ms", self.cfg.cooldown_ms as i64);
        let _ = s.set("min_damage_hp", self.cfg.min_damage_hp as i64);
        let _ = s.set("notify_damage", self.cfg.notify_damage);
        let _ = s.set("notify_removal", self.cfg.notify_removal);
        let _ = s.set("play_sfx", self.cfg.play_sfx);
        let _ = s.set("auto_restore_on_death_reload", self.cfg.auto_restore_on_death_reload);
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
        if let Some(t) = self.tracked.get_mut(&player_key) {
            t.damaged_items.clear();
            t.original_items = None;
            t.stripped_count = 0;
            t.cooldown.reset();
        }
    }

    fn tick(state: &Rc<RefCell<State>>, g: &Game<'_>) {
        let now = g.now_ms();
        let restore_action = {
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

            // Detect silent ped-handle reset (e.g. save reload / mission restart without event).
            if let Some(prev_key) = st.last_player_key {
                if prev_key != player_key {
                    let cur_model = player_ped.entity().model().ok();
                    let same_model = match (&st.player_snapshot, cur_model) {
                        (Some((snap_model, _)), Some(m)) => *snap_model == m,
                        _ => false,
                    };
                    let enabled = st.cfg.auto_restore_on_death_reload;
                    let had_damage = st.player_damaged;
                    st.auto_restore.on_player_spawned(now, enabled, had_damage, same_model);
                }
            }
            st.last_player_key = Some(player_key);

            let enabled = st.cfg.auto_restore_on_death_reload;
            let trigger = st.auto_restore.poll_ready(now, is_alive, enabled);
            if trigger == RestoreTrigger::ClearOnly {
                st.clear_player_damage_state(player_key);
                st.tracked.retain(|&k, _| k == player_key);
            }

            if trigger == RestoreTrigger::RestoreOutfit {
                true
            } else {
                let Ok(player_pos) = player_ped.position() else {
                    return;
                };

                let all_peds: Vec<Ped<'_>> = g
                    .entities(EntityKind::Ped)
                    .into_iter()
                    .filter_map(|e| e.as_ped())
                    .collect();

                st.update_shot_tracker(&all_peds, now);

                if st.cfg.affect_player && is_alive {
                    st.process_ped(g, &player_ped, player_key, true, now, &all_peds);
                }

                if st.cfg.affect_npcs {
                    let max_dist = st.cfg.npc_radius_m as f32;
                    let mut nearby: Vec<(f32, Ped<'_>)> = all_peds
                        .iter()
                        .copied()
                        .filter(|p| PedKey::of(p) != player_key)
                        .filter_map(|p| {
                            let pos = p.position().ok()?;
                            let d = pos.distance(player_pos);
                            (d <= max_dist).then_some((d, p))
                        })
                        .collect();
                    nearby.sort_by(|a, b| a.0.total_cmp(&b.0));
                    for (_, npc) in nearby.into_iter().take(MAX_TRACKED_NPCS) {
                        let key = PedKey::of(&npc);
                        st.process_ped(g, &npc, key, false, now, &all_peds);
                    }
                }

                st.tracked
                    .retain(|&k, t| k == player_key || now.saturating_sub(t.last_seen_ms) < 15_000);
                st.shot_tracker
                    .retain(|_, &mut (_, seen)| now.saturating_sub(seen) < 15_000);
                false
            }
        };

        if restore_action {
            let _ = State::restore_player_outfit(state, g, true);
        }
    }

    fn update_shot_tracker(&mut self, all_peds: &[Ped<'_>], now: u64) {
        for ped in all_peds {
            let Ok(ts) = ped.last_fired_ms() else {
                continue;
            };
            if ts == 0 {
                continue;
            }
            let key = PedKey::of(ped);
            match self.shot_tracker.get_mut(&key) {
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
                    self.shot_tracker.insert(key, (ts, seen_at));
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

    fn process_ped(
        &mut self,
        g: &Game<'_>,
        ped: &Ped<'_>,
        key: PedKey,
        is_player: bool,
        now: u64,
        all_peds: &[Ped<'_>],
    ) {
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
            if cur_hp >= prev {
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

        let category = self.detect_damage_category(g, ped, key, delta, now, all_peds);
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

        let Some(track) = self.tracked.get_mut(&key) else {
            return;
        };
        let Some(target) = select_target_piece(&worn, &track.damaged_items, &self.cfg, &mut self.rng) else {
            return;
        };

        if track.original_items.is_none() {
            track.original_items = Some(items.clone());
        }
        if is_player {
            if self.player_snapshot.is_none() {
                if let Ok(model) = ped.entity().model() {
                    self.player_snapshot = Some((model, items));
                }
            }
            self.player_damaged = true;
        }

        let outcome = apply_hit_stage(target, &mut track.damaged_items, self.cfg.damaged_before_removal);
        track.cooldown.record(now);

        match outcome {
            HitOutcome::Damaged(piece) => {
                if is_player {
                    if self.cfg.play_sfx {
                        sfx::play_rip(RipCue::Fray);
                    }
                    if self.cfg.notify_damage {
                        let _ = g.notify(&format!(
                            "Clothing damaged: {} frayed by {}!",
                            piece.slot.short_label(),
                            category.label()
                        ));
                    }
                }
            }
            HitOutcome::Removed(piece) => {
                if ped.take_off(piece.hash).is_ok() {
                    track.stripped_count = track.stripped_count.saturating_add(1);
                    if is_player {
                        if self.cfg.play_sfx {
                            sfx::play_rip(RipCue::TearOff);
                        }
                        if self.cfg.notify_removal {
                            let _ = g.notify(&format!(
                                "Clothing torn off: {} destroyed by {}!",
                                piece.slot.short_label(),
                                category.label()
                            ));
                        }
                    }
                }
            }
        }
    }

    fn detect_damage_category(
        &self,
        g: &Game<'_>,
        victim: &Ped<'_>,
        victim_key: PedKey,
        delta: f32,
        now: u64,
        all_peds: &[Ped<'_>],
    ) -> DamageCategory {
        let on_fire = victim.entity().is_on_fire().unwrap_or(false);
        let pos = victim.position().ok();
        let nearby_fire = pos
            .and_then(|p| g.fire_count_in_range(p, 4.5).ok())
            .is_some_and(|c| c > 0);

        let mut attackers: Vec<AttackerObservation> = Vec::new();
        if let Some(vpos) = pos {
            for other in all_peds {
                let okey = PedKey::of(other);
                if okey == victim_key {
                    continue;
                }
                let Ok(opos) = other.position() else {
                    continue;
                };
                let d = opos.distance(vpos);
                if d > 120.0 {
                    continue;
                }

                let fired_recently = self.ped_fired_recently(okey, now);
                let is_shooting = other
                    .task_of(TaskKind::SHOOT)
                    .is_ok_and(|t| t.status(g).is_active());
                let is_fighting = d <= 6.0
                    && other
                        .task_of(TaskKind::FIGHT)
                        .is_ok_and(|t| t.status(g).is_active());
                let armed_firearm = ped_is_armed_firearm(other);
                let weapon_category = other
                    .weapon_in_hand()
                    .ok()
                    .flatten()
                    .and_then(|w| self.weapon_category_of(w.hash()));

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
        }

        classify_hit_multi(on_fire, nearby_fire, delta, &attackers)
    }

    fn restore_player_outfit(state: &Rc<RefCell<State>>, g: &Game<'_>, silent_if_none: bool) -> Result<()> {
        let player = g.player()?;
        let ped: Ped<'_> = *player;
        let key = PedKey::of(&ped);
        let cur_model = ped.entity().model().ok();

        let orig_items = {
            let mut st = state.borrow_mut();
            if st.restoring {
                if !silent_if_none {
                    let _ = g.notify("Outfit restore already in progress...");
                }
                return Ok(());
            }
            let from_track = st.tracked.get_mut(&key).and_then(|t| {
                t.damaged_items.clear();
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
            from_track.or(from_snapshot)
        };

        let Some(items) = orig_items else {
            if !silent_if_none {
                let _ = g.notify("Outfit is already intact.");
            }
            return Ok(());
        };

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
                        let _ = g.notify(if silent_if_none {
                            "Combat clothing auto-restored!"
                        } else {
                            "Outfit restored!"
                        });
                    }
                }
                Err(e) => {
                    if !silent_if_none {
                        let _ = g.notify(&format!("Could not restore outfit: {e}"));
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

fn cycle_u8(val: u8, step: u8, max: u8) -> u8 {
    if val >= max { 0 } else { (val + step).min(max) }
}

fn cycle_u32(val: u32, min: u32, max: u32, step: u32) -> u32 {
    if val >= max { min } else { (val + step).min(max) }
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
                .description("Adjust per-weapon-category clothing tear probabilities."),
            Row::submenu("Clothing Slots")
                .description("Enable or disable damage individually per slot (Masks, Jewelry, Tops, etc.)."),
            Row::action("Priority Order")
                .detail(c.priority.label())
                .description("Press Select to cycle slot priority when Random Order is off."),
            Row::toggle("Random Order", c.random_order)
                .description("Pick any enabled worn clothing piece at random."),
            Row::toggle("Damaged Before Removal", c.damaged_before_removal)
                .description("First hit tears/frays a garment; second hit removes it."),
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
            Row::toggle("Tear / Rip SFX", c.play_sfx)
                .description("Play crisp procedural cloth-rip audio on damage & removal."),
            Row::toggle("Auto-Restore on Death / Reload", c.auto_restore_on_death_reload)
                .description("Automatically restore clothing after death/respawn or save reload."),
            Row::action("Restore Player Outfit")
                .description("Restore any clothing removed during combat."),
        ]
    }

    fn chances_rows(&self) -> Vec<Row> {
        let st = self.0.borrow();
        let c = &st.cfg;
        alloc::vec![
            Row::action("Bladed / Sharp Melee")
                .detail(format!("{}%", c.chance_bladed))
                .description("Knives, machetes, hatchets, axes, blades. Select to step +5%."),
            Row::action("Explosions / Fire")
                .detail(format!("{}%", c.chance_explosion))
                .description("Explosions, grenades, rockets, fire, molotovs. Select to step +5%."),
            Row::action("Firearms / Bullets")
                .detail(format!("{}%", c.chance_firearm))
                .description("Pistols, SMGs, rifles, shotguns, snipers. Select to step +5%."),
            Row::action("Fists / Blunt Melee")
                .detail(format!("{}%", c.chance_blunt))
                .description("Unarmed strikes, bats, crowbars, general combat. Select to step +5%."),
        ]
    }

    fn slots_rows(&self) -> Vec<Row> {
        let st = self.0.borrow();
        let c = &st.cfg;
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
                Row::toggle(slot.label(), c.slot_enabled(slot)).description(desc)
            })
            .collect()
    }

    fn main_page(&self) -> Page {
        Page::new(PAGE_MAIN, "Combat Clothing Damage", self.main_rows())
    }

    fn chances_page(&self) -> Page {
        Page::new(PAGE_CHANCES, "Damage Chances (%)", self.chances_rows())
    }

    fn slots_page(&self) -> Page {
        Page::new(PAGE_SLOTS, "Clothing Slots", self.slots_rows())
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
                    7 => st.cfg.random_order = on,
                    8 => st.cfg.damaged_before_removal = on,
                    11 => st.cfg.notify_damage = on,
                    12 => st.cfg.notify_removal = on,
                    13 => st.cfg.play_sfx = on,
                    14 => st.cfg.auto_restore_on_death_reload = on,
                    _ => return Ok(()),
                }
                st.save_config(g);
            }
            Event::Toggled { page: PAGE_SLOTS, row, on } => {
                if let Some(&slot) = ClothingSlot::ALL.get(row) {
                    let mut st = self.0.borrow_mut();
                    st.cfg.set_slot_enabled(slot, on);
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
                4 => {
                    menu.push(self.chances_page());
                }
                5 => {
                    menu.push(self.slots_page());
                }
                6 => {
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
                9 => {
                    {
                        let mut st = self.0.borrow_mut();
                        st.cfg.cooldown_ms = cycle_u32(st.cfg.cooldown_ms, 500, 5000, 500);
                        st.save_config(g);
                    }
                    if let Some(p) = menu.page_mut() {
                        p.set_rows(self.main_rows());
                    }
                }
                10 => {
                    {
                        let mut st = self.0.borrow_mut();
                        st.cfg.min_damage_hp = cycle_u32(st.cfg.min_damage_hp, 1, 25, 2);
                        st.save_config(g);
                    }
                    if let Some(p) = menu.page_mut() {
                        p.set_rows(self.main_rows());
                    }
                }
                15 => {
                    State::restore_player_outfit(&self.0, g, false)?;
                }
                _ => {}
            },
            Event::Selected { page: PAGE_CHANCES, row } => {
                {
                    let mut st = self.0.borrow_mut();
                    match row {
                        0 => st.cfg.chance_bladed = cycle_u8(st.cfg.chance_bladed, 5, 100),
                        1 => st.cfg.chance_explosion = cycle_u8(st.cfg.chance_explosion, 5, 100),
                        2 => st.cfg.chance_firearm = cycle_u8(st.cfg.chance_firearm, 5, 100),
                        3 => st.cfg.chance_blunt = cycle_u8(st.cfg.chance_blunt, 5, 100),
                        _ => return Ok(()),
                    }
                    st.save_config(g);
                }
                if let Some(p) = menu.page_mut() {
                    p.set_rows(self.chances_rows());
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
    // Legacy `strip_underwear` key still honored if `slot_underwear` isn't explicitly set.
    if let Some(b) = m.setting_bool("strip_underwear") { cfg.slot_underwear = b; }
    for slot in ClothingSlot::ALL {
        if let Some(b) = m.setting_bool(slot.setting_key()) {
            cfg.set_slot_enabled(slot, b);
        }
    }
    if let Some(s) = m.setting("excluded_hashes") {
        cfg.excluded_hashes = parse_hex_hash_list(s);
    }
    if let Some(n) = m.setting_u64("cooldown_ms") { cfg.cooldown_ms = n as u32; }
    if let Some(n) = m.setting_u64("min_damage_hp") { cfg.min_damage_hp = n as u32; }
    if let Some(b) = m.setting_bool("notify_damage") { cfg.notify_damage = b; }
    if let Some(b) = m.setting_bool("notify_removal") { cfg.notify_removal = b; }
    if let Some(b) = m.setting_bool("play_sfx") { cfg.play_sfx = b; }
    if let Some(b) = m.setting_bool("auto_restore_on_death_reload") {
        cfg.auto_restore_on_death_reload = b;
    }
    cfg.clamp()
}

fn register(m: &mut Mod) {
    let cfg = load_config(m);
    let state = Rc::new(RefCell::new(State::new(cfg)));

    // Standardized Mod Menu action (auto-assigned F5-F12 in Key Bindings).
    m.mod_menu(SharedMenu(state.clone()));

    // Unbound hotkey action for restoring the player's outfit.
    let st_restore = state.clone();
    m.unbound_action("restore_outfit", move |g| State::restore_player_outfit(&st_restore, g, false));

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
            s.auto_restore.reset();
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
