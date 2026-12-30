# ⚡ Power Axiom

![Version](https://img.shields.io/badge/Version-0.4.0-ffaa00.svg)
![Platform](https://img.shields.io/badge/Platform-Linux-lightgrey.svg)
![GTK](https://img.shields.io/badge/GUI-GTK4-green.svg)
![Rust](https://img.shields.io/badge/Language-Rust-orange.svg)
![License](https://img.shields.io/badge/License-GPL--3.0-blue.svg)

**Power Axiom** is a modern, cross-distribution Linux power management and real-time hardware monitoring utility built with **Rust** and **GTK4**. It delivers daemon-aware, kernel-level control over your CPU, GPU, memory, PCIe, storage, battery, audio, USB, and wireless power states — wrapped in a minimal, responsive dark/light glass interface with instant native CSS hover and zero bloat.

<p align="center">
  <img src="Demos/dashboard.png" alt="Power Axiom Dashboard" width="90%" style="border-radius: 14px;">
</p>

---

## ✨ What Makes Power Axiom Stand Out

- **🧠 Smart Hardware-Aware Profiles:** Five tailored profiles (`Ultra Save`, `Save`, `Balanced`, `Performance`, `Custom Setup`) that detect your exact scaling driver (`intel_pstate`, `amd-pstate-epp`, `acpi-cpufreq`), GPU vendor, RAPL PL1 bounds, NVIDIA power limits, EPP policies, and active daemons (`power-profiles-daemon`).
- **💾 Saved Custom Presets / Scenes:** Build, name, save, load, and delete unlimited custom hardware configurations (`~/.config/pwraxiom/presets.json`) right from the Custom Setup bar — ideal for *Gaming*, *Coding*, *Travel*, or *Silent* workflows.
- **📊 Real-Time Analog Telemetry:** Direct `/proc/stat` per-core utilization (no EMA readout lag), analog thermal color gradients (`white → amber → red`), dedicated `SYS POWER` / 60s rolling average wattage / `SYS TEMP` / fan RPM / battery health card, and clean `0%–100%` GPU bars.
- **🧹 Two-Stage Memory Boost:** Non-destructive **Safe Clean** (page/slab cache reclaim without closing apps) plus optional **Deep Clean (Stage 2)** (safe swap flush only when sufficient RAM headroom exists), with live freed percentage badge.
- **🔄 Baseline Snapshot & Verification:** Automatically records your initial sysfs state (`~/.config/pwraxiom/baseline.json`) before the first tweak, stores your previous state before each change, verifies active parameters after applying (`governor`, `epp`, `aspm`), and lets you restore your baseline anytime.
- **🪶 Ultra-Lightweight `--daemon` Mode:** Optional headless `systemd --user` service (`pwraxiom-daemon.service`) that monitors **AC ↔ Battery** transitions and **runaway CPU processes** (with desktop notifications via `notify-send`) with **zero GTK overhead**.
- **🛡️ Allowlisted Polkit Security:** Ships `/usr/local/bin/pwraxiom-helper` and `/usr/share/polkit-1/actions/com.pwraxiom.policy` with strict argument validation (no arbitrary shell execution), plus a seamless one-time `sudo` fallback on tiling compositors without a GUI Polkit agent.
- **🎨 Minimal, Responsive UI:** Dark & Light themes, scrollable accent palette (amber default), adaptive `SYS POWER` / `SYS TEMP` layout (side-by-side when compact, stacked when spacious), collapsible 2-column Custom Setup with floating overlay actions, and smooth first-frame loading.

---

## 🚀 Power Profiles

| Profile | Highlights |
| :--- | :--- |
| ⚡ **Performance** | `performance` governor, Turbo/Boost enabled, high GPU target, `performance` ASPM, `max_performance` SATA ALPM, audio save off, `500 cs` writeback. |
| ⚖️ **Balanced** | Dynamic P-State `powersave` + `balance_performance` EPP (or `schedutil` fallback), 100% frequency cap, balanced GPU/ASPM/SATA defaults. |
| 🔋 **Save** | 75% CPU frequency cap, `balance_power` EPP, low-power GPU target, `min_power` SATA, USB autosuspend (excluding HID), audio & Wi-Fi save (`3000 cs`). |
| 🌙 **Ultra Save** | Aggressive laptop battery mode: **safely offlines half of CPU cores** (on 4+ thread CPUs, never touching `cpu0`), 45% CPU frequency cap, Turbo/Boost **off**, `power` EPP, `powersupersave` ASPM, Intel iGPU capped (~45%) / AMD DPM `low`, USB/Audio/Wi-Fi save, `6000 cs` writeback, NMI watchdog off. |
| 🛠️ **Custom Setup** | Collapsible 2-column control panel with Governor, EPP, Max/Min Freq Floor, Turbo, Cores Enabled, Undervolt (safe-bounded), CPU RAPL PL1 (W), Intel EPB (0–15), GPU Target, NVIDIA Power Limit (W), Battery Charge Limit, PCIe ASPM, SATA ALPM, Disk I/O Scheduler, USB/Audio/Wi-Fi Save, Writeback, VM Swappiness, NMI Watchdog, and **Saved Presets**. |

---

## 📥 Quick Installation

```bash
git clone https://github.com/MR-PR0G/PwrAxiom.git
cd PwrAxiom
chmod +x installer.sh
sudo ./installer.sh
```

Launch from your application menu (**Power Axiom**) or run:

```bash
pwraxiom
```

Optional ultra-lightweight background daemon:

```bash
systemctl --user enable --now pwraxiom-daemon.service
```

---

## ⚙️ Build From Source

### 1. Install Build Dependencies

| Distribution | Command |
| :--- | :--- |
| **Arch Linux** | `sudo pacman -S --needed base-devel rust cargo gtk4 glib2 libdrm dbus pciutils iw lm_sensors` |
| **Debian / Ubuntu** | `sudo apt install -y build-essential rustc cargo libgtk-4-dev libglib2.0-dev libdbus-1-dev libdrm-dev pciutils iw lm-sensors` |
| **Fedora / RHEL** | `sudo dnf groupinstall -y "Development Tools" && sudo dnf install -y rust cargo gtk4-devel glib2-devel dbus-devel libdrm-devel pciutils iw lm_sensors` |

### 2. Verify, Test & Build

```bash
cargo clippy -p power_axiom --no-deps -- -D warnings
cargo test -p power_axiom
cargo build -p power_axiom --release
```

### 3. Install Binary

```bash
sudo install -m 755 target/release/power_axiom /usr/local/bin/pwraxiom
```

---

## 📂 Project Structure

```text
pwraxiom/
├── Cargo.toml                 # Workspace configuration (v0.4.0)
├── installer.sh               # Cross-distro runtime installer & helper setup
├── packaging/
│   ├── pwraxiom-helper        # Allowlisted privileged helper (strict validation)
│   ├── com.pwraxiom.policy    # Polkit action policy
│   └── pwraxiom-daemon.service# systemd --user headless daemon unit
├── Demos/
│   └── dashboard.png          # Current UI screenshot
├── src/
│   ├── main.rs                # GTK4 entry point & headless --daemon mode
│   ├── config.rs              # XDG persistence (theme, mode, profile, custom, presets)
│   ├── backend/
│   │   ├── hardware.rs        # CPU/GPU/RAPL/EPB/battery/I/O capability probing
│   │   ├── executor.rs        # Privileged runner (root / pkexec / one-time sudo)
│   │   ├── profiles.rs        # Profile policy engine, clamping & preview
│   │   ├── snapshot.rs        # Baseline & previous-state snapshot/restore
│   │   ├── battery.rs         # Battery health, ETA & AC/DC detection
│   │   ├── watchdog.rs        # Runaway CPU process monitor + notifications
│   │   ├── memory.rs          # Two-stage Memory Boost engine
│   │   └── manager.rs         # Global backend state coordinator
│   └── ui/
│       ├── dashboard.rs       # Live /proc/stat monitoring, GPU cards & Memory Boost
│       ├── controls.rs        # 4-mode dock & preview/apply confirmation dialogs
│       ├── custom_setup.rs    # Collapsible 2-column Custom Setup & Saved Presets
│       ├── settings.rs        # Theme/mode picker, tool fixer, daemon & update checker
│       └── style.css          # Dark & Light GTK4 theme definitions
└── gatherer/                  # Hardware telemetry crate (Mission Center / nvtop)
```

---

## 📜 Credits & License

- Created by **[Mr.Prog](https://github.com/MR-PR0G)**
- Hardware metrics gathering in `gatherer/` is adapted from **[Mission Center](https://github.com/Slimbook-Team/mission-center)** under GPL.
- Distributed under the terms of the [LICENSE](LICENSE) file.
