# Changelog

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
