# ⚡ Power Axiom

**Stop juggling five different terminal tools just to control your Linux laptop or workstation.**

**Power Axiom** unifies CPU frequency & core parking, Intel/AMD power limits, NVIDIA wattage caps, GPU telemetry, battery thresholds, memory reclaim, and automatic per-app performance switching into one sleek, fast, **Rust + GTK4** control center.

![Version](https://img.shields.io/badge/Version-0.6.0-0a84ff.svg)
![Platform](https://img.shields.io/badge/Platform-Linux-lightgrey.svg)
![GTK](https://img.shields.io/badge/GUI-GTK4-green.svg)
![Rust](https://img.shields.io/badge/Language-Rust-orange.svg)
![License](https://img.shields.io/badge/License-GPL--3.0-blue.svg)

<p align="center">
  <img src="Demos/dashboard.png" alt="Power Axiom Dashboard" width="90%" style="border-radius: 14px;">
</p>

---

## ✨ What's New

### v0.6.0

- **🎨 Compact Floating Bento / Material 3 UI Redesign** — unified dark graphite & frosted light themes, Apple System Blue (`#0a84ff`) default accent, slimmer iconless wordmark header with subtle `Powered by Mr.Prog` link, chunky rounded vertical pill CPU core bars (`6×2`), feathered edge-to-edge system power sparkline, horizontal slim GPU bars showing live `PWR · VRAM · TEMP`, and a live Memory card with `Cache · Swap` breakdown + mini progress bar.
- **🎛️ Unified 5-Button Dock & Equal 3-Tab `Custom Setup`** — `Ultra Save | Save | Balanced | Performance | Custom` sit in a single tactile 3D segmented dock. Opening `Custom` slides down a zero-scroll panel with **3 identical `3×3` tabs** (`CPU & Limits`, `GPU & Power`, `Kernel & I/O` — 27 hardware-aware controls) plus a compact header bar with Presets dropdown, Save/Delete, Reset, Apply, and Collapse. Fixed window width and removed dynamic `.compact-height` layout jumps so monitoring never shifts.
- **⚙️ Inline 2-Column Settings Panel** — clicking the minimal borderless gear icon smoothly crossfades the monitoring card into an inline 3-tab panel (`Appearance`, `Guardian`, `Diagnostics`) with a slight animated expansion, balanced 2-column layout, and an integrated round close (`×`) button.
- **⚡ Lighter Polling & Silky Analog Interpolation** — hardware sensor polling now runs at `1 Hz` when active (`2.5 Hz` idle backoff at `2500ms`) with smooth exponential lerp animation that skips redundant redraws when steady.
- **🧹 FUSE/Btrfs-Safe Memory Optimizer** — completely removed global `sync`, `swapoff -a`, `compact_memory=1`, and combined `drop_caches=3` (which could hang in uninterruptible kernel `D`-state on systems with FUSE/network/Btrfs mounts). Now checks `Dirty + Writeback` pending MB, counts FUSE/remote mounts, exposes PSI memory pressure, and runs **Stage 1 (`drop_caches=1`)** and **Stage 2 (`drop_caches=2`)** separately under `ionice -c3 nice -n 19` with strict timeouts.
- **🛡️ Broader Daemon Conflict Detection & Unified Popups** — detects `power-profiles-daemon`, `tuned`, `tlp`, `auto-cpufreq`, and `system76-power` and surfaces clear warnings when a competing daemon may override manual tuning. All modal dialogs (Profile Confirm, Sudo, Progress, Info, Verify, Memory Boost, Errors, Usage History) now share compact dimensions and full `light-theme` support.
- **📦 Smarter Cross-Distro `installer.sh`** — runs `apt-get update` before probing package names and detects `libglib2.0-0t64`, `pkexec`, `polkitd`, and legacy `policykit-1` independently for Debian 12/13, Ubuntu, Arch, Fedora, and openSUSE.

### v0.5.2

- **⚡ One-line install without git** — `curl -fsSL https://raw.githubusercontent.com/MR-PR0G/PwrAxiom/main/install.sh | sudo bash` resolves the latest GitHub release, downloads the archive, verifies its SHA-256 checksum, extracts it and runs the installer. Only `curl` or `wget` is needed — no `git`, no manual clone.
- **🧹 Clean interactive uninstaller** — `sudo ./installer.sh --uninstall` opens a checklist so you can choose exactly what to remove: application files, services & suspend hooks, system state, user config/history and logs. Also supports `--yes` (keep user config), `--all` (remove everything including `~/.config/pwraxiom`) and `--dry-run` (preview only). The one-line bootstrap forwards `--uninstall` too:
  ```bash
  curl -fsSL https://raw.githubusercontent.com/MR-PR0G/PwrAxiom/main/install.sh | sudo bash -s -- --uninstall
  ```
- **🧽 Thorough cleanup** — uninstaller stops running processes and services, removes the binary, helper, Polkit policy, udev/MSR configs, icon, desktop entry, systemd/elogind/OpenRC hooks, `/var/lib/pwraxiom`, reapply log and optionally `~/.config/pwraxiom`; refreshes udev/desktop/icon caches. Dependency packages are left untouched to avoid breaking other apps.

### v0.5.1

- **🛡️ Axiom Guardian** — the background daemon has a sharper identity and a smarter job: AC/Battery switching, per-app boost, CPU/RAM/GPU watchdog and thermal care in one lightweight headless service.
- **📈 Recent High-Usage Apps** — Settings now shows a day-grouped history of CPU/RAM/GPU alerts and periodic top-3 snapshots (7 days, up to 200 entries, deduplicated, stored atomically). Every live entry has **Stop** (SIGTERM) and **Force Kill** (SIGKILL) buttons that verify the PID still belongs to the recorded app before sending a signal.
- **🔋 Save profile fixed** — **Save** now disables Turbo/Boost in both apply and verify paths, with the profile preview, description and README in sync.
- **💾 Built-in presets always ready** — *Silent Coding*, *Gaming* and *Long Travel* are merged into existing `presets.json` without touching user presets; selecting a preset shows a concise effect summary tooltip (frequency cap, Turbo, governor, EPP, GPU, PL1/PL2, undervolt, battery limit and more).
- **🎨 Refined graphite dark theme** — darker, neutral surfaces (`#020304` window, `#06070a` panels, `#090a0e` cards), matching dark dropdowns and accent-aware badges; light theme remains intact.
- **⚠️ Safer power management** — Settings warns when `power-profiles-daemon`, TLP or tuned is active and may overwrite manual tweaks; reapply state is persisted only after a fully successful apply, with partial failures kept separately.

---

## 🔥 Why Power Axiom?

Instead of manually combining `cpupower`, `powerprofilesctl`, `nvidia-smi`, `powertop`, `iw`, and fragile shell scripts, Power Axiom gives you **one cohesive, hardware-aware interface + headless CLI/daemon**:

- **🧠 Smart Hardware-Aware Profiles:** Detects your exact scaling driver (`intel_pstate`, `amd-pstate-epp`, `acpi-cpufreq`), GPU vendor, RAPL PL1 bounds, NVIDIA limits, EPP policies, and active daemons (`power-profiles-daemon`).
- **⚡ Never Freezes, Live Step-by-Step Progress:** Privileged commands run asynchronously outside the UI lock with strict timeouts (`pkexec` / `sudo`) and stream live progress (`3/12 • CPU governor → powersave`).
- **💾 Saved Custom Presets / Scenes:** Ships with 3 built-in presets (*Silent Coding*, *Gaming*, *Long Travel*) that are merged into existing `~/.config/pwraxiom/presets.json` without touching user presets. Save, load, modify (auto-resets to Custom when edited), and delete unlimited scenes; selecting a preset shows a concise effect summary tooltip (frequency cap, Turbo, EPP, GPU, PL1/PL2).
- **🤖 Smart Automation (AC/Battery & Per-App Boost):** Automatically switch profiles on AC vs Battery, drop to `power-saver` below your chosen battery threshold (`10%–80%`), and boost to `performance` while specific apps/games run (`steam`, `blender`, `obs`, etc.).
- **📊 Real-Time Analog Telemetry + Meaningful Power Chart:** Exact `/proc/stat` per-core usage (zero EMA readout lag), smooth white → amber → red thermal gradients, horizontal GPU scrolling for multi-GPU rigs, and a dynamic 60-sample power chart using PSYS, RAPL package energy, or battery discharge while unplugged (charging power is never mistaken for system draw; when no sensor is readable the chart shows a clearly labelled CPU-load estimate). The top dashboard uses a responsive three-section layout that expands cards to fill the available width and adapts cleanly to one, two, or more GPUs without dead middle gaps. The installer adds a generic Intel/AMD powercap udev rule so RAPL `energy_uj` is readable for real CPU power readings.
- **🧹 Two-Stage Memory Boost:** Non-destructive **Safe Clean** (page/slab cache reclaim without closing apps) + optional **Deep Clean (Stage 2)** with live freed `%` badge.
- **🛡️ Allowlisted Polkit Helper, Verification & Baseline Restore:** Ships `/usr/local/bin/pwraxiom-helper` + Polkit policy with strict validation, automatic baseline snapshot before your first tweak, one-click restore in Settings, and real post-apply readback verification (`pwraxiom --verify`) for governors, EPP, frequency caps, turbo, online cores, MSR undervolt offsets, HWP dynamic boost, Intel energy efficiency, Intel iGPU min/max frequency, NVIDIA runtime PM and power limits (including detailed `nvidia-smi -q` fallback), AMD DPM, RAPL PL1/PL2, ASPM, SATA ALPM, audio, USB, Wi-Fi, writeback, swappiness, NMI watchdog, battery limit, EPB, and I/O scheduler. Firmware/kernel ASPM write rejections (EIO/EINVAL/EACCES) are classified as unsupported, skipped and cached instead of surfacing as errors; SATA ALPM verification accepts a policy when any AHCI host applies it and reports `N/M hosts`. Disabled controls show the reason in their value badge (e.g. `BIOS locked`, `Firmware N/A`) plus a detailed tooltip. The installer persists `msr` in `/etc/modules-load.d` and `options msr allow_writes=on` in `/etc/modprobe.d`, and enables it at runtime, so genuine MSR 0x150 undervolting and BIOS/Plundervolt lock detection work reliably.
- **🔄 Suspend/Resume & Boot Reapply:** The installer adds a systemd/elogind `system-sleep` hook plus a boot `pwraxiom-reapply.service` (and OpenRC `local.d` fallback) that run `pwraxiom --reapply` using a system-wide copy of the last applied profile/custom settings. The boot unit reloads `msr` and re-enables `allow_writes=on` before reapplying undervolt offsets.
- **📈 Recent High-Usage Apps:** **Axiom Guardian** (the background daemon) records Guardian CPU/RAM/GPU alerts and periodic top-3 process snapshots (7-day retention, 200-entry cap, deduplicated, atomic JSON storage in `~/.config/pwraxiom/usage_history.json`). Settings → **Recent High-Usage Apps** groups entries by local day (Today / Yesterday / date) with app, PID, category, detail, and time; **Stop** sends SIGTERM and **Force Kill** sends SIGKILL only after verifying the PID is alive and its `/proc/<pid>/comm` still matches. Includes **Clear History**.
- **🩺 Axiom Guardian + Thermal Guardian & Battery Care:** Optional D-Bus desktop notifications (toggle + configurable CPU/RAM/GPU/temperature thresholds in **Settings → Notifications**) when an app hogs resources or CPU/GPU temperature stays too high (with hysteresis); process alerts report single-core % and total CPU % clearly and include **Kill Process**, **Ignore**, and **Mute 1h** actions. Per-app boost restores the previous profile when the app exits. Battery charge-limit support covers both standard `charge_control_end_threshold` and Lenovo IdeaPad `conservation_mode` laptops. Settings warns when `power-profiles-daemon` (or another system power daemon) is active because it can overwrite manual CPU/Turbo/EPP changes; Power Axiom re-verifies settings after apply.
- **🧯 Recent Errors:** Settings → **Recent Errors** is a compact single row (alert icon + one-line summary/count + **View** button); click it or **View** to open a smooth fade-in popup with per-entry **Copy**, **Copy All**, **Clear All**, and selectable messages.
- **🔔 System Tray + Quick Controls:** StatusNotifierItem tray icon with DBusMenu: show/hide window, quick profile selection, Settings, and Quit.
- **🎨 Refined Neutral Theme:** Dark mode uses a modern minimal graphite palette (`#020304` window, `#06070a` panels, `#090a0e` cards) with accent-aware highlights; light theme remains available.
- **✨ Light Splash & Low-Power Idle:** Brief animated splash screen on launch, and background polling/redraws back off automatically while the window is inactive, hidden, or minimized.
- **💻 Full Headless CLI & `--daemon` Mode:** Control Power Axiom from Wayland/Niri/Hyprland keybinds or scripts with zero GTK overhead.

---

## 💻 CLI & Automation

```bash
pwraxiom                         # Launch GTK4 GUI
pwraxiom --status                # Live CPU driver, governor, EPP, HWP/efficiency, power limits, ASPM/MSR & battery
pwraxiom --profile performance   # Apply profile headlessly (ultrasave | save | balanced | performance | custom)
pwraxiom --verify                # Read back and verify the saved profile settings
pwraxiom --reapply               # Reapply saved profile (used by boot/suspend hooks)
pwraxiom --msr-probe             # Probe Intel MSR 0x150 undervolting (root; detects BIOS lock)
pwraxiom --msr-undervolt -50     # Apply Intel MSR undervolt (-70..0 mV, step 5 mV; root)
pwraxiom --daemon                # Axiom Guardian: ultra-lightweight background monitor (no GTK4)
pwraxiom --help                  # Show usage
```

Enable **Axiom Guardian** (the optional `systemd --user` background daemon):

```bash
systemctl --user enable --now pwraxiom-daemon.service
```

Configure **Battery Threshold** and **Per-App Boost** rules inside **Settings → Automation**.

---

## 🚀 Power Profiles

| Profile | What It Does |
| :--- | :--- |
| ⚡ **Performance** | `performance` governor, Turbo/Boost on, high GPU target, `performance` ASPM, `max_performance` SATA ALPM, audio save off, `500 cs` writeback. |
| ⚖️ **Balanced** | Dynamic P-State `powersave` + `balance_performance` EPP (or `schedutil` fallback), 100% frequency cap, balanced GPU/ASPM/SATA defaults. |
| 🔋 **Save** | 75% CPU frequency cap, Turbo/Boost **off**, `balance_power` EPP, low-power GPU target, `min_power` SATA, USB autosuspend (no HID), audio & Wi-Fi save (`3000 cs`). |
| 🌙 **Ultra Save** | Aggressive laptop battery mode: **safely offlines half of CPU cores** (on 4+ thread CPUs, never touching `cpu0`), 45% CPU frequency cap, Turbo/Boost **off**, `power` EPP, `powersupersave` ASPM, Intel iGPU capped (~45%) / AMD DPM `low`, USB/Audio/Wi-Fi save, `6000 cs` writeback, NMI watchdog off. |
| 🛠️ **Custom Setup** | Compact 5-button dock toggle revealing **3 equal `3×3` tabs** with zero scrollbars (**CPU & Limits**, **GPU & Power**, **Kernel & I/O** — 27 hardware-aware controls) plus a compact header bar (**Presets**, **Save/Delete**, **Reset**, **Apply**, **Collapse**). Every choice/slider is oriented left = lowest power/save, middle = balanced/default, right = highest performance. Includes **HWP Dynamic Boost**, **Intel Energy Efficiency**, RAPL PL1/PL2 limits, Intel MSR undervolting (`-70..0 mV` in `5 mV` steps with readback verification and BIOS/Plundervolt lock detection), Intel iGPU min/max clocks, NVIDIA runtime autosuspend & wattage cap, battery charge limit, PCIe ASPM, SATA ALPM, I/O scheduler, writeback, swappiness, NMI, USB, audio, and Wi-Fi toggles. |

---

## 📥 Quick Installation

### ⚡ One-line install (no git required)

```bash
curl -fsSL https://raw.githubusercontent.com/MR-PR0G/PwrAxiom/main/install.sh | sudo bash
```

The bootstrap script downloads the latest GitHub release archive, verifies its SHA-256 checksum, extracts it and runs `installer.sh`. It only needs `curl` or `wget` — `git` is not required.

### 📦 From source (git)

```bash
git clone https://github.com/MR-PR0G/PwrAxiom.git
cd PwrAxiom
chmod +x installer.sh
sudo ./installer.sh
```

### 🧹 Uninstall

```bash
sudo ./installer.sh --uninstall          # interactive checklist: choose exactly what to remove
sudo ./installer.sh --uninstall --yes    # remove system files, services, state & logs; keep user config
sudo ./installer.sh --uninstall --all    # remove everything, including ~/.config/pwraxiom
./installer.sh --uninstall --dry-run     # preview actions without changing anything
```

You can also uninstall from the one-line bootstrap without cloning:

```bash
curl -fsSL https://raw.githubusercontent.com/MR-PR0G/PwrAxiom/main/install.sh | sudo bash -s -- --uninstall
```

The uninstaller stops running processes and services, removes the binary, helper, Polkit policy, udev/MSR configs, icon, desktop entry, systemd/elogind/OpenRC hooks, `/var/lib/pwraxiom`, the reapply log, and optionally `~/.config/pwraxiom` (settings, presets, baseline, errors and usage history). It refreshes udev/desktop/icon caches. System packages installed as dependencies are left untouched, and already-applied CPU/GPU settings can be reverted from Settings baseline restore before uninstalling.

---

## ⚙️ Build From Source

| Distribution | Build Dependencies |
| :--- | :--- |
| **Arch Linux** | `sudo pacman -S --needed base-devel rust cargo gtk4 glib2 libdrm dbus pciutils iw lm_sensors` |
| **Debian / Ubuntu** | `sudo apt install -y build-essential rustc cargo libgtk-4-dev libglib2.0-dev libdbus-1-dev libdrm-dev pciutils iw lm-sensors` |
| **Fedora / RHEL** | `sudo dnf groupinstall -y "Development Tools" && sudo dnf install -y rust cargo gtk4-devel glib2-devel dbus-devel libdrm-devel pciutils iw lm_sensors` |

```bash
cargo clippy -p power_axiom --no-deps -- -D warnings
cargo test -p power_axiom
cargo build -p power_axiom --release
sudo install -m 755 target/release/power_axiom /usr/local/bin/pwraxiom
```

---

## 📜 Credits & License

- Created by **[Mr.Prog](https://github.com/MR-PR0G)**
- Hardware metrics gathering in `gatherer/` is adapted from **[Mission Center](https://github.com/Slimbook-Team/mission-center)** under GPL.
- Distributed under the terms of the [LICENSE](LICENSE) file.
