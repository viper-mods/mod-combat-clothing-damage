# Changelog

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
