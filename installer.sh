#!/usr/bin/env bash

set -euo pipefail

RED='\033[0;31m'
GREEN='\033[0;32m'
YELLOW='\033[0;33m'
BLUE='\033[0;34m'
NC='\033[0m'
BOLD='\033[1m'

echo -e "${BLUE}${BOLD}=========================================${NC}"
echo -e "${BLUE}${BOLD}       Power Axiom Installer v0.5.1      ${NC}"
echo -e "${BLUE}${BOLD}=========================================${NC}"

if [ "$EUID" -ne 0 ]; then
    echo -e "${RED}Error: Please run the installer as root (sudo ./installer.sh).${NC}"
    exit 1
fi

BINARY_SRC="./power_axiom"
if [ ! -f "$BINARY_SRC" ]; then
    BINARY_SRC="./target/release/power_axiom"
fi

if [ ! -f "$BINARY_SRC" ]; then
    echo -e "${RED}Error: Release binary not found at ./power_axiom or ./target/release/power_axiom${NC}"
    exit 1
fi

echo -e "${BLUE}Terminating any running instances...${NC}"
pkill -9 -x "pwraxiom|power_axiom|pwraxiom-core" 2>/dev/null || true

echo -e "${BLUE}Detecting Linux distribution...${NC}"
if [ -f /etc/os-release ]; then
    # shellcheck source=/dev/null
    . /etc/os-release
    OS_ID="${ID:-unknown}"
    OS_LIKE="${ID_LIKE:-}"
else
    echo -e "${RED}Error: Could not detect OS version.${NC}"
    exit 1
fi

install_deps() {
    local pkgs_arch=("gtk4" "glib2" "libdrm" "mesa" "cairo" "pango" "graphene" "dbus" "pciutils" "polkit" "curl" "iw" "lm_sensors" "cpupower")
    local pkgs_debian=("libgtk-4-1" "libglib2.0-0t64" "libdrm2" "libvulkan1" "pciutils" "pkexec" "polkitd" "curl" "iw" "lm-sensors")
    local pkgs_fedora=("gtk4" "glib2" "libdrm" "vulkan-loader" "pciutils" "polkit" "curl" "iw" "lm_sensors" "kernel-tools")
    local pkgs_suse=("libgtk-4-1" "libglib-2_0-0" "libdrm2" "libvulkan1" "pciutils" "polkit" "curl" "iw" "sensors" "cpupower")

    case "$OS_ID" in
        arch|manjaro|endeavouros|cachyos)
            echo -e "${GREEN}Detected Arch-based system.${NC}"
            pacman -S --needed --noconfirm "${pkgs_arch[@]}"
            ;;
        ubuntu|debian|pop|linuxmint|zorin)
            echo -e "${GREEN}Detected Debian/Ubuntu-based system.${NC}"
            apt-get update
            if apt-cache show libglib2.0-0t64 &>/dev/null && apt-cache show pkexec &>/dev/null; then
                apt-get install -y "${pkgs_debian[@]}"
            else
                apt-get install -y libgtk-4-1 libglib2.0-0 libdrm2 libvulkan1 pciutils policykit-1 curl iw lm-sensors
            fi
            apt-get install -y linux-cpupower || true
            ;;
        fedora|rhel|centos|rocky|almalinux)
            echo -e "${GREEN}Detected Fedora/RHEL-based system.${NC}"
            dnf install -y "${pkgs_fedora[@]}"
            ;;
        opensuse*|sles)
            echo -e "${GREEN}Detected openSUSE-based system.${NC}"
            zypper --non-interactive install "${pkgs_suse[@]}"
            ;;
        *)
            if [[ "$OS_LIKE" == *"arch"* ]]; then
                pacman -S --needed --noconfirm "${pkgs_arch[@]}"
            elif [[ "$OS_LIKE" == *"debian"* || "$OS_LIKE" == *"ubuntu"* ]]; then
                apt-get update
                if apt-cache show libglib2.0-0t64 &>/dev/null && apt-cache show pkexec &>/dev/null; then
                    apt-get install -y "${pkgs_debian[@]}"
                else
                    apt-get install -y libgtk-4-1 libglib2.0-0 libdrm2 libvulkan1 pciutils policykit-1 curl iw lm-sensors
                fi
                apt-get install -y linux-cpupower || true
            elif [[ "$OS_LIKE" == *"fedora"* || "$OS_LIKE" == *"rhel"* ]]; then
                dnf install -y "${pkgs_fedora[@]}"
            elif [[ "$OS_LIKE" == *"suse"* ]]; then
                zypper --non-interactive install "${pkgs_suse[@]}"
            else
                echo -e "${YELLOW}Warning: Unsupported distribution (${OS_ID}). Ensure GTK4 runtime, polkit (pkexec), curl, iw, lm-sensors, and cpupower are installed.${NC}"
            fi
            ;;
    esac
}

echo -e "${BLUE}Installing core runtime dependencies...${NC}"
install_deps

echo -e ""
echo -e "${YELLOW}${BOLD}Optional GPU Monitoring Dependency${NC}"
read -r -p "Do you want to install NVIDIA driver utilities for GPU monitoring? (y/N): " REPLY || REPLY="n"
echo ""
if [[ "$REPLY" =~ ^[Yy]$ ]]; then
    echo -e "${BLUE}Installing NVIDIA components...${NC}"
    case "$OS_ID" in
        arch|manjaro|endeavouros|cachyos)
            if command -v nvidia-smi &> /dev/null || pacman -Qq nvidia-utils &> /dev/null || pacman -Qq nvidia-open &> /dev/null; then
                echo -e "${GREEN}NVIDIA driver utilities are already installed.${NC}"
            else
                pacman -S --needed --noconfirm nvidia-utils || echo -e "${YELLOW}Warning: Could not install nvidia-utils. Skipping...${NC}"
            fi
            ;;
        ubuntu|debian|pop|linuxmint|zorin)
            apt-get install -y nvidia-utils-550 || apt-get install -y nvidia-utils-535 || apt-get install -y nvidia-smi || true
            ;;
        fedora|rhel|centos|rocky|almalinux)
            dnf install -y xorg-x11-drv-nvidia-cuda-libs || true
            ;;
        *)
            echo -e "${YELLOW}Please install NVIDIA utilities manually for your distribution if needed.${NC}"
            ;;
    esac
else
    echo -e "${YELLOW}Skipped NVIDIA component installation.${NC}"
fi

echo -e "${BLUE}Configuring read-only sensor udev rules...${NC}"
# Note: cpufreq write permissions are intentionally NOT relaxed globally.
# Profile changes run with explicit Polkit (pkexec) authorization.
cat << 'EOF' > /etc/udev/rules.d/99-pwraxiom.rules
SUBSYSTEM=="hwmon", ACTION=="add", RUN+="/bin/chmod -R a+r /sys/class/hwmon"
# Make RAPL energy counters readable for all users on Intel/AMD powercap layouts
# (both /sys/class/powercap/intel-rapl:N and nested intel-rapl/intel-rapl:N).
SUBSYSTEM=="powercap", ACTION=="add|change", RUN+="/bin/sh -c 'chmod a+r /sys$devpath/energy_uj 2>/dev/null; for f in /sys$devpath/intel-rapl:*/energy_uj; do chmod a+r $f 2>/dev/null || true; done; true'"
EOF

udevadm control --reload-rules || true
udevadm trigger --subsystem-match=hwmon || true
udevadm trigger --subsystem-match=powercap || true
udevadm trigger --subsystem-match=powercap --action=change || true

# Load the Intel MSR module on boot and allow MSR 0x150 OC-mailbox writes so
# Custom Setup undervolting survives reboots and suspend/resume.
if [ -e /dev/cpu/0/msr ] || [ -d /sys/module/msr ]; then
    mkdir -p /etc/modules-load.d /etc/modprobe.d
    echo "msr" > /etc/modules-load.d/pwraxiom-msr.conf
    echo "options msr allow_writes=on" > /etc/modprobe.d/pwraxiom-msr.conf
    modprobe msr 2>/dev/null || true
    if [ -w /sys/module/msr/parameters/allow_writes ]; then
        echo on > /sys/module/msr/parameters/allow_writes 2>/dev/null || true
    fi
fi

echo -e "${BLUE}Copying executable to /usr/local/bin/pwraxiom...${NC}"
rm -f /usr/local/bin/pwraxiom-core /usr/local/bin/pwraxiom
cp "$BINARY_SRC" /usr/local/bin/pwraxiom
chmod 755 /usr/local/bin/pwraxiom

echo -e "${BLUE}Installing privileged helper, Polkit policy, and user daemon unit...${NC}"
if [ -f "./packaging/pwraxiom-helper" ]; then
    install -m 755 "./packaging/pwraxiom-helper" /usr/local/bin/pwraxiom-helper
else
    echo -e "${YELLOW}Warning: ./packaging/pwraxiom-helper not found. Skipping helper install.${NC}"
fi

if [ -f "./packaging/com.pwraxiom.policy" ]; then
    mkdir -p /usr/share/polkit-1/actions
    install -m 644 "./packaging/com.pwraxiom.policy" /usr/share/polkit-1/actions/com.pwraxiom.policy
else
    echo -e "${YELLOW}Warning: ./packaging/com.pwraxiom.policy not found. Skipping Polkit policy install.${NC}"
fi

if [ -f "./packaging/pwraxiom-daemon.service" ]; then
    mkdir -p /usr/lib/systemd/user
    install -m 644 "./packaging/pwraxiom-daemon.service" /usr/lib/systemd/user/pwraxiom-daemon.service
    if [ -n "${SUDO_USER:-}" ] && command -v systemctl &> /dev/null; then
        su - "$SUDO_USER" -c "systemctl --user daemon-reload" 2>/dev/null || true
    fi
else
    echo -e "${YELLOW}Warning: ./packaging/pwraxiom-daemon.service not found. Skipping daemon unit install.${NC}"
fi

echo -e "${BLUE}Installing suspend/resume + boot profile reapply hooks...${NC}"
if [ -f "./packaging/pwraxiom-reapply.service" ] && [ -d /usr/lib/systemd ] && [ -d /run/systemd/system ]; then
    install -m 644 "./packaging/pwraxiom-reapply.service" /usr/lib/systemd/system/pwraxiom-reapply.service
    systemctl daemon-reload 2>/dev/null || true
    systemctl enable pwraxiom-reapply.service 2>/dev/null || true
elif [ -f "./packaging/pwraxiom-reapply.service" ] && [ -d /usr/lib/systemd ]; then
    install -m 644 "./packaging/pwraxiom-reapply.service" /usr/lib/systemd/system/pwraxiom-reapply.service
fi

if [ -f "./packaging/99-pwraxiom-sleep" ]; then
    if [ -d /usr/lib/systemd ]; then
        mkdir -p /usr/lib/systemd/system-sleep
        install -m 755 "./packaging/99-pwraxiom-sleep" /usr/lib/systemd/system-sleep/99-pwraxiom
    elif [ -d /lib/systemd ]; then
        mkdir -p /lib/systemd/system-sleep
        install -m 755 "./packaging/99-pwraxiom-sleep" /lib/systemd/system-sleep/99-pwraxiom
    fi
    if [ -d /etc/elogind ] || [ -d /lib/elogind ] || [ -d /usr/lib/elogind ]; then
        mkdir -p /etc/elogind/system-sleep
        install -m 755 "./packaging/99-pwraxiom-sleep" /etc/elogind/system-sleep/99-pwraxiom
    fi
fi

if [ -d /etc/local.d ] && command -v rc-update &> /dev/null; then
    cat << 'EOF' > /etc/local.d/pwraxiom-reapply.start
#!/bin/sh
if [ -x /usr/local/bin/pwraxiom ]; then
    /usr/local/bin/pwraxiom --reapply >>/var/log/pwraxiom-reapply.log 2>&1 || true
fi
EOF
    chmod 755 /etc/local.d/pwraxiom-reapply.start
    rc-update add local default 2>/dev/null || true
fi

ICON_SRC="./pwraxiomicon.png"
ICON_DEST="/usr/share/icons/hicolor/256x256/apps/pwraxiom.png"
if [ -f "$ICON_SRC" ]; then
    echo -e "${BLUE}Installing application icon...${NC}"
    mkdir -p /usr/share/icons/hicolor/256x256/apps/
    cp "$ICON_SRC" "$ICON_DEST"
    if command -v gtk-update-icon-cache &> /dev/null; then
        gtk-update-icon-cache -f -t /usr/share/icons/hicolor 2>/dev/null || true
    fi
else
    echo -e "${YELLOW}Warning: Icon file pwraxiomicon.png not found. Skipping icon copy.${NC}"
fi

echo -e "${BLUE}Creating Desktop Entry shortcut...${NC}"
DESKTOP_ENTRY="/usr/share/applications/pwraxiom.desktop"
cat << 'EOF' > "$DESKTOP_ENTRY"
[Desktop Entry]
Version=1.0
Type=Application
Name=Power Axiom
Comment=Hardware Performance and Power Management Utility
Exec=/usr/local/bin/pwraxiom
Icon=pwraxiom
Terminal=false
Categories=System;Monitor;GTK;
StartupNotify=true
EOF

chmod 644 "$DESKTOP_ENTRY"

if command -v update-desktop-database &> /dev/null; then
    update-desktop-database /usr/share/applications || true
fi

echo -e ""
echo -e "${GREEN}${BOLD}=========================================${NC}"
echo -e "${GREEN}${BOLD}   Power Axiom Installed Successfully!   ${NC}"
echo -e "${GREEN}${BOLD}=========================================${NC}"
echo -e "${YELLOW}Run via terminal: ${BOLD}pwraxiom${NC}"
echo -e "${YELLOW}Or launch from your desktop applications menu.${NC}"
echo -e "${BLUE}Optional background daemon:${NC} systemctl --user enable --now pwraxiom-daemon.service"
