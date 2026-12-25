# Combat Clothing Damage

A freestanding `#![no_std]` VIper mod for GTA VI that adds dynamic combat clothing damage and removal for **Jason / Lucia** and (optionally) **nearby NPCs**.

## Features

- **Targets**: Independent toggles for the **Player (Jason / Lucia)** and **Nearby NPCs** (opt-in, configurable scan radius).
- **Per-Damage-Type Probabilities**:
  - **Bladed / Sharp Melee** (knives, machetes, hatchets, axes, blades): default `45%`
  - **Explosions / Fire**: default `55%`
  - **Firearms / Bullets**: default `20%`
  - **Fists / Blunt Melee**: default `15%`
- **Clothing Priority & Random Order**:
  - Customizable priority presets (default: `Outerwear -> Top -> Accessories -> Bottoms -> Shoes`)
  - **Random Order** toggle
  - Opt-in **Include Underwear** toggle (`off` by default)
- **Two-Stage Damage or Instant Removal**:
  - Optional **Damaged First, Then Removed** mode (first hit tears/frays a garment; next successful hit strips it)
  - Configurable **Per-Ped Cooldown** to prevent rapid-fire spam
- **Feedback & Polish**:
  - Toggleable **Damage** and **Removal** notifications
  - Toggleable **Tear / Rip SFX** using built-in game frontend audio (zero external files)
  - One-click **Restore Outfit** in the in-game menu and via a rebindable hotkey (`restore_outfit`)
- **Non-Invasive Compatibility**:
  - Uses RAGE9's native outfit item APIs (`Outfit::of`, `Ped::take_off`, `Outfit::apply`) and excludes all body/hair/skin/tattoo/makeup/piercing pieces so it stays 100% compatible with **Appearance Menu**, **Modmee**, **Outfit Tools**, **VISF**, and **CBBE**.

## Controls

- **Open Menu**: Auto-assigned in the VIper Launcher's **Key Bindings** tab (`F5`–`F12`).
- **Restore Outfit**: Unbound by default; bind `restore_outfit` in **Key Bindings** or trigger it from the in-game menu.

## Building & Testing

```sh
# Run offline unit tests on host
cargo test --target $(rustc -vV | awk '/host:/ {print $2}')

# Build release DLL for GTA VI (x86_64-pc-windows-msvc via rust-lld)
cargo build --release --locked
```

## License

GPL-3.0-or-later
