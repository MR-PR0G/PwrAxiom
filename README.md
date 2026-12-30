# ⚡ Power Axiom

![Version](https://img.shields.io/badge/Version-0.4.0-blue.svg)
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

## ✨ Key Features (v0.4.0)

* 🎛️ **Smart Hardware Profiles:** Five profiles (`Ultra Save`, `Save`, `Balanced`, `Performance`, and `Custom Setup`) tailored to your exact CPU driver (`intel_pstate`, `amd-pstate-epp`, `intel_cpufreq`, `acpi-cpufreq`, or generic) with **NVIDIA power limit (`nvidia-smi -pl`)**, **Intel RAPL PL1**, and **readback verification** (`governor`, `epp`, `aspm`).
* 🔄 **Baseline Snapshot & Restore:** Automatically saves the initial system sysfs state (`~/.config/pwraxiom/baseline.json`) before the first profile change so you can safely roll back.
* 🪶 **Ultra-Lightweight Background Daemon (`--daemon`):** Optional headless `systemd --user` service (`pwraxiom-daemon.service`) monitoring **AC ↔ Battery** transitions (auto-switching `powerprofilesctl`) and **runaway CPU processes** with desktop notifications (`notify-send`) — zero GTK overhead.
* 🔋 **Battery & Laptop Health:** Displays live AC/Battery status, charge percentage, remaining time, and battery health (`energy_full / energy_full_design`).
* 🛡️ **Allowlisted Polkit Helper:** Ships `/usr/local/bin/pwraxiom-helper` and `/usr/share/polkit-1/actions/com.pwraxiom.policy` with strict argument validation (no arbitrary shell execution), plus graceful one-time `sudo` fallback on tiling compositors.
* 🧹 **Real Memory Boost & Fork Stability:** Non-destructive cache reclaim (`sync && drop_caches=3`) and fixed `gatherer/src/platform/linux/fork.rs` (`waitpid` timeout + `SIGKILL` + `libc::_exit`) preventing hung/zombie child processes.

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
