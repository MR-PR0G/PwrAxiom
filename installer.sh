#!/usr/bin/env bash

set -euo pipefail

RED='\033[0;31m'
GREEN='\033[0;32m'
YELLOW='\033[0;33m'
BLUE='\033[0;34m'
NC='\033[0m'
BOLD='\033[1m'

VERSION="0.5.2"

usage() {
    cat <<EOF
Power Axiom installer/uninstaller v${VERSION}

Usage:
  sudo ./installer.sh                    Install or update Power Axiom
  sudo ./installer.sh --uninstall        Interactively choose what to remove
  sudo ./installer.sh --uninstall --yes  Remove installed system files/state/logs, keep user config
  sudo ./installer.sh --uninstall --all  Remove everything, including ~/.config/pwraxiom
  ./installer.sh --uninstall --dry-run   Preview uninstall actions without changing anything
  ./installer.sh --help                  Show this help

Uninstall options:
  --uninstall       Enter uninstall mode
  --yes, -y         Skip the interactive menu/confirmation (keeps user config)
  --all             Remove user config/history as well (implies --yes)
  --dry-run         Print what would be removed; no changes are made

System packages installed as dependencies are never removed automatically.
EOF
}

MODE="install"
ASSUME_YES=0
REMOVE_ALL=0
DRY_RUN=0
for arg in "$@"; do
    case "$arg" in
        --uninstall|uninstall|--remove|remove)
            MODE="uninstall"
            ;;
        --yes|-y)
            ASSUME_YES=1
            ;;
        --all)
            REMOVE_ALL=1
            ASSUME_YES=1
            ;;
        --dry-run)
            DRY_RUN=1
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            echo -e "${RED}Unknown option: $arg${NC}"
            echo
            usage
            exit 1
            ;;
    esac
done

if [ "$MODE" = "uninstall" ]; then
    echo -e "${BLUE}${BOLD}=========================================${NC}"
    echo -e "${BLUE}${BOLD}      Power Axiom Uninstaller v0.5.2     ${NC}"
    echo -e "${BLUE}${BOLD}=========================================${NC}"
else
    echo -e "${BLUE}${BOLD}=========================================${NC}"
    echo -e "${BLUE}${BOLD}       Power Axiom Installer v0.5.2      ${NC}"
    echo -e "${BLUE}${BOLD}=========================================${NC}"
fi

if [ "$EUID" -ne 0 ] && [ "$DRY_RUN" -eq 0 ]; then
    if [ "$MODE" = "uninstall" ]; then
        echo -e "${RED}Error: Please run the uninstaller as root (sudo ./installer.sh --uninstall).${NC}"
    else
        echo -e "${RED}Error: Please run the installer as root (sudo ./installer.sh).${NC}"
    fi
    exit 1
fi

run_uninstall() {
    local target_user="${SUDO_USER:-}"
    local target_home=""
    if [ -n "$target_user" ] && [ "$target_user" != "root" ]; then
        target_home="$(getent passwd "$target_user" 2>/dev/null | cut -d: -f6 || true)"
    fi
    if [ -z "$target_home" ] || [ ! -d "$target_home" ]; then
        if [ -n "${HOME:-}" ] && [ -d "${HOME:-}" ]; then
            target_home="$HOME"
        else
            target_home="/root"
        fi
    fi
    local user_config_dir="${target_home%/}/.config/pwraxiom"
    local state_dir="/var/lib/pwraxiom"
    local reapply_log="/var/log/pwraxiom-reapply.log"

    local app_files=(
        "/usr/local/bin/pwraxiom"
        "/usr/local/bin/pwraxiom-core"
        "/usr/local/bin/pwraxiom-helper"
        "/usr/share/polkit-1/actions/com.pwraxiom.policy"
        "/etc/udev/rules.d/99-pwraxiom.rules"
        "/etc/modules-load.d/pwraxiom-msr.conf"
        "/etc/modprobe.d/pwraxiom-msr.conf"
        "/usr/share/applications/pwraxiom.desktop"
        "/usr/share/icons/hicolor/256x256/apps/pwraxiom.png"
    )
    local service_files=(
        "/usr/lib/systemd/user/pwraxiom-daemon.service"
        "/usr/lib/systemd/system/pwraxiom-reapply.service"
        "/lib/systemd/system/pwraxiom-reapply.service"
        "/usr/lib/systemd/system-sleep/99-pwraxiom"
        "/lib/systemd/system-sleep/99-pwraxiom"
        "/etc/elogind/system-sleep/99-pwraxiom"
        "/etc/local.d/pwraxiom-reapply.start"
    )

    local sel_app=1
    local sel_services=1
    local sel_state=1
    local sel_log=1
    local sel_user=0
    if [ "$REMOVE_ALL" -eq 1 ]; then
        sel_user=1
    fi

    print_uninstall_menu() {
        local m1="[ ]" m2="[ ]" m3="[ ]" m4="[ ]" m5="[ ]"
        [ "$sel_app" -eq 1 ] && m1="[x]"
        [ "$sel_services" -eq 1 ] && m2="[x]"
        [ "$sel_state" -eq 1 ] && m3="[x]"
        [ "$sel_user" -eq 1 ] && m4="[x]"
        [ "$sel_log" -eq 1 ] && m5="[x]"
        echo -e "  ${BOLD}1)${NC} $m1 Application files (binary, helper, Polkit policy, udev/MSR config, icon, desktop entry)"
        echo -e "  ${BOLD}2)${NC} $m2 Services & suspend/resume hooks (daemon, boot reapply, sleep hook, OpenRC)"
        echo -e "  ${BOLD}3)${NC} $m3 System state ($state_dir)"
        echo -e "  ${BOLD}4)${NC} $m4 User config & history ($user_config_dir)"
        echo -e "  ${BOLD}5)${NC} $m5 Reapply log ($reapply_log)"
    }

    if [ "$ASSUME_YES" -eq 0 ]; then
        if [ ! -t 0 ]; then
            echo -e "${RED}Error: --uninstall needs an interactive terminal, or pass --yes/--all.${NC}"
            return 1
        fi
        echo -e "${BLUE}Select what to remove. Toggle numbers (e.g. 4 or 1 4), Enter to continue, 'all' for everything, 'q' to cancel.${NC}"
        while true; do
            echo
            print_uninstall_menu
            local choice=""
            read -r -p "Toggle: " choice || choice=""
            case "$choice" in
                "")
                    break
                    ;;
                q|Q|quit|cancel)
                    echo -e "${YELLOW}Uninstall cancelled.${NC}"
                    return 0
                    ;;
                all|ALL|a|A)
                    sel_app=1
                    sel_services=1
                    sel_state=1
                    sel_user=1
                    sel_log=1
                    ;;
                *)
                    local n
                    for n in $choice; do
                        case "$n" in
                            1) sel_app=$((1 - sel_app)) ;;
                            2) sel_services=$((1 - sel_services)) ;;
                            3) sel_state=$((1 - sel_state)) ;;
                            4) sel_user=$((1 - sel_user)) ;;
                            5) sel_log=$((1 - sel_log)) ;;
                            *) echo -e "${YELLOW}Ignoring unknown choice '$n'.${NC}" ;;
                        esac
                    done
                    ;;
            esac
        done
        if [ "$sel_app" -eq 0 ] && [ "$sel_services" -eq 0 ] && [ "$sel_state" -eq 0 ] && [ "$sel_user" -eq 0 ] && [ "$sel_log" -eq 0 ]; then
            echo -e "${YELLOW}Nothing selected. Uninstall cancelled.${NC}"
            return 0
        fi
        echo
        echo -e "${BOLD}Selected for removal:${NC}"
        print_uninstall_menu
        local confirm=""
        read -r -p "Proceed with uninstall? [y/N]: " confirm || confirm=""
        case "$confirm" in
            y|Y|yes|YES) ;;
            *)
                echo -e "${YELLOW}Uninstall cancelled.${NC}"
                return 0
                ;;
        esac
    fi

    remove_file() {
        local path="$1"
        if [ -e "$path" ] || [ -L "$path" ]; then
            if [ "$DRY_RUN" -eq 1 ]; then
                echo "  [dry-run] remove file $path"
            else
                rm -f -- "$path" && echo "  removed $path"
            fi
        fi
    }

    remove_dir() {
        local dir="$1"
        if [ -z "$dir" ] || [ "$dir" = "/" ]; then
            echo -e "${RED}Refusing to remove unsafe path '$dir'${NC}"
            return 1
        fi
        if [ -d "$dir" ]; then
            if [ "$DRY_RUN" -eq 1 ]; then
                echo "  [dry-run] remove directory $dir"
            else
                rm -rf -- "$dir" && echo "  removed directory $dir"
            fi
        fi
    }

    if [ "$sel_app" -eq 1 ] || [ "$sel_services" -eq 1 ]; then
        echo -e "${BLUE}Stopping running Power Axiom processes...${NC}"
        if [ "$DRY_RUN" -eq 1 ]; then
            echo "  [dry-run] pkill -9 -x pwraxiom|power_axiom|pwraxiom-core"
        else
            pkill -9 -x "pwraxiom|power_axiom|pwraxiom-core" 2>/dev/null || true
        fi
    fi

    if [ "$sel_services" -eq 1 ]; then
        echo -e "${BLUE}Removing services and suspend/resume hooks...${NC}"
        if command -v systemctl >/dev/null 2>&1; then
            if [ -d /run/systemd/system ]; then
                if [ "$DRY_RUN" -eq 1 ]; then
                    echo "  [dry-run] systemctl disable --now pwraxiom-reapply.service"
                else
                    systemctl disable --now pwraxiom-reapply.service >/dev/null 2>&1 || true
                fi
            fi
            if [ -n "$target_user" ] && [ "$target_user" != "root" ]; then
                if [ "$DRY_RUN" -eq 1 ]; then
                    echo "  [dry-run] systemctl --user disable --now pwraxiom-daemon.service (as $target_user)"
                else
                    su - "$target_user" -c "systemctl --user disable --now pwraxiom-daemon.service" >/dev/null 2>&1 || true
                fi
            fi
        fi
        local f
        for f in "${service_files[@]}"; do
            remove_file "$f"
        done
        remove_file "/etc/systemd/system/multi-user.target.wants/pwraxiom-reapply.service"
        remove_file "${target_home%/}/.config/systemd/user/default.target.wants/pwraxiom-daemon.service"
        if command -v systemctl >/dev/null 2>&1; then
            if [ "$DRY_RUN" -eq 1 ]; then
                echo "  [dry-run] systemctl daemon-reload"
            else
                systemctl daemon-reload >/dev/null 2>&1 || true
            fi
            if [ -n "$target_user" ] && [ "$target_user" != "root" ]; then
                if [ "$DRY_RUN" -eq 1 ]; then
                    echo "  [dry-run] systemctl --user daemon-reload (as $target_user)"
                else
                    su - "$target_user" -c "systemctl --user daemon-reload" >/dev/null 2>&1 || true
                fi
            fi
        fi
    fi

    if [ "$sel_app" -eq 1 ]; then
        echo -e "${BLUE}Removing application files...${NC}"
        local f
        for f in "${app_files[@]}"; do
            remove_file "$f"
        done
        if [ "$DRY_RUN" -eq 1 ]; then
            echo "  [dry-run] udevadm control --reload-rules; update desktop database and icon cache"
        else
            if command -v udevadm >/dev/null 2>&1; then
                udevadm control --reload-rules >/dev/null 2>&1 || true
            fi
            if command -v update-desktop-database >/dev/null 2>&1; then
                update-desktop-database /usr/share/applications >/dev/null 2>&1 || true
            fi
            if command -v gtk-update-icon-cache >/dev/null 2>&1; then
                gtk-update-icon-cache -f -t /usr/share/icons/hicolor >/dev/null 2>&1 || true
            fi
        fi
    fi

    if [ "$sel_state" -eq 1 ]; then
        echo -e "${BLUE}Removing system state...${NC}"
        remove_dir "$state_dir"
    fi

    if [ "$sel_log" -eq 1 ]; then
        echo -e "${BLUE}Removing reapply log...${NC}"
        remove_file "$reapply_log"
    fi

    if [ "$sel_user" -eq 1 ]; then
        echo -e "${BLUE}Removing user config and history...${NC}"
        if [ "${user_config_dir##*/}" = "pwraxiom" ] && [ "${user_config_dir%/*}" != "$user_config_dir" ]; then
            remove_dir "$user_config_dir"
        else
            echo -e "${YELLOW}Refusing to remove unexpected user config path '$user_config_dir'${NC}"
        fi
    fi

    echo
    if [ "$DRY_RUN" -eq 1 ]; then
        echo -e "${YELLOW}Dry run complete. No files were changed.${NC}"
    else
        echo -e "${GREEN}${BOLD}Power Axiom uninstalled.${NC}"
        echo -e "${YELLOW}Note: system packages installed as dependencies were left untouched.${NC}"
        echo -e "${YELLOW}Note: already-applied sysfs/CPU/GPU settings are not reverted; restore the baseline from Settings before uninstalling if you want to revert them.${NC}"
        echo -e "${YELLOW}Note: the msr kernel module may remain loaded until reboot.${NC}"
        if [ "$sel_user" -eq 0 ] && [ -d "$user_config_dir" ]; then
            echo -e "${YELLOW}User config kept at $user_config_dir (use --all or option 4 to remove it).${NC}"
        fi
    fi
}

if [ "$MODE" = "uninstall" ]; then
    run_uninstall
    exit 0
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
