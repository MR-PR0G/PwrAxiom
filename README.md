# ⚡ Power Axiom

![Version](https://img.shields.io/badge/Version-0.3.0-blue.svg)
![Platform](https://img.shields.io/badge/Platform-Linux-lightgrey.svg)
![GTK](https://img.shields.io/badge/GUI-GTK4-green.svg)
![Rust](https://img.shields.io/badge/Language-Rust-orange.svg)

**Power Axiom** is an advanced, cross-distribution hardware performance and power management utility for Linux. Built in **Rust** with a cohesive, dark-glass **GTK4** interface, it gives you safe, transparent, daemon-aware control over your CPU, GPU, memory, PCIe, storage, audio, USB, and wireless power states.

---

<p align="center">
  <table border="0" style="border-collapse: collapse; border-style: none;" align="center">
    <tr>
      <td align="center" width="50%" style="border: none; padding: 5px;">
        <img src="/Demos/1.png" alt="Power Axiom Dashboard" style="width: 100%; max-width: 100%; border-radius: 8px;">
      </td>
      <td align="center" width="50%" style="border: none; padding: 5px;">
        <img src="/Demos/2.png" alt="Performance Mode" style="width: 100%; max-width: 100%; border-radius: 8px;">
      </td>
    </tr>
    <tr>
      <td align="center" width="50%" style="border: none; padding: 5px;">
        <img src="/Demos/3.png" alt="Dynamic Theming" style="width: 100%; max-width: 100%; border-radius: 8px;">
      </td>
      <td align="center" width="50%" style="border: none; padding: 5px;">
        <img src="/Demos/4.png" alt="Save Mode" style="width: 100%; max-width: 100%; border-radius: 8px;">
      </td>
    </tr>
  </table>
</p>

---

## ✨ Key Features (v0.3.0)

* 🎛️ **Smart Hardware Profiles:** Five profiles (`Ultra Save`, `Save`, `Balanced`, `Performance`, and `Custom Setup`) tailored to your exact CPU driver (`intel_pstate`, `amd-pstate-epp`, `intel_cpufreq`, `acpi-cpufreq`, or generic).
* 🤝 **Daemon-Aware Execution:** Automatically detects and coordinates with `power-profiles-daemon` (`powerprofilesctl`) for passwordless switching, and warns about active daemons (`tuned`, `tlp`).
* 🔍 **Before → After Confirmation Preview:** Every profile switch opens a modern confirmation dialog displaying exact planned changes (`current → target`) before modifying system parameters.
* 🛠️ **Unified Custom Setup:** Fine-grained, safety-bounded controls for scaling governor, EPP, max CPU frequency cap (`35%–100%`), Turbo/Boost, optional core cap (`0 = all`), bounded undervolt offset (`-50..0 mV`, applied only if supported/unlocked), display-safe GPU power target, PCIe ASPM, SATA ALPM, USB autosuspend (HID keyboards/mice always excluded), audio power save, Wi-Fi power save, VM writeback, and NMI watchdog.
* ⚡ **Real Memory Boost:** Inspects live RAM/cache/swap breakdown from `/proc/meminfo` and safely reclaims Linux page/slab cache (`sync && drop_caches=3`) without closing any running applications.
* 📊 **Accurate Real-Time Monitoring:** Direct `/proc/stat` total and per-core CPU utilization (500ms polling, zero EMA lag on numeric readouts), online-core frequency averaging, RAPL wrap-around handling, and multi-vendor GPU telemetry (NVIDIA / AMD / Intel) via `gatherer` / `nvtop`.
* 🎨 **GTK4-Native Liquid Glass UI:** Uses `@define-color` and a single reusable `CssProvider` with XDG-compliant persistence (`~/.config/pwraxiom/`), compatible across GTK 4.6–4.18+.
* 🛡️ **Polkit + Tiling-WM Fallback:** Uses `pkexec` when a Polkit GUI agent is active, and gracefully offers a one-time `sudo` password prompt (never stored) on tiling Wayland compositors like Niri, Hyprland, or Sway.
* 🐧 **Cross-Distro Installer:** Supports Arch, Debian 13+/Ubuntu, Fedora/RHEL, and openSUSE using runtime packages (no `-dev` bloat) and proper `pkexec`/`polkitd` handling.

---

## 🚀 Power Profiles

| Profile | Description |
| :--- | :--- |
| ⚡ **Performance** | `performance` governor, Turbo/Boost enabled, high GPU target, `performance` ASPM, `max_performance` SATA ALPM, audio power save disabled, low writeback latency (`500 cs`). |
| ⚖️ **Balanced** | Dynamic P-State `powersave` + `balance_performance` EPP (or `schedutil` fallback), 100% frequency cap, balanced GPU/ASPM/SATA defaults. |
| 🔋 **Save** | 75% CPU frequency cap, `balance_power` EPP, low-power GPU target, `min_power` SATA, USB autosuspend (excluding HID), audio & Wi-Fi power save enabled (`3000 cs`). |
| 🌙 **Ultra Save** | Aggressive laptop battery mode: 45% CPU frequency cap, Turbo/Boost **disabled**, `power` EPP, `powersupersave` ASPM, Intel iGPU capped safely (~45%) / AMD DPM `low`, USB/Audio/Wi-Fi saving, `6000 cs` writeback, NMI watchdog off. |
| 🛠️ **Custom Setup** | Unified, theme-matched control panel with Reset Defaults, live clamping, and preview-before-apply. |

---

## 📥 Installation

```bash
git clone https://github.com/MR-PR0G/PwrAxiom.git
cd PwrAxiom
chmod +x installer.sh
sudo ./installer.sh
```

Launch from your application menu (**Power Axiom**) or terminal:

```bash
pwraxiom
```

---

## ⚙️ Building From Source

### 1. Build Dependencies

| Distribution | Command |
| :--- | :--- |
| **Arch Linux** | `sudo pacman -S --needed base-devel rust cargo gtk4 glib2 libdrm dbus pciutils` |
| **Debian / Ubuntu** | `sudo apt install -y build-essential rustc cargo libgtk-4-dev libglib2.0-dev libdbus-1-dev libdrm-dev pciutils` |
| **Fedora / RHEL** | `sudo dnf groupinstall -y "Development Tools" && sudo dnf install -y rust cargo gtk4-devel glib2-devel dbus-devel libdrm-devel pciutils` |

### 2. Test & Compile

```bash
cargo test -p power_axiom
cargo build -p power_axiom --release
```

### 3. Install Your Build

```bash
sudo ./installer.sh
```

---

## 📂 Project Structure

```text
pwraxiom/
├── Cargo.toml              # Workspace configuration (v0.3.0)
├── Cargo.lock              # Dependency lockfile
├── installer.sh            # Cross-distro runtime installer
├── pwraxiomicon.png        # Application icon
├── Demos/                  # Screenshots
├── src/
│   ├── main.rs             # GTK4 window entry point & startup
│   ├── config.rs           # XDG-compliant config persistence (theme/profile/custom)
│   ├── backend/
│   │   ├── hardware.rs     # Capability probing (CPU driver, EPP, ASPM, GPU, daemons)
│   │   ├── executor.rs     # Privileged runner (root / pkexec / one-time sudo fallback)
│   │   ├── profiles.rs     # Profile policy engine, CustomConfig clamping & preview
│   │   ├── memory.rs       # Safe non-destructive Memory Boost engine
│   │   └── manager.rs      # Global backend state coordinator
│   └── ui/
│       ├── dashboard.rs    # Live /proc/stat monitoring, GPU cards & Memory Boost dialog
│       ├── controls.rs     # Planet profile controls & before/after confirmation dialog
│       ├── custom_setup.rs # Unified Custom Setup menu
│       ├── settings.rs     # Theme picker & update checker
│       ├── spotlight.rs    # GTK4-native cursor spotlight effect
│       └── style.css       # @define-color liquid glass theme
└── gatherer/               # Hardware telemetry crate (Mission Center / nvtop)
```

---

## 📜 Acknowledgments

* **[Mission Center](https://github.com/Slimbook-Team/mission-center):** Hardware metrics gathering logic in `gatherer/` is adapted under the GPL license.
