# Changelog

## v0.2.1-beta.5

- Fixed **NPC Anatomical Details (Beta)** skin-tone matching so stripped adult female and male NPCs reliably match their real skin tone instead of falling back to Lucia/Jason's tone or a random tone:
  - **Unified 1,548-entry skin-tone table** (`src/skin_tone.rs`): covers all verified `bodylowers` (150), `bodyuppers` (156), and `head` (1,241) hashes across GTA VI `1.0.2.1` (5 female tiers: `LightCaucasian`, `DeepBrown`, `OliveLatina`, `FairAsian`, `PaleVicki`; 4 male tiers: `MalePale`, `MaleLightMed`, `MaleTanOlive`, `MaleDeepBrown`) with zone-specific priority (`bodyuppers -> bodylowers -> head` for chest, `bodylowers -> bodyuppers -> head` for lower) and deterministic base fallback (never rolling a random wrong tone from the pool).
  - **Proven 4-tone set-group mapping + proactive multi-set preloading**: fixed `set_group_for_piece` to target the verified 4-tone female pack (`0x90E5_D421` / `a_f_y_aa_nudist_nude_mixed_mid_00`) and 4-tone male pack (`0x3333_5AD2` / `a_m_o_aa_nudisthippie_nude_mixed_mid_00`), upgraded `ensure_set_group_published` to request ALL distinct outfit sets of each group (up to 16 sets so every skin tone variant publishes instead of only set #0), and proactively preloads both packs (plus `ModelOutfit::default_for`) once when `affect_npcs && npc_anatomical_details` is enabled.
  - **Explicit `BARE_LOWER_TAG` (`0xE70F_1EC0_5867_9A99`) whitelisting before every ambient genital insert**: unconditionally enables RAGE9's bare-lower content tag under `OUTFIT_LOCK` whenever attaching any non-Lucia female vulva or non-Jason male penis tone (so `OUTFIT_ADD_ITEM` never refuses skin-tone genitals even if another mod such as Modmee or Hot CofVIe switched the tag off between scenes).
  - **Matching ambient female `SLOT_AREOLAS` (`0x0458_B227`)**: automatically attaches the matching tone areola (`0x5B0D_65BE` Light, `0xB3AC_D627` Deep Brown, `0x7998_A2D4` Olive/Fair, `0xB6EB_5CA8` Pale/Vicki) alongside accepted ambient female nipples when the ped doesn't already wear one.
  - **Automatic deferred tone upgrade (`PendingToneUpgrade`)**: if an NPC is stripped before the 4-tone pack finishes streaming and temporarily receives a base fallback piece, automatically swaps it to their exact skin-tone-matched anatomy (+ matching areola) ~1 s later once published.

## v0.2.1-beta.4

- Fixed native Safehouse Wardrobe `"Current outfit can't be saved"` / `"Restricted ~1~ can't be saved"` errors caused by leftover unowned anti-reset anchors (`0x71FA_0D78` Lucia's restricted story prison anklet, `0xBD78_0BCC` Jason's bangle, `0x3C0C_BB33`, `0x82F4_0164`, `0x2416_B112`) or torn combat outfits:
  - **Auto-clear leftover anchor when clothes return**: automatically strips injected anti-reset anchors as soon as the player is wearing normal clothing (`wearable_count > 0`) using a zero-overhead `PED_IS_WEARING` pre-check so anchors never linger after combat (while keeping them intact when completely bare).
  - **New toggle: `Auto-Repair & Clear Anchor on Wardrobe Open`** (`auto_repair_on_wardrobe_open`, default **ON**, in-game Mod Menu + Launcher UI): detects native Safehouse Wardrobe open (`SHOP_MENU` `0x4CE0_2008` via read-only `g_UiAppMgr` check, zero hooks, rising-edge debounced) and automatically repairs combat damage / strips any leftover anchor so Wardrobe saving succeeds seamlessly.
  - **Upgraded 1-click menu action (and hotkey): `Repair Outfit & Clear Anchor (Fix Wardrobe Save)`**: restores the pre-combat snapshot if damaged AND strips all leftover anti-reset anchors even if the player already changed clothes after combat.

## v0.2.1-beta.3

- Split **Tear / Rip SFX** into two independent toggles (with full backwards-compatibility for legacy `play_sfx` configs):
  - **Player Tear / Rip SFX** (`player_play_sfx`, default ON) for Jason & Lucia.
  - **NPC Tear / Rip SFX** (`npc_play_sfx`, default ON) for nearby NPCs.
- Added **NPC SFX Range** (`npc_sfx_range_m`, default `25 m`, presets `10 / 15 / 20 / 25 / 30 / 50 m / Unlimited`): NPCs beyond the configured range skip audio synthesis and playback completely (zero work).
- Added **NPC 3D Positional Audio** (`npc_sfx_3d`, default ON):
  - Computes camera-relative directional stereo panning (`(npc_pos - cam_pos)` projected onto the rendered camera's right/forward basis with constant-power pan law and subtle rear-hemisphere occlusion) plus smooth inverse-square distance rolloff `1 / (1 + (d / 10)^2)` tapered cleanly at `npc_sfx_range_m`.
  - Pre-synthesizes each cue's 22,050 Hz mono dry master once and renders per-hit 16-bit stereo PCM into a double-buffered static WAV slot (`< 30 us` per rip event, `0.00%` continuous CPU load, zero per-rip allocations, zero PE imports).

## v0.2.1-beta.2

- Improved **NPC Anatomical Details (Beta)** compatibility on **LMB 0.9.1** and multi-mod setups + added exact skin-tone matching:
  - Added hook-tolerant 32-byte prologue verification (`check_prologue`) on `NEEDS`, `ALLOW`, `ENTER` (`sysCritSec_Lock` at `0x0000_4B40`), `LEAVE`, `HAS_STYLE`, and `ARCHETYPE` (accepts standard `E9 rel32` / `FF 25 abs64` detours + `0xCC`/`0x90` padding with intact trailing bytes, logging once when calling through another mod's hook) so charlock whitelisting no longer silently skips when `sysCritSec_Lock` is hooked.
  - Added a 136-entry `BY_LOWER` skin-tone mapping table (8 `fr1` female tone sets + 3 `mr1` male tone sets) plus a non-blocking lazy outfit set-group publisher (`OutfitSetGroup_IsPublished` + `OutfitRecord_Request` — zero hooks, zero patches): uses the NPC's exact skin-tone-matched anatomy when its set group is published, and streams unpublished groups asynchronously in the background while immediately applying guaranteed-resident base fallbacks (`0xC4A50FF5` / `0x5BA5864B` / `0x7D49E472`) with zero stall.
  - Refined chest/lower body coverage detection to also recognize `armortorso` (`0xF8BB65BE`), `armorleg` (`0x8E88BCDE`), `bikini` (`0x4629D693`), and `tights` (`0x4217F5C3`) without making tactical armor strippable.

## v0.2.1-beta.1

- Fixed **NPC Anatomical Details (Beta)** not applying on stripped adult NPCs:
  - Replaced the broken `NAMES`-table string lookup (where GTA VI body pieces are unnamed) with direct RAGE9 kind-hash discovery (`bodynipples`/`bodynipples2`, `bodygenitals2`, `bodygenitals`) + `PARENT`-inherited variant resolution, always seeded with verified guaranteed-resident 1.0.2.1 adult base pieces (`0xC4A50FF5` female nipples, `0x5BA5864B` female vulva, `0x7D49E472` male penis — never picking unwearable engine-rejected `mr1` shapes).
  - Added lazy RAGE9 content-tag whitelisting (`HAS_STYLE` / `NEEDS` / `ALLOW` under `OUTFIT_LOCK`, identical to Appearance Menu & Outfit Tools; zero hooks, zero startup overhead) before `OUTFIT_ADD_ITEM` with automatic base-item fallback and direct single-slot `OUTFIT_REQUEST` + `PED_APPLY_OUTFIT_REQUEST` application (avoids `Outfit::apply`'s 2-slot copy and `wears_exactly` timeout on NPCs).
  - Replaced naive slot matching with exact per-kind body-coverage tracking (properly handling bras, jackets-only, dresses/jumpsuits/bodysuits/swimsuits exposing both chest & lower body atomically, and unhiding already-worn `0x6E40CCF6` blank-placeholder anatomy variants), plus expanded NPC clothing kind coverage (`dresses`, `jumpsuits`, `overalls`, `rompers`, `bodysuits`, `sweaters`, `glasses`, `belts`, `scarves`, `earbuds`, `bags`).
  - Made adult gender detection hook-proof by reading `CEntity::ARCHETYPE` (`CPed + 0x20`) directly with `GET_ARCHETYPE_FROM_HASH` fallback.
- Fixed **Tear / Rip SFX** not playing on NPC clothing damage and removal:
  - Wired both `Fray` (damaged) and `TearOff` (removed) procedural cloth-rip WAV cues for nearby NPCs (up to `npc_radius_m`) with RAGE-style 4-tier distance attenuation (100% <= 6 m, 68% <= 16 m, 42% <= 32 m, 24% <= 60 m) and a priority audio arbiter so multi-NPC explosions/fights play the closest highest-priority rip without cutting off an in-progress tear-off.

## v0.2.0

- Promoted `v0.2.0` to Stable! Includes:
  - Per-damage-type chances with instant **0% (Min)** / **100% (Max)** buttons (in-game menu + Launcher UI).
  - Separate **Clothing Durability (HP)** pools and independent **Clothing Slots** sections for **Jason**, **Lucia**, and **NPCs** (12 granular slots each, Underwear off by default).
  - Accurate firearm/gunshot, explosion/fire, bladed melee, and blunt/fist classification.
  - O(1) live RAGE9 `PIECES` catalog lookup for dynamically streamed NPC outfits + optimized 150 ms combat tick.
  - Crisp procedural 22,050 Hz fabric fray & tear-off WAV SFX via dynamic `winmm.dll::PlaySoundA` (zero static imports, zero external files).
  - **Auto-Restore on Death / Reload** (ON by default) and **Anti-Reset Anchor Protection** (ON by default; permanently excludes all 5 verified Appearance Menu / `bbc-mods` anchor hashes + custom `pieces.txt` hashes) for 100% compatibility with Appearance Menu, Modmee, Outfit Tools, VISF, and CBBE.
  - Opt-in **NPC Anatomical Details (Beta)** toggle (OFF by default, lazy-loaded only when enabled).

## v0.2.0-beta.5

- Restored `v0.2.0-beta.3`'s exact minimal 2-site startup (`PIECES` + `KINDS` only) for maximum Modmee / VISE compatibility:
  - Removed `NAMES` (`0x041A_8CA2`) from startup `SITES` and deferred all `NAMES` / `VARIANTS` / `AnatomicalPool` reads strictly lazily until `NPC Anatomical Details (Beta)` is explicitly enabled and an adult NPC is stripped (zero `NAMES`/`ARCHETYPE` reads at startup or when the toggle is OFF).
  - Kept full **Anti-Reset Anchor Protection** (permanent exclusion of all 5 verified Appearance Menu / `bbc-mods` anchor hashes + automatic resident anchor when bare).

## v0.2.0-beta.4

- Fixed RAGE9 default-outfit reset when equipping an armored vest or adjusting Hat / Glasses / Mask after Jason or Lucia's clothes are stripped:
  - Permanently excluded all 5 verified Appearance Menu / `bbc-mods` resident anchor hashes (`0xBD78_0BCC`, `0x3C0C_BB33`, `0x82F4_0164`, `0x71FA_0D78`, `0x2416_B112`) so they are never damaged or stripped even when `Jewelry` is enabled.
  - Added built-in **Anti-Reset Anchor Protection** (`anti_reset_anchor`, **ON by default**): when the last wearable piece is stripped from Jason or Lucia, automatically attaches the gender-matched `bbc-mods`-safe resident anchor (`0xBD78_0BCC` for Jason, `0x71FA_0D78` for Lucia) so equipping armor or toggling accessories never snaps back to the default outfit — works both standalone and alongside Appearance Menu / Outfit Tools / Modmee / VISF / CBBE.
- Added opt-in **NPC Anatomical Details (Beta)** toggle (`npc_anatomical_details`, **OFF by default**): when an adult NPC's Top or Bottoms/Underwear is stripped, randomly equips a gender-matched native RAGE9 `bodynipples` / `bodygenitals` catalog piece (strictly verified adult human rig only; inherits the NPC's native `skintone` automatically; zero external assets).

## v0.2.0-beta.3

- Added instant **0% (Min)** and **100% (Max)** buttons (plus **+5% / -5% / Reset** and **Set All 0% / 100%**) for every Damage Type percentage in both the in-game menu and VIper Launcher UI.
- Added separate **Clothing HP (Durability)** settings for **Jason**, **Lucia**, and **NPCs** (`jason_clothing_hp`, `lucia_clothing_hp`, `npc_clothing_hp`, `0` = instant 1-hit removal).
- Separated **Clothing Slots** into three independent sections — **Jason Clothing Slots**, **Lucia Clothing Slots**, and **NPC Clothing Slots** — in the in-game menu, persisted TOML config, and Launcher UI (backwards-compatible with legacy `slot_*` keys).
- Fixed NPC clothing damage missing dynamically streamed NPC outfits: added O(1) on-demand Swiss-table lookup against RAGE9's live `PIECES` catalog whenever a newly-streamed NPC item hash is encountered, while keeping all anchor/custom/body exclusions intact.
- Optimized the 150 ms combat tick hot path: single `position()` pass per ped, 120 m spatial culling before gunshot tracking, lazy damage classification, and zero outfit-snapshot cloning for NPCs.

## v0.2.0-beta.2

- Added **Auto-Restore on Death / Reload** toggle (`auto_restore_on_death_reload`, **ON by default**) in the in-game Mod Menu, persisted TOML config, and VIper Launcher settings UI.
  - Automatically restores the player's pristine outfit and clears combat damage state after dying & respawning (waiting ~1.5 s after respawn so hospital fade-in completes cleanly) or reloading a save / restarting a mission.
  - Safely verifies the respawned ped has the same character model so character switches (Jason <-> Lucia) are never overwritten.
  - When toggled OFF, combat clothing damage state is preserved across death/reload and can still be restored manually at any time.

## v0.2.0-beta.1

- Added a dedicated **Clothing Slots** submenu (both in-game and in the VIper Launcher settings UI) with individual persisted toggles for every damageable clothing slot: **Outerwear / Jackets**, **Tops / Shirts**, **Bottoms / Pants**, **Shoes / Footwear**, **Headwear / Hats**, **Masks**, **Eyewear / Glasses**, **Gloves**, **Jewelry**, **Bags**, **Accessories / Gear**, and **Underwear** (off by default).
- Permanently excluded **Appearance Menu / Outfit Tools anchor & custom pieces**:
  - Automatically reads `mods\viper_appearance_menu\pieces.txt` (if present) and permanently excludes all custom/cloned piece hashes.
  - Permanently excludes all anchor/technical/identity kinds (`pins`, `tags`, `tapes`, `patches`, `medical`, `hairaccs`, `specialcase`, `fitted`, `*presets`, all piercings, nails, and all `kept` body/hair/skin/tattoo/makeup kinds) so custom body/outfit swaps (Appearance Menu, Outfit Tools, Modmee, VISF, CBBE) never break.
  - Added optional `excluded_hashes` TOML setting for excluding any additional custom anchor hex hashes.
- Fixed silent clothing rip/tear audio: replaced the quiet/muted in-game menu click with procedurally synthesized 22,050 Hz 16-bit mono fabric fray & tear-off WAV cues played asynchronously via dynamically resolved `winmm.dll::PlaySoundA` (`SND_MEMORY | SND_ASYNC | SND_NODEFAULT`, zero static imports, zero external files).

## v0.1.0-beta.2

- Fixed bullet / gunfire hits being misclassified as blunt / fist damage:
  - Added epoch-independent `Ped::last_fired_ms()` gunshot tracking across all nearby peds (up to 120 m) and active `TaskKind::SHOOT` detection so gunfire is reliably classified as `Firearm` even when NPCs use weapons outside the player inventory catalog or when pedestrians stand nearby.
  - Added `IS_PED_ARMED(ped, 4)` (RAGE9 firearm bitmask) and direct `CWeaponInfo` weapon-group hash fallback so every pistol, revolver, SMG, rifle, shotgun, sniper, MG, and stun gun is recognized.
  - Prioritized active gunfire over passive nearby pedestrians while preserving accurate `BladedMelee`, `ExplosionFire`, and `BluntMelee` detection during close-quarters fights.

## v0.1.0-beta.1

- Initial beta release of Combat Clothing Damage for Jason, Lucia, and optional nearby NPCs.
- Added combat damage detection with per-category probability sliders: Bladed / Sharp Melee (default 45%), Explosions / Fire (default 55%), Firearms / Bullets (default 20%), and Fists / Blunt Melee (default 15%).
- Added customizable clothing removal priority order presets (default: Outerwear -> Top -> Accessories -> Bottoms -> Shoes) plus a Random Order toggle and opt-in Underwear stripping toggle (off by default).
- Added optional two-stage Damaged-First-Then-Removed mode and per-ped cooldown anti-spam throttling.
- Added toggleable notifications and game frontend audio cues for clothing damage and removal.
- Added in-game VIper mod menu (auto-assigned in Key Bindings), rebindable Restore Outfit action, persisted TOML settings, and custom VIper Launcher settings UI.
- Built on RAGE9's native outfit item system (`Ped::take_off` / `Outfit::apply`) with body/hair/skin/tattoo exclusion so it never conflicts with Appearance Menu, Modmee, Outfit Tools, VISF, or CBBE.
