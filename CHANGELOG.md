# Changelog

## v0.1.0-beta.1

- Initial beta release of Combat Clothing Damage for Jason, Lucia, and optional nearby NPCs.
- Added combat damage detection with per-category probability sliders: Bladed / Sharp Melee (default 45%), Explosions / Fire (default 55%), Firearms / Bullets (default 20%), and Fists / Blunt Melee (default 15%).
- Added customizable clothing removal priority order presets (default: Outerwear -> Top -> Accessories -> Bottoms -> Shoes) plus a Random Order toggle and opt-in Underwear stripping toggle (off by default).
- Added optional two-stage Damaged-First-Then-Removed mode and per-ped cooldown anti-spam throttling.
- Added toggleable notifications and game frontend audio cues for clothing damage and removal.
- Added in-game VIper mod menu (auto-assigned in Key Bindings), rebindable Restore Outfit action, persisted TOML settings, and custom VIper Launcher settings UI.
- Built on RAGE9's native outfit item system (`Ped::take_off` / `Outfit::apply`) with body/hair/skin/tattoo exclusion so it never conflicts with Appearance Menu, Modmee, Outfit Tools, VISF, or CBBE.
