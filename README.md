# ⚡ Power Axiom

**One compact control center for your entire Linux laptop or workstation.**

Stop juggling `cpupower`, `powerprofilesctl`, `nvidia-smi`, `powertop`, `iw`, and brittle scripts. **Power Axiom** puts CPU limits, Intel/AMD power caps, undervolting, GPU telemetry, battery thresholds, safe memory cleanup, and automatic per-app performance switching into one fast **Rust + GTK4** window — plus a headless `--daemon` (`Axiom Guardian`) and CLI.

![Version](https://img.shields.io/badge/Version-0.6.2-0a84ff.svg)
![Platform](https://img.shields.io/badge/Platform-Linux%20x86__64-lightgrey.svg)
![GTK](https://img.shields.io/badge/GUI-GTK4-green.svg)
![Rust](https://img.shields.io/badge/Language-Rust-orange.svg)
![License](https://img.shields.io/badge/License-MIT-blue.svg)

<p align="center">
  <img src="Demos/dashboard.png" alt="Power Axiom Dashboard" width="90%">
</p>

---

## ⚡ One-Line Install (No `git` Required)

```bash
curl -fsSL https://raw.githubusercontent.com/MR-PR0G/PwrAxiom/main/install.sh | sudo bash
```

Downloads the latest GitHub release archive, verifies its **SHA-256** checksum, installs runtime dependencies for your distro (Debian/Ubuntu, Arch, Fedora, openSUSE), configures the allowlisted Polkit helper, udev RAPL rules, MSR access, and boot/suspend reapply hooks.

**Uninstall cleanly anytime:**

```bash
curl -fsSL https://raw.githubusercontent.com/MR-PR0G/PwrAxiom/main/install.sh | sudo bash -s -- --uninstall
```

*(Supports interactive checklist, `--yes` to keep user config, `--all` to remove everything, and `--dry-run`.)*

---

## 🔥 Why Install Power Axiom?

- **Real Hardware Control, Not Placeholders** — detects `intel_pstate`, `amd-pstate-epp`, `acpi-cpufreq`, Intel iGPU, NVIDIA (`nvidia-smi`/NVML), AMD DPM, RAPL PL1/PL2, battery charge limits (`charge_control_end_threshold` & Lenovo `conservation_mode`), and reads back every applied value (`pwraxiom --verify`).
- **Safe by Default** — saves a baseline snapshot before your first tweak with one-click restore (including CPU online state, USB power, per-disk I/O schedulers, RAPL and more); bounds undervolting to `-70..0 mV` with BIOS/Plundervolt lock detection; never parks `cpu0`; detects competing daemons (`power-profiles-daemon`, `tlp`, `tuned`, `tuned-ppd`, `auto-cpufreq`, `system76-power`, `cpupower`, `laptop-mode`, `nvidia-powerd`, `thermald`) and blocks partial applies with a one-click **Stop & Apply** action instead of fighting them silently.
- **Zero-Freeze Memory Optimizer** — runs clean cache reclaim at idle priority (`ionice -c3 nice -n 19`) with dirty-write guards and strict timeouts. Never calls global `sync`, `swapoff -a`, or `compact_memory` (which can stall FUSE/network/Btrfs desktops); Deep Clean refuses Btrfs/FUSE/network/overlay/ZFS mounts and high memory pressure with a clear safety message.
- **Ultra-Light `Axiom Guardian` Daemon** — headless background service for automatic AC/Battery switching, low-battery saver, per-app performance boost, thermal/resource alerts (with day-grouped history and safe Stop/Force Kill), and zero GTK4 overhead.
- **Modern Bento / Material 3 UI** — deep dark & frosted light themes, 1 Hz live telemetry with smooth analog interpolation, 5-button 3D dock (`Ultra Save | Save | Balanced | Performance | Custom`), 3 equal zero-scroll `Custom Setup` tabs, inline 2-column Settings, a fast system tray with Quick Profile menu (all 5 profiles including Custom), close-to-tray behavior, single-instance restore, and full `Presets` support (*Silent Coding*, *Gaming*, *Long Travel*).

---

## 🚀 Power Profiles

| Profile | Purpose |
| :--- | :--- |
| **Ultra Save** | Maximum laptop battery life: safely parks half of CPU cores (never `cpu0`), caps CPU at 45%, disables Turbo, throttles iGPU / AMD DPM, enables ASPM/SATA/USB/Wi-Fi/audio saving. |
| **Save** | Everyday unplugged mode: 75% CPU cap, Turbo **off**, `balance_power` EPP, low-power GPU target, bus saving. |
| **Balanced** | Dynamic hardware defaults (`balance_performance` EPP / `schedutil`), 100% frequency cap, balanced GPU/I/O. |
| **Performance** | `performance` governor, Turbo **on**, high GPU clock/power target, low-latency ASPM/SATA/writeback. |
| **Custom** | **27 hardware-aware controls** across 3 equal `3×3` tabs (`CPU & Limits`, `GPU & Power`, `Kernel & I/O`) with saved presets, live readback verification, and one-click reset. |

---

## 💻 CLI & Background Daemon

```bash
pwraxiom                         # Launch GTK4 GUI
pwraxiom --status                # Show driver, governor, EPP, power limits, MSR/ASPM & battery
pwraxiom --profile performance   # Apply headlessly (ultrasave | save | balanced | performance | custom)
pwraxiom --verify                # Verify applied hardware settings via readback
pwraxiom --reapply               # Reapply saved profile (boot & suspend/resume hook)
pwraxiom --msr-probe             # Check Intel MSR 0x150 undervolt lock state (root)
pwraxiom --daemon                # Start Axiom Guardian headless daemon
```

Enable **Axiom Guardian** at login:

```bash
systemctl --user enable --now pwraxiom-daemon.service
```

---

## ✨ What's New in v0.6.2

- **Tray icon that always renders** — the StatusNotifierItem now embeds a crisp 128×128 ARGB32 icon directly (and the installer ships a matching 256px hicolor icon), so lightweight tray hosts such as Noctalia show it immediately instead of depending on a system icon-theme path.
- **Close to tray** — closing the window hides it to the tray instead of quitting. Left-click toggles the window, right-click opens **Show / Hide**, **Quick Profile** (all 5 profiles including **Custom Setup**), **Settings**, and **Quit Power Axiom**. If no tray host is available, closing still exits normally.
- **Fast, robust tray registration** — watcher registration is checked with a reply, retries every second, and re-registers immediately when the StatusNotifierWatcher appears or restarts. Tray availability is tracked so the window only hides when a working tray is present.
- **Single-instance restore & Wayland focus** — launching Power Axiom again while it is hidden restores the existing window instead of crashing; `ProvideXdgActivationToken` is implemented so tray clicks and menu actions can focus the window on Wayland/Niri.
- **New application icon** — refreshed 1024px app icon, 256px hicolor install icon, embedded tray artwork, and `StartupWMClass` desktop matching.
- **Previous v0.6.1 highlights** — Stop & Apply for conflicting services, transactional profile applies, safer baseline/memory cleanup, hardened helper execution, and tray Custom profile support.

---

## 🪟 Floating Window Tip (Wayland / Niri)

Wayland compositors control initial window placement. Add this to `~/.config/niri/config.kdl` to open Power Axiom centered slightly above the middle:

```kdl
window-rule {
    match app-id="com.pwraxiom.monitor"
    open-floating true
    default-floating-position x=0 y=120 relative-to="top"
}
```

---

## 🛠️ Build From Source

| Distribution | Dependencies |
| :--- | :--- |
| **Arch Linux** | `sudo pacman -S --needed base-devel rust cargo gtk4 glib2 libdrm dbus pciutils iw lm_sensors` |
| **Debian / Ubuntu** | `sudo apt install -y build-essential rustc cargo libgtk-4-dev libglib2.0-dev libdbus-1-dev libdrm-dev pciutils iw lm-sensors` |
| **Fedora / RHEL** | `sudo dnf groupinstall -y "Development Tools" && sudo dnf install -y rust cargo gtk4-devel glib2-devel dbus-devel libdrm-devel pciutils iw lm_sensors` |

```bash
git clone https://github.com/MR-PR0G/PwrAxiom.git
cd PwrAxiom
cargo build -p power_axiom --release
sudo ./installer.sh
```

---

## 📜 Credits & License

- Built by **[Mr.Prog](https://github.com/MR-PR0G)**
- Hardware metrics in `gatherer/` adapted from **[Mission Center](https://github.com/Slimbook-Team/mission-center)** under GPL.
- License: [LICENSE](LICENSE)
