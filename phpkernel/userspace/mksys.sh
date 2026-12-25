#!/bin/sh
# Builds a static /sys (and /run/udev database) describing the devices the
# kernel offers, the way libudev expects to find them: the DRM card over
# the boot framebuffer and the two PS/2 input devices.
# Usage: mksys.sh <root>
set -e
R="$1"
S="$R/sys"
U="$R/usr/lib/phpkernel/udev-db"     # copied to /run/udev at boot
mkdir -p "$S/bus/platform/devices" "$S/bus/serio/devices" "$S/class/drm" "$S/class/input" \
         "$S/dev/char" "$S/dev/block" "$S/kernel" "$S/fs" "$S/firmware" "$S/devices/virtual"

dev() {   # <dir> <subsystem dir>, both relative to /sys
    mkdir -p "$S/$1"
    ln -sfn "$(realpath -m --relative-to="$S/$1" "$S/$2")" "$S/$1/subsystem"
}
link() {  # <link> <target>, both relative to /sys
    ln -sfn "$(realpath -m --relative-to="$(dirname "$S/$1")" "$S/$2")" "$S/$1"
}

# The framebuffer the DRM driver wraps.
P=devices/platform/simple-framebuffer.0
dev $P bus/platform
printf 'DRIVER=simple-framebuffer\nMODALIAS=platform:simple-framebuffer\n' > "$S/$P/uevent"
link bus/platform/devices/simple-framebuffer.0 $P

C=$P/drm/card0
dev $C class/drm
link $C/device $P
printf 'MAJOR=226\nMINOR=0\nDEVNAME=dri/card0\nDEVTYPE=drm_minor\n' > "$S/$C/uevent"
echo 226:0 > "$S/$C/dev"
link class/drm/card0 $C
link dev/char/226:0 $C
CON=$C/card0-Virtual-1
dev $CON class/drm
printf 'DEVTYPE=drm_connector\n' > "$S/$CON/uevent"
echo connected > "$S/$CON/status"
echo enabled > "$S/$CON/enabled"
link class/drm/card0-Virtual-1 $CON
mkdir -p "$U/data"
printf 'I:1\nE:ID_SEAT=seat0\nG:seat\nQ:seat\nG:master-of-seat\nQ:master-of-seat\n' > "$U/data/c226:0"

# PS/2: keyboard on serio0, mouse on serio1.
I=devices/platform/i8042
dev $I bus/platform
printf 'DRIVER=i8042\nMODALIAS=platform:i8042\n' > "$S/$I/uevent"
link bus/platform/devices/i8042 $I

# <serio> <n> <name> <product> <minor> <udev properties> <EV bits>
input() {
    D=$I/$1
    dev $D bus/serio
    printf 'SERIO_TYPE=06\n' > "$S/$D/uevent"
    link bus/serio/devices/$1 $D
    N=$D/input/input$2
    dev $N class/input
    link $N/device $D
    printf 'PRODUCT=%s\nNAME="%s"\nPHYS="isa0060/%s/input0"\nPROP=0\nEV=%s\n' "$4" "$3" "$1" "$7" > "$S/$N/uevent"
    echo "$3" > "$S/$N/name"
    link class/input/input$2 $N
    E=$N/event$2
    dev $E class/input
    link $E/device $N
    printf 'MAJOR=13\nMINOR=%s\nDEVNAME=input/event%s\n' "$5" "$2" > "$S/$E/uevent"
    echo 13:$5 > "$S/$E/dev"
    link class/input/event$2 $E
    link dev/char/13:$5 $E
    printf "I:1\nE:ID_INPUT=1\n$6E:ID_SEAT=seat0\nG:seat\nQ:seat\n" > "$U/data/c13:$5"
    printf "I:1\nE:ID_INPUT=1\n$6" > "$U/data/+input:input$2"
}
input serio0 0 "AT Translated Set 2 keyboard" "11/1/1/ab41" 64 \
    'E:ID_INPUT_KEY=1\nE:ID_INPUT_KEYBOARD=1\n' 120013
input serio1 1 "ImPS/2 Generic Wheel Mouse" "11/2/0/0" 65 \
    'E:ID_INPUT_MOUSE=1\n' 7
: > "$U/control"
