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

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::RefCell;

use viper::appearance::{Item, Outfit};
use viper::audio;
use viper::menu::{Event, Menu, MenuHandler, Page, Row};
use viper::{EntityKind, Flow, Game, Mod, Ped, Result};

use crate::catalog::ClothingIndex;
use crate::config::{
    apply_hit_stage, classify_hit, effective_chance_pct, select_target_piece, Config,
    CooldownGate, DamageCategory, HitOutcome, PriorityPreset, Rng, WornPiece,
};

/// Verified GTA VI frontend audio set and sound hashes (zero external audio files).
const MENU_SOUNDS: u32 = 0xC39B_8368;
const SOUND_DAMAGE: u32 = 0x2290_93E8;
const SOUND_REMOVE: u32 = 0x9437_2832;

const POLL_MS: u64 = 150;
const MAX_TRACKED_NPCS: usize = 24;
const PAGE_MAIN: u32 = 1;
const PAGE_CHANCES: u32 = 2;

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
        let _ = s.set("strip_underwear", self.cfg.strip_underwear);
        let _ = s.set("cooldown_ms", self.cfg.cooldown_ms as i64);
        let _ = s.set("min_damage_hp", self.cfg.min_damage_hp as i64);
        let _ = s.set("notify_damage", self.cfg.notify_damage);
        let _ = s.set("notify_removal", self.cfg.notify_removal);
        let _ = s.set("play_sfx", self.cfg.play_sfx);
        let _ = s.save();
    }

    fn tick(&mut self, g: &Game<'_>) {
        if !self.cfg.enabled {
            return;
        }
        if !self.catalog.ensure_loaded() {
            return;
        }
        self.ensure_weapons(g);

        let now = g.now_ms();
        let _ = self.rng.next_u64() ^ now;

        let Ok(player) = g.player() else {
            return;
        };
        let player_ped: Ped<'_> = *player;
        let player_key = PedKey::of(&player_ped);
        let Ok(player_pos) = player_ped.position() else {
            return;
        };

        let all_peds: Vec<Ped<'_>> = g
            .entities(EntityKind::Ped)
            .into_iter()
            .filter_map(|e| e.as_ped())
            .collect();

        if self.cfg.affect_player {
            self.process_ped(g, &player_ped, player_key, true, now, &all_peds);
        }

        if self.cfg.affect_npcs {
            let max_dist = self.cfg.npc_radius_m as f32;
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
                self.process_ped(g, &npc, key, false, now, &all_peds);
            }
        }

        self.tracked
            .retain(|&k, t| k == player_key || now.saturating_sub(t.last_seen_ms) < 15_000);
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

        let category = self.detect_damage_category(g, ped, key, delta, all_peds);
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
                self.catalog.slot_of(it.hash).map(|slot| WornPiece {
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
            track.original_items = Some(items);
        }

        let outcome = apply_hit_stage(target, &mut track.damaged_items, self.cfg.damaged_before_removal);
        track.cooldown.record(now);

        match outcome {
            HitOutcome::Damaged(piece) => {
                if is_player {
                    if self.cfg.play_sfx {
                        let _ = audio::play_frontend(g, MENU_SOUNDS, SOUND_DAMAGE);
                    }
                    if self.cfg.notify_damage {
                        let _ = g.notify(&format!(
                            "Clothing damaged: {} frayed by {}!",
                            piece.slot.label(),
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
                            let _ = audio::play_frontend(g, MENU_SOUNDS, SOUND_REMOVE);
                        }
                        if self.cfg.notify_removal {
                            let _ = g.notify(&format!(
                                "Clothing torn off: {} destroyed by {}!",
                                piece.slot.label(),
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
        all_peds: &[Ped<'_>],
    ) -> DamageCategory {
        let on_fire = victim.entity().is_on_fire().unwrap_or(false);
        let pos = victim.position().ok();
        let nearby_fire = pos
            .and_then(|p| g.fire_count_in_range(p, 4.5).ok())
            .is_some_and(|c| c > 0);

        let mut best_attacker: Option<(f32, &str, &str)> = None;
        if let Some(vpos) = pos {
            for other in all_peds {
                if PedKey::of(other) == victim_key {
                    continue;
                }
                let Ok(opos) = other.position() else {
                    continue;
                };
                let d = opos.distance(vpos);
                if d > 45.0 {
                    continue;
                }
                if let Ok(Some(w)) = other.weapon_in_hand() {
                    if let Some((grp, name)) = self.weapons.get(&w.hash()) {
                        let better = match best_attacker {
                            None => true,
                            Some((bd, _, _)) => d < bd,
                        };
                        if better {
                            best_attacker = Some((d, grp.as_str(), name.as_str()));
                        }
                    }
                }
            }
        }

        classify_hit(
            on_fire,
            nearby_fire,
            delta,
            best_attacker.map(|(_, g, n)| (g, n)),
            best_attacker.map(|(d, _, _)| d),
        )
    }

    fn restore_player_outfit(state: &Rc<RefCell<State>>, g: &Game<'_>) -> Result<()> {
        let player = g.player()?;
        let ped: Ped<'_> = *player;
        let key = PedKey::of(&ped);

        let orig_items = {
            let mut st = state.borrow_mut();
            if st.restoring {
                let _ = g.notify("Outfit restore already in progress...");
                return Ok(());
            }
            let Some(track) = st.tracked.get_mut(&key) else {
                let _ = g.notify("No combat clothing damage to restore.");
                return Ok(());
            };
            track.damaged_items.clear();
            track.cooldown.reset();
            let items = track.original_items.take();
            track.stripped_count = 0;
            items
        };

        let Some(items) = orig_items else {
            let _ = g.notify("Outfit is already intact.");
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
            let _ = g.notify("Nothing to restore.");
            return Ok(());
        }

        state.borrow_mut().restoring = true;
        let st_done = state.clone();
        let play_sfx = state.borrow().cfg.play_sfx;
        let res = outfit.apply(g, &ped, move |g, result| {
            outfit.release(g);
            st_done.borrow_mut().restoring = false;
            match result {
                Ok(()) => {
                    if play_sfx {
                        let _ = audio::play_frontend(g, MENU_SOUNDS, SOUND_DAMAGE);
                    }
                    let _ = g.notify("Outfit restored!");
                }
                Err(e) => {
                    let _ = g.notify(&format!("Could not restore outfit: {e}"));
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
            Row::action("Priority Order")
                .detail(c.priority.label())
                .description("Press Select to cycle slot priority when Random Order is off."),
            Row::toggle("Random Order", c.random_order)
                .description("Pick any worn removable clothing piece at random."),
            Row::toggle("Damaged Before Removal", c.damaged_before_removal)
                .description("First hit tears/frays a garment; second hit removes it."),
            Row::toggle("Include Underwear", c.strip_underwear)
                .description("Allow underwear/bras/lingerie to be removed last (off by default)."),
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
                .description("Play built-in audio cues on clothing damage & removal."),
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

    fn main_page(&self) -> Page {
        Page::new(PAGE_MAIN, "Combat Clothing Damage", self.main_rows())
    }

    fn chances_page(&self) -> Page {
        Page::new(PAGE_CHANCES, "Damage Chances (%)", self.chances_rows())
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
                    6 => st.cfg.random_order = on,
                    7 => st.cfg.damaged_before_removal = on,
                    8 => st.cfg.strip_underwear = on,
                    11 => st.cfg.notify_damage = on,
                    12 => st.cfg.notify_removal = on,
                    13 => st.cfg.play_sfx = on,
                    _ => return Ok(()),
                }
                st.save_config(g);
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
                14 => {
                    State::restore_player_outfit(&self.0, g)?;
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
    if let Some(b) = m.setting_bool("strip_underwear") { cfg.strip_underwear = b; }
    if let Some(n) = m.setting_u64("cooldown_ms") { cfg.cooldown_ms = n as u32; }
    if let Some(n) = m.setting_u64("min_damage_hp") { cfg.min_damage_hp = n as u32; }
    if let Some(b) = m.setting_bool("notify_damage") { cfg.notify_damage = b; }
    if let Some(b) = m.setting_bool("notify_removal") { cfg.notify_removal = b; }
    if let Some(b) = m.setting_bool("play_sfx") { cfg.play_sfx = b; }
    cfg.clamp()
}

fn register(m: &mut Mod) {
    let cfg = load_config(m);
    let state = Rc::new(RefCell::new(State::new(cfg)));

    // Standardized Mod Menu action (auto-assigned F5-F12 in Key Bindings).
    m.mod_menu(SharedMenu(state.clone()));

    // Unbound hotkey action for restoring the player's outfit.
    let st_restore = state.clone();
    m.unbound_action("restore_outfit", move |g| State::restore_player_outfit(&st_restore, g));

    // Periodic combat damage monitor.
    let st_tick = state.clone();
    m.on_start(move |g| {
        let st = st_tick.clone();
        g.every(POLL_MS, move |g| {
            if let Ok(mut s) = st.try_borrow_mut() {
                s.tick(g);
            }
            Ok(Flow::Continue)
        });
        Ok(())
    });

    // Clean teardown on hot reload.
    let st_unload = state.clone();
    m.on_unload(move |_g| {
        if let Ok(mut s) = st_unload.try_borrow_mut() {
            s.tracked.clear();
        }
        Ok(())
    });
}
