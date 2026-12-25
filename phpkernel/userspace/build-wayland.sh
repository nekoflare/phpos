#!/usr/bin/env bash
# build-wayland.sh -- build a dynamically linked labwc Wayland compositor
# (plus a tiny wl_shm test client) against the HOST's libraries and stage
# everything it needs at runtime into phpkernel/build/wl-root/.
#
# usage: userspace/build-wayland.sh [PHPKERNEL_DIR]
#
#   downloads -> $K/build/dl/
#   builds    -> $K/build/wl-build/
#   output    -> $K/build/wl-root/   (merged-/usr layout, lib & lib64 -> usr/lib)
#
# Env knobs:
#   JOBS=N           parallel jobs (default: nproc)
#   SKIP_HOST_TEST=1 skip the headless labwc + wl-hello smoke test
#   CLEAN=1          wipe build dirs, sources, destdir and wl-root/ first
set -euo pipefail

K="${1:-$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)}"
K="$(cd "$K" && pwd)"
DL="$K/build/dl"
WB="$K/build/wl-build"
ROOT="$K/build/wl-root"
SRC="$WB/src"
DEST="$WB/destdir"     # DESTDIR for all our meson installs (prefix=/usr)
PCDIR="$WB/pkgconfig"  # relocated .pc files pointing into $DEST
JOBS="${JOBS:-$(nproc)}"

WP_VER=1.50
SEATD_VER=0.9.3
WLR_VER=0.20.3
LABWC_VER=0.20.3
XML2_VER=2.15.4
TLLIST_VER=1.1.0
FCFT_VER=3.3.3
FOOT_VER=1.29.0
YAMBAR_VER=1.11.0
FUZZEL_VER=1.15.1
SWAYBG_VER=1.2.2
FASTFETCH_VER=2.73.1
# look & feel (fonts, Catppuccin Mocha theme ports, icons, wallpapers)
INTER_VER=4.1
NERD_VER=3.5.1
CTP_CURSOR_VER=2.0.0
CTP_FOOT=99384a83ee9246cd0a38aeee07d8300367724602
CTP_FUZZEL=879879da8a7dc58f173b4cd7987723fd19bef6d5
CTP_OPENBOX=bb1c8662898b156e2b5425d4616bcc8ae4cfeeb2
PAPIRUS_VER=20260801
WALLS=orangci/walls-catppuccin-mocha/master

# name|url|sha256
SOURCES=(
  "wayland-protocols-$WP_VER.tar.xz|https://gitlab.freedesktop.org/wayland/wayland-protocols/-/releases/$WP_VER/downloads/wayland-protocols-$WP_VER.tar.xz|4460c20cfcf68b994a5ee206ed15fc19ad312f16c96075186e83b0e3f4aa48a5"
  "seatd-$SEATD_VER.tar.gz|https://git.sr.ht/~kennylevinsen/seatd/archive/$SEATD_VER.tar.gz|302564d54d8e28191fadfd734f2675ecb0c9e0615a58011b89ef15dfa4dbaa96"
  "wlroots-$WLR_VER.tar.gz|https://gitlab.freedesktop.org/wlroots/wlroots/-/releases/$WLR_VER/downloads/wlroots-$WLR_VER.tar.gz|461111b1642392c274d09b661147ed53e71e557c096ff63c9ff1ee1831b9fb62"
  "libxml2-$XML2_VER.tar.xz|https://download.gnome.org/sources/libxml2/${XML2_VER%.*}/libxml2-$XML2_VER.tar.xz|98087fd181d9070724f3fbc65c7377db03038eb92bd882374daff44940138821"
  "labwc-$LABWC_VER.tar.gz|https://github.com/labwc/labwc/archive/refs/tags/$LABWC_VER.tar.gz|1e70a5b74f149c5b47da76063dbdf967c44b2d7b6e94d3fdf65f70fc252f65c9"
  "tllist-$TLLIST_VER.tar.gz|https://codeberg.org/dnkl/tllist/archive/$TLLIST_VER.tar.gz|0e7b7094a02550dd80b7243bcffc3671550b0f1d8ba625e4dff52517827d5d23"
  "fcft-$FCFT_VER.tar.gz|https://codeberg.org/dnkl/fcft/archive/$FCFT_VER.tar.gz|b0c0f4a599f43723736c8565b8b84337c4195077f07f1bb8bb3252bb13a2306a"
  "foot-$FOOT_VER.tar.gz|https://codeberg.org/dnkl/foot/archive/$FOOT_VER.tar.gz|52020beae63a66e747d8712e07d5dbf36c2133b04b7153dc53e1366f085a4e38"
  "yambar-$YAMBAR_VER.tar.gz|https://codeberg.org/dnkl/yambar/archive/$YAMBAR_VER.tar.gz|18f8fb41976206854282e1e60f8950c51f1c73629ddb5c39baa85eaa7c183e82"
  "fuzzel-$FUZZEL_VER.tar.gz|https://codeberg.org/dnkl/fuzzel/archive/$FUZZEL_VER.tar.gz|c3ac956fc8dc1056d3db3a670efa2bbd9cb6be229f43fa3ca64d52f7445072af"
  "swaybg-$SWAYBG_VER.tar.gz|https://github.com/swaywm/swaybg/archive/refs/tags/v$SWAYBG_VER.tar.gz|94e5c06a765d969e554b0f321f9cdf9c283a3fdaf70ad4e3d28163b21bd4d240"
)

# Plain files (not unpacked): name|url|sha256. Names may contain a subdir.
GH_RAW=https://raw.githubusercontent.com
OB=$GH_RAW/catppuccin/openbox/$CTP_OPENBOX/themes/catppuccin-mocha/openbox-3
PAP=$GH_RAW/PapirusDevelopmentTeam/papirus-icon-theme/$PAPIRUS_VER/Papirus/64x64/apps
ASSETS=(
  "fastfetch-linux-amd64-$FASTFETCH_VER.tar.gz|https://github.com/fastfetch-cli/fastfetch/releases/download/$FASTFETCH_VER/fastfetch-linux-amd64.tar.gz|2d767ae15277135cb3eafb9b2b03db1f59670b6722bf70a4defbdff2a86ec30e"
  "Inter-$INTER_VER.zip|https://github.com/rsms/inter/releases/download/v$INTER_VER/Inter-$INTER_VER.zip|9883fdd4a49d4fb66bd8177ba6625ef9a64aa45899767dde3d36aa425756b11e"
  "JetBrainsMono-NF-$NERD_VER.tar.xz|https://github.com/ryanoasis/nerd-fonts/releases/download/v$NERD_VER/JetBrainsMono.tar.xz|04d5e8f903693f9dd13e16f867e994834e681eb3c72c0d337a770dcda09010cf"
  "catppuccin-mocha-dark-cursors-$CTP_CURSOR_VER.zip|https://github.com/catppuccin/cursors/releases/download/v$CTP_CURSOR_VER/catppuccin-mocha-dark-cursors.zip|a4d976491bdb1b1311b2de88327cad3f1c66c2d9da896e0c56362a660c802585"
  "ctp-foot-mocha.ini|$GH_RAW/catppuccin/foot/$CTP_FOOT/themes/catppuccin-mocha.ini|4154771036f72e4be0d8529b40e962e60d7e1a9078d56023e8e6a41ed268ac44"
  "ctp-fuzzel-mocha-blue.ini|$GH_RAW/catppuccin/fuzzel/$CTP_FUZZEL/themes/catppuccin-mocha/blue.ini|e34b7e596ed43278e1bed5894b6d60b5b88d104853b4348432853c59be653e63"
  "ctp-openbox-mocha/themerc|$OB/themerc|db0ec0673e11c8aebc37103d51dd3de8b8fbb0bb847636c685773a27501a87dd"
  "ctp-openbox-mocha/bullet.xbm|$OB/bullet.xbm|c7155e3b399c73632bd58bc58860f614f24e24f04fd95d68966b92a3e0070ce1"
  "ctp-openbox-mocha/close.xbm|$OB/close.xbm|3ec695f8757b46398b7982fb80c0b8299f823dc2519fb63122928f8995c1ca5d"
  "ctp-openbox-mocha/desk.xbm|$OB/desk.xbm|3ec695f8757b46398b7982fb80c0b8299f823dc2519fb63122928f8995c1ca5d"
  "ctp-openbox-mocha/desk_toggled.xbm|$OB/desk_toggled.xbm|3ec695f8757b46398b7982fb80c0b8299f823dc2519fb63122928f8995c1ca5d"
  "ctp-openbox-mocha/shade.xbm|$OB/shade.xbm|3ec695f8757b46398b7982fb80c0b8299f823dc2519fb63122928f8995c1ca5d"
  "ctp-openbox-mocha/iconify.xbm|$OB/iconify.xbm|5f44042724ad9f41f164889da22360ac75a346dd149ab6b37ae09645dffd9624"
  "ctp-openbox-mocha/max.xbm|$OB/max.xbm|f78f6afa772a9753d3ab0435c2d1bcf970fcdf991af2f07d7b63631e6cfdbf1d"
  "ctp-openbox-mocha/max_toggled.xbm|$OB/max_toggled.xbm|f78f6afa772a9753d3ab0435c2d1bcf970fcdf991af2f07d7b63631e6cfdbf1d"
  "ctp-openbox-mocha/max_disabled.xbm|$OB/max_disabled.xbm|f59e47fee0f82385290dd854f91e781d7efe7f935d1896c225fbe9e5a15a8fd9"
  "papirus/foot.svg|$PAP/foot.svg|713bb56b03167a18cdfc267fbee19b77f7469c0902cdec13f0dbf61f3140688d"
  "papirus/utilities-terminal.svg|$PAP/utilities-terminal.svg|f67a1fafbe1a5c5eb626f259fdd3538782d1c3d8ff3d49f06c386de7735ee7d0"
  "papirus/utilities-system-monitor.svg|$PAP/utilities-system-monitor.svg|401fb921a98ed8a58250fdefa0690419aedaa1a1c841efa609eb5b6c3634f90f"
  "papirus/vim.svg|$PAP/vim.svg|a6d97fca2c694d61e96a77c219df2d6db4d892143762d360cf9df7ae8b7c9594"
  "papirus/accessories-text-editor.svg|$PAP/accessories-text-editor.svg|331ae74383709c8570e78734d9eb231f8596bc7e7ba144149e79d468d0e040e1"
  "papirus/utilities-log-viewer.svg|$PAP/utilities-log-viewer.svg|fc58d19677f956034658cdfca49437f76a89fdd39a0759948ff78dd23d9c869c"
  "papirus/preferences-desktop-display.svg|$PAP/preferences-desktop-display.svg|2493ab08444aec1ee57f83314840900f201de92af6bcef1cfe0fb3b839288baa"
  "papirus/applications-games.svg|$PAP/applications-games.svg|ad21896ec2ae7c58f3dfe40b9ddd672bb94aa026520ebb04765ac814db444209"
  "wall-bluehour.jpg|$GH_RAW/$WALLS/bluehour.jpg|bc173caa0faf631f16e8a734f42560a3f8b83c8ef5429047e2bde5bdf7895d2c"
  "wall-city-horizon.jpg|$GH_RAW/$WALLS/city-horizon.jpg|699825c2d51fcecdcfd81039088c4b7558ce5396551989712ef9a384804380d5"
  "wall-clouds-2.png|$GH_RAW/$WALLS/clouds-2.png|cbe56a8a529fc4efec8157a77673a6b354bb9e555e2ff61e133b4c21fcf0cbe5"
)

log() { printf '\n\033[1;34m==> %s\033[0m\n' "$*" >&2; }
die() { printf '\033[1;31mERROR: %s\033[0m\n' "$*" >&2; exit 1; }

for tool in meson ninja pkg-config wayland-scanner readelf strip cc curl sha256sum unzip magick; do
  command -v "$tool" >/dev/null || die "missing host tool: $tool"
done

if [[ "${CLEAN:-0}" == 1 ]]; then rm -rf "$WB"/b-* "$DEST" "$PCDIR" "$SRC" "$ROOT"; fi
mkdir -p "$DL" "$SRC" "$DEST" "$PCDIR"

# ---------------------------------------------------------------- download
log "Downloading sources"
for s in "${SOURCES[@]}"; do
  IFS='|' read -r name url sum <<<"$s"
  f="$DL/$name"
  if [[ ! -f "$f" ]]; then
    curl -fSL --retry 3 -o "$f.part" "$url"
    mv "$f.part" "$f"
  fi
  got="$(sha256sum "$f" | cut -d' ' -f1)"
  [[ "$got" == "$sum" ]] || die "sha256 mismatch for $name: got $got want $sum"
  d="$SRC/${name%.tar.*}"
  # Archives unpack into <name>-<version>/ whatever their top directory is
  # called (codeberg's is just <name>/).
  if [[ ! -d "$d" ]]; then mkdir -p "$d"; tar -C "$d" --strip-components=1 -xf "$f"; fi
done

for s in "${ASSETS[@]}"; do
  IFS='|' read -r name url sum <<<"$s"
  f="$DL/$name"
  mkdir -p "$(dirname "$f")"
  if [[ ! -f "$f" ]]; then
    curl -fSL --retry 3 -o "$f.part" "$url"
    mv "$f.part" "$f"
  fi
  got="$(sha256sum "$f" | cut -d' ' -f1)"
  [[ "$got" == "$sum" ]] || die "sha256 mismatch for $name: got $got want $sum"
done

# The .pc files installed into $DEST say prefix=/usr; make relocated copies
# so later builds find headers/libs inside $DEST, while host deps still come
# from the host's normal pkg-config path.
relocate_pc() {
  local pc
  for pc in "$DEST"/usr/lib/pkgconfig/*.pc "$DEST"/usr/share/pkgconfig/*.pc; do
    [[ -f "$pc" ]] || continue
    sed -e "s|^prefix=/usr\$|prefix=$DEST/usr|" \
        -e "s|^\(libdir\|includedir\|pkgdatadir\|datadir\)=/usr|\1=$DEST/usr|" \
        "$pc" > "$PCDIR/$(basename "$pc")"
  done
}
export PKG_CONFIG_PATH="$PCDIR${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
export LIBRARY_PATH="$DEST/usr/lib${LIBRARY_PATH:+:$LIBRARY_PATH}"
# Let the build-time tools (e.g. wlroots/labwc helper programs) find our libs.
export LD_LIBRARY_PATH="$DEST/usr/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"

# meson_build <srcdir> <builddir> [meson options...]
meson_build() {
  local src="$1" bld="$2"; shift 2
  if [[ ! -f "$bld/build.ninja" ]]; then
    meson setup "$bld" "$src" --prefix=/usr --libdir=lib --buildtype=release \
      -Db_lto=false -Dwrap_mode=nodownload "$@"
  else
    meson configure "$bld" "$@" >/dev/null
  fi
  ninja -C "$bld" -j "$JOBS"
  DESTDIR="$DEST" meson install -C "$bld" --no-rebuild --quiet
  relocate_pc
}

# ---------------------------------------------------------------- 1. wayland-protocols
log "wayland-protocols $WP_VER"
meson_build "$SRC/wayland-protocols-$WP_VER" "$WB/b-wayland-protocols" -Dtests=false

# ---------------------------------------------------------------- 2. libseat
log "seatd $SEATD_VER (libseat only)"
meson_build "$SRC/seatd-$SEATD_VER" "$WB/b-seatd" \
  -Dserver=disabled -Dlibseat-logind=disabled -Dlibseat-seatd=disabled \
  -Dlibseat-builtin=enabled -Dexamples=disabled -Dman-pages=disabled \
  -Ddefault_library=shared

# ---------------------------------------------------------------- 3. wlroots
log "wlroots $WLR_VER"
meson_build "$SRC/wlroots-$WLR_VER" "$WB/b-wlroots" \
  -Drenderers=gles2 -Dallocators=gbm -Dbackends=drm,libinput \
  -Dsession=enabled -Dxwayland=disabled -Dexamples=false \
  -Dxcb-errors=disabled -Dlibliftoff=disabled -Dcolor-management=disabled \
  -Ddefault_library=shared

# ---------------------------------------------------------------- 3b. libxml2
# The host's libxml2 links ICU (libicudata alone is ~32 MB + libstdc++).
# labwc only parses its XML config, so build a same-SONAME libxml2 without ICU.
log "libxml2 $XML2_VER (no ICU)"
meson_build "$SRC/libxml2-$XML2_VER" "$WB/b-libxml2" \
  -Dicu=disabled -Dpython=disabled -Ddocs=disabled -Dreadline=disabled \
  -Dhistory=disabled -Dhttp=disabled -Dmodules=disabled -Dtls=disabled \
  -Diconv=enabled -Dzlib=disabled -Ddefault_library=shared

# ---------------------------------------------------------------- 4. labwc
log "labwc $LABWC_VER"
meson_build "$SRC/labwc-$LABWC_VER" "$WB/b-labwc" \
  -Dxwayland=disabled -Dnls=disabled -Dman-pages=disabled \
  -Dsvg=disabled -Dicon=disabled -Dlabnag=disabled \
  -Dsystemd-session=disabled -Dtest=disabled

# ---------------------------------------------------------------- 4b. foot
# A Wayland terminal: wl_shm + pixman, fonts through fcft (fontconfig,
# freetype, harfbuzz). Talks to its shell through /dev/ptmx.
log "tllist $TLLIST_VER, fcft $FCFT_VER, foot $FOOT_VER"
meson_build "$SRC/tllist-$TLLIST_VER" "$WB/b-tllist"
meson_build "$SRC/fcft-$FCFT_VER" "$WB/b-fcft" \
  -Ddocs=disabled -Dgrapheme-shaping=enabled -Drun-shaping=disabled \
  -Dsvg-backend=nanosvg -Dtest-text-shaping=false -Dexamples=false
meson_build "$SRC/foot-$FOOT_VER" "$WB/b-foot" \
  -Ddocs=disabled -Dthemes=false -Dime=true -Dgrapheme-clustering=disabled \
  -Dterminfo=disabled -Dtests=false -Dutmp-backend=none

# ---------------------------------------------------------------- 4c. desktop bits
# yambar: the panel (taskbar via wlr-foreign-toplevel, clock, CPU, memory).
# fuzzel: the application launcher. swaybg: the wallpaper.
log "yambar $YAMBAR_VER, fuzzel $FUZZEL_VER, swaybg $SWAYBG_VER"
# yambar and fuzzel always build their man pages (needs scdoc) and have no
# option to skip them: drop the doc subdirectory.
sed -i "/^subdir('doc')\$/d" "$SRC/yambar-$YAMBAR_VER/meson.build" "$SRC/fuzzel-$FUZZEL_VER/meson.build"
meson_build "$SRC/yambar-$YAMBAR_VER" "$WB/b-yambar" \
  -Dwerror=false -Dbackend-x11=disabled -Dbackend-wayland=enabled \
  -Dplugin-clock=enabled -Dplugin-cpu=enabled -Dplugin-mem=enabled \
  -Dplugin-label=enabled -Dplugin-foreign-toplevel=enabled -Dplugin-script=enabled \
  -Dplugin-alsa=disabled -Dplugin-backlight=disabled -Dplugin-battery=disabled \
  -Dplugin-disk-io=disabled -Dplugin-dwl=disabled -Dplugin-mpd=disabled \
  -Dplugin-i3=disabled -Dplugin-network=disabled -Dplugin-pipewire=disabled \
  -Dplugin-pulse=disabled -Dplugin-removables=disabled -Dplugin-river=disabled \
  -Dplugin-sway-xkb=disabled -Dplugin-xkb=disabled -Dplugin-xwindow=disabled
meson_build "$SRC/fuzzel-$FUZZEL_VER" "$WB/b-fuzzel" \
  -Denable-cairo=enabled -Dpng-backend=libpng -Dsvg-backend=nanosvg
meson_build "$SRC/swaybg-$SWAYBG_VER" "$WB/b-swaybg" \
  -Dgdk-pixbuf=disabled -Dman-pages=disabled

# ---------------------------------------------------------------- 4d. fastfetch
# The upstream release binary (glibc, needs only libc/libm; optional
# libraries are dlopen()ed when present).
log "fastfetch $FASTFETCH_VER (prebuilt)"
mkdir -p "$DEST/usr/bin"
tar -C "$DEST/usr/bin" --strip-components=3 -xzf "$DL/fastfetch-linux-amd64-$FASTFETCH_VER.tar.gz" \
  fastfetch-linux-amd64/usr/bin/fastfetch

# ---------------------------------------------------------------- 5. wl-hello
log "wl-hello"
HB="$WB/b-wl-hello"; mkdir -p "$HB"
XDG_XML="$DEST/usr/share/wayland-protocols/stable/xdg-shell/xdg-shell.xml"
wayland-scanner client-header "$XDG_XML" "$HB/xdg-shell-client-protocol.h"
wayland-scanner private-code  "$XDG_XML" "$HB/xdg-shell-protocol.c"
# shellcheck disable=SC2046
cc -O2 -Wall -Wextra -I"$HB" -o "$HB/wl-hello" \
  "$K/userspace/wl-hello.c" "$HB/xdg-shell-protocol.c" \
  $(pkg-config --cflags --libs wayland-client)
install -Dm755 "$HB/wl-hello" "$DEST/usr/bin/wl-hello"

# ---------------------------------------------------------------- stage wl-root
log "Staging $ROOT"
rm -rf "$ROOT"
mkdir -p "$ROOT"/usr/{bin,lib,share} "$ROOT"/etc
ln -s usr/lib "$ROOT/lib"
ln -s usr/lib "$ROOT/lib64"

BINS=(labwc wl-hello foot yambar fuzzel swaybg fastfetch)
for b in "${BINS[@]}"; do
  install -m755 "$DEST/usr/bin/$b" "$ROOT/usr/bin/"
  strip --strip-unneeded "$ROOT/usr/bin/$b"
done

# GL / Vulkan userspace and benchmarks: the host distro's prebuilt
# packages (mesa, llvm-libs, libglvnd, vulkan-swrast, vulkan-icd-loader,
# glmark2, mesa-utils, vulkan-tools), copied as-is.
HOST_BINS=(glmark2-es2-wayland glmark2-wayland eglgears_wayland es2gears_wayland
  egltri_wayland eglinfo es2_info vkgears vkcube vulkaninfo)
for b in "${HOST_BINS[@]}"; do
  [[ -x /usr/bin/$b ]] || die "/usr/bin/$b missing on the host (install glmark2, mesa-utils, vulkan-tools)"
  install -m755 "/usr/bin/$b" "$ROOT/usr/bin/"
  strip --strip-unneeded "$ROOT/usr/bin/$b"
done
BINS+=("${HOST_BINS[@]}")

LIB_SEARCH=("$DEST/usr/lib" /usr/lib /usr/lib64 /lib /lib64)

resolve_lib() {  # soname -> path on host
  local d
  for d in "${LIB_SEARCH[@]}"; do
    if [[ -e "$d/$1" ]]; then echo "$d/$1"; return 0; fi
  done
  return 1
}

needed_of() {
  readelf -d "$1" 2>/dev/null | sed -n 's/.*(NEEDED).*Shared library: \[\(.*\)\]/\1/p'
}

declare -A SEEN=()
QUEUE=()
for b in "${BINS[@]}"; do QUEUE+=("$ROOT/usr/bin/$b"); done
# dlopen()ed modules: glvnd vendors, the Mesa DRI/GBM loaders (llvmpipe lives
# in libgallium), lavapipe, the Vulkan loader, and libdecor's plugin. Each
# keeps its host path relative to /usr/lib.
DLOPEN=(libEGL_mesa.so.0 libGLX_mesa.so.0 libGLESv2.so.2 libOpenGL.so.0
  libGL.so.1 libgbm.so.1 gbm/dri_gbm.so dri/libdril_dri.so libvulkan.so.1
  libvulkan_lvp.so libdecor/plugins-1/libdecor-cairo.so)
for so in "${DLOPEN[@]}"; do
  [[ -e /usr/lib/$so ]] || die "/usr/lib/$so missing on the host"
  mkdir -p "$ROOT/usr/lib/$(dirname "$so")"
  cp -L "/usr/lib/$so" "$ROOT/usr/lib/$so"
  chmod 755 "$ROOT/usr/lib/$so"
  strip --strip-unneeded "$ROOT/usr/lib/$so"
  SEEN[$(basename "$so")]=1
  QUEUE+=("$ROOT/usr/lib/$so")
done
ln -sf libdril_dri.so "$ROOT/usr/lib/dri/swrast_dri.so"
ln -sf libdril_dri.so "$ROOT/usr/lib/dri/kms_swrast_dri.so"
# The PT_INTERP loader.
INTERP="$(readelf -l "$ROOT/usr/bin/labwc" | sed -n 's/.*Requesting program interpreter: \(.*\)\]/\1/p')"
[[ "$INTERP" == /lib64/ld-linux-x86-64.so.2 ]] || die "unexpected PT_INTERP $INTERP"
cp -L /usr/lib/ld-linux-x86-64.so.2 "$ROOT/usr/lib/ld-linux-x86-64.so.2"
strip --strip-debug "$ROOT/usr/lib/ld-linux-x86-64.so.2"
SEEN[ld-linux-x86-64.so.2]=1

while ((${#QUEUE[@]})); do
  obj="${QUEUE[0]}"; QUEUE=("${QUEUE[@]:1}")
  while read -r so; do
    [[ -z "$so" || -n "${SEEN[$so]:-}" ]] && continue
    SEEN[$so]=1
    p="$(resolve_lib "$so")" || die "cannot resolve $so (needed by $obj)"
    cp -L "$p" "$ROOT/usr/lib/$so"
    chmod 755 "$ROOT/usr/lib/$so"
    strip --strip-unneeded "$ROOT/usr/lib/$so"
    QUEUE+=("$ROOT/usr/lib/$so")
  done < <(needed_of "$obj")
done

# ---------------------------------------------------------------- GL data
mkdir -p "$ROOT/usr/share/glvnd/egl_vendor.d" "$ROOT/usr/share/vulkan/icd.d"
cp /usr/share/glvnd/egl_vendor.d/50_mesa.json "$ROOT/usr/share/glvnd/egl_vendor.d/"
cp /usr/share/vulkan/icd.d/lvp_icd*.json "$ROOT/usr/share/vulkan/icd.d/"
cp -a /usr/share/drirc.d "$ROOT/usr/share/"
cp -a /usr/share/glmark2 "$ROOT/usr/share/"

# ---------------------------------------------------------------- xkb data
# Copy only the xkeyboard-config files that xkbcommon actually opens when
# compiling the default keymap (rules=evdev model=pc105 layout=us), found
# with strace, then verify the pruned tree compiles on its own.
log "xkb data (pruned)"
# xkbcommon >= 1.11 defaults to /usr/share/xkeyboard-config-2 (with
# /usr/share/X11/xkb as legacy fallback); ship the data there and make
# X11/xkb a symlink to it so both lookups work.
XKB_SRC="$(readlink -f /usr/share/X11/xkb)"
XKB_DST="$ROOT/usr/share/xkeyboard-config-2"
mkdir -p "$XKB_DST" "$ROOT/usr/share/X11"
ln -sfn ../xkeyboard-config-2 "$ROOT/usr/share/X11/xkb"
if command -v strace >/dev/null && command -v xkbcli >/dev/null; then
  strace -f -e trace=openat,open -o "$WB/xkb.strace" \
    xkbcli compile-keymap --rules evdev --model pc105 --layout us >/dev/null
  grep -o "\"$XKB_SRC/[^\"]*\"" "$WB/xkb.strace" | tr -d '"' | sort -u |
  while read -r f; do
    [[ -f "$f" ]] || continue
    rel="${f#"$XKB_SRC"/}"
    mkdir -p "$XKB_DST/$(dirname "$rel")"
    cp -L "$f" "$XKB_DST/$rel"
  done
  # verify: the pruned tree alone must produce the identical keymap
  xkbcli compile-keymap --rules evdev --model pc105 --layout us > "$WB/xkb-full.txt"
  xkbcli compile-keymap --include "$XKB_DST" --rules evdev --model pc105 --layout us \
    > "$WB/xkb-pruned.txt" || die "pruned xkb tree does not compile"
  cmp -s "$WB/xkb-full.txt" "$WB/xkb-pruned.txt" || die "pruned xkb keymap differs from full"
else
  echo "strace/xkbcli missing: copying a fixed list" >&2
  for rel in rules/evdev keycodes/evdev keycodes/aliases types/complete types/basic \
             types/pc types/iso9995 types/level5 types/extra types/mousekeys \
             types/numpad types/caps compat/complete compat/basic compat/ledcaps \
             compat/lednum compat/iso9995 compat/mousekeys compat/accessx compat/misc \
             compat/ledscroll compat/xfree86 compat/level5 compat/caps \
             symbols/pc symbols/us symbols/inet symbols/srvr_ctrl symbols/keypad \
             symbols/altwin symbols/level5; do
    mkdir -p "$XKB_DST/$(dirname "$rel")"; cp -L "$XKB_SRC/$rel" "$XKB_DST/$rel"
  done
fi

# ---------------------------------------------------------------- fonts
# Inter for the UI, JetBrains Mono Nerd Font for terminals and panel icons,
# DejaVu as the coverage fallback.
log "fonts + fontconfig"
FONT_DIR="$ROOT/usr/share/fonts/TTF"
mkdir -p "$FONT_DIR"
for f in DejaVuSans.ttf DejaVuSans-Bold.ttf DejaVuSansMono.ttf; do
  src="$(fc-list -f '%{file}\n' | grep "/$f\$" | head -n1 || true)"
  [[ -n "$src" ]] || src="/usr/share/fonts/TTF/$f"
  cp -L "$src" "$FONT_DIR/$f"
done
unzip -o -j -q "$DL/Inter-$INTER_VER.zip" InterVariable.ttf InterVariable-Italic.ttf -d "$FONT_DIR"
tar -C "$FONT_DIR" -xf "$DL/JetBrainsMono-NF-$NERD_VER.tar.xz" \
  JetBrainsMonoNerdFont-Regular.ttf JetBrainsMonoNerdFont-Bold.ttf \
  JetBrainsMonoNerdFont-Italic.ttf JetBrainsMonoNerdFont-BoldItalic.ttf
mkdir -p "$ROOT/etc/fonts"
cat > "$ROOT/etc/fonts/fonts.conf" <<'EOF'
<?xml version="1.0"?>
<!DOCTYPE fontconfig SYSTEM "urn:fontconfig:fonts.dtd">
<fontconfig>
  <dir>/usr/share/fonts</dir>
  <cachedir>/var/cache/fontconfig</cachedir>
  <alias><family>sans-serif</family><prefer><family>Inter Variable</family><family>Inter</family><family>DejaVu Sans</family></prefer></alias>
  <alias><family>sans</family><prefer><family>Inter Variable</family><family>Inter</family><family>DejaVu Sans</family></prefer></alias>
  <alias><family>serif</family><prefer><family>DejaVu Sans</family></prefer></alias>
  <alias><family>monospace</family><prefer><family>JetBrainsMono Nerd Font</family><family>DejaVu Sans Mono</family></prefer></alias>
  <match target="font">
    <edit name="antialias" mode="assign"><bool>true</bool></edit>
    <edit name="hinting" mode="assign"><bool>true</bool></edit>
    <edit name="hintstyle" mode="assign"><const>hintslight</const></edit>
    <edit name="rgba" mode="assign"><const>rgb</const></edit>
    <edit name="lcdfilter" mode="assign"><const>lcddefault</const></edit>
  </match>
</fontconfig>
EOF
# Pre-generate the cache (fontconfig >= 2.13 understands --sysroot). If this
# fails, fontconfig simply rescans the fonts at startup.
mkdir -p "$ROOT/var/cache/fontconfig"
if ! FONTCONFIG_FILE="$ROOT/etc/fonts/fonts.conf" fc-cache --sysroot="$ROOT" -f >/dev/null 2>&1; then
  echo "fc-cache --sysroot failed; skipping cache" >&2
  rm -rf "$ROOT/var/cache/fontconfig"/*
fi

# ---------------------------------------------------------------- theme assets
# Catppuccin Mocha everywhere: official ports for labwc (openbox theme),
# foot, fuzzel and the cursors; Papirus-Dark app icons for the launcher.
log "Catppuccin theme, cursors, icons, wallpaper"
ICONS="$ROOT/usr/share/icons"
mkdir -p "$ICONS/default" "$ICONS/Papirus-Dark/64x64/apps"
unzip -o -q "$DL/catppuccin-mocha-dark-cursors-$CTP_CURSOR_VER.zip" \
  'catppuccin-mocha-dark-cursors/index.theme' 'catppuccin-mocha-dark-cursors/cursors/*' -d "$ICONS"
printf '[Icon Theme]\nName=Default\nInherits=catppuccin-mocha-dark-cursors\n' > "$ICONS/default/index.theme"
cp "$DL"/papirus/*.svg "$ICONS/Papirus-Dark/64x64/apps/"
cat > "$ICONS/Papirus-Dark/index.theme" <<'EOF'
[Icon Theme]
Name=Papirus-Dark
Comment=Papirus icon theme, dark (application icons only)
Inherits=hicolor
Directories=64x64/apps

[64x64/apps]
Context=Applications
Size=64
MinSize=16
MaxSize=512
Type=Scalable
EOF

THEME="$ROOT/usr/share/themes/Catppuccin-Mocha/openbox-3"
mkdir -p "$THEME"
cp "$DL"/ctp-openbox-mocha/* "$THEME/"

mkdir -p "$ROOT/usr/share/backgrounds"
for w in bluehour city-horizon clouds-2; do
  src="$(ls "$DL"/wall-$w.*)"
  # swaybg is built without gdk-pixbuf: it only reads PNG.
  magick "$src" -define png:compression-level=9 "$ROOT/usr/share/backgrounds/$w.png"
done
ln -sf bluehour.png "$ROOT/usr/share/backgrounds/default.png"

# ---------------------------------------------------------------- labwc config
log "labwc config"
LC="$ROOT/etc/xdg/labwc"
mkdir -p "$LC"
cat > "$LC/rc.xml" <<'EOF'
<?xml version="1.0"?>
<labwc_config>
  <core>
    <decoration>server</decoration>
    <gap>8</gap>
  </core>
  <placement><policy>cascade</policy></placement>
  <theme>
    <name>Catppuccin-Mocha</name>
    <cornerRadius>10</cornerRadius>
    <dropShadows>yes</dropShadows>
    <titlebar>
      <layout>:iconify,max,close</layout>
      <showTitle>yes</showTitle>
    </titlebar>
    <font place="ActiveWindow"><name>Inter Variable</name><size>10</size><weight>bold</weight></font>
    <font place="InactiveWindow"><name>Inter Variable</name><size>10</size><weight>bold</weight></font>
    <font place="MenuHeader"><name>Inter Variable</name><size>10</size><weight>bold</weight></font>
    <font place="MenuItem"><name>Inter Variable</name><size>10</size></font>
    <font place="OnScreenDisplay"><name>Inter Variable</name><size>10</size></font>
  </theme>
  <windowSwitcher preview="yes" outlines="yes">
    <osd show="yes" style="classic" />
    <fields>
      <field content="title" width="100%" />
    </fields>
  </windowSwitcher>
  <keyboard>
    <default />
    <keybind key="A-Escape"><action name="Exit" /></keybind>
    <keybind key="W-Return"><action name="Execute" command="foot" /></keybind>
    <keybind key="W-d"><action name="Execute" command="fuzzel" /></keybind>
    <keybind key="A-F2"><action name="Execute" command="fuzzel" /></keybind>
    <keybind key="W-q"><action name="Close" /></keybind>
    <keybind key="W-Up"><action name="ToggleMaximize" /></keybind>
    <keybind key="W-Left"><action name="SnapToEdge" direction="left" /></keybind>
    <keybind key="W-Right"><action name="SnapToEdge" direction="right" /></keybind>
  </keyboard>
  <mouse>
    <default />
  </mouse>
  <!-- Bare clients like wl-hello never negotiate decorations: give them
       titlebars anyway. -->
  <windowRules>
    <windowRule identifier="*" serverDecoration="yes" />
  </windowRules>
</labwc_config>
EOF
# labwc-specific keys on top of the openbox theme: softer inactive titles,
# a thin border that follows the rounded corners, shadows and roomier menus.
cat > "$LC/themerc-override" <<'EOF'
border.width: 1
window.active.border.color: #45475a
window.inactive.border.color: #313244
window.active.title.bg.color: #181825
window.inactive.title.bg.color: #11111b
window.active.label.text.color: #cdd6f4
window.inactive.label.text.color: #6c7086
window.titlebar.padding.height: 2
window.button.width: 22
window.button.spacing: 2
window.button.hover.bg.corner-radius: 6
window.button.hover.bg.color: #313244
window.active.shadow.size: 48
window.inactive.shadow.size: 28
window.active.shadow.color: #000000d0
window.inactive.shadow.color: #00000090
menu.border.width: 1
menu.border.color: #45475a
menu.items.padding.x: 12
menu.items.padding.y: 6
menu.items.active.bg.color: #89b4fa
menu.items.active.text.color: #11111b
menu.title.text.color: #89b4fa
menu.width.min: 180
osd.bg.color: #1e1e2e
osd.border.color: #89b4fa
osd.border.width: 1
osd.label.text.color: #cdd6f4
osd.window-switcher.style-classic.item.active.bg.color: #313244
osd.window-switcher.style-classic.item.active.border.color: #89b4fa
EOF
cat > "$LC/menu.xml" <<'EOF'
<?xml version="1.0" encoding="UTF-8"?>
<openbox_menu>
  <menu id="root-menu" label="phpkernel">
    <item label="Terminal"><action name="Execute" command="foot" /></item>
    <item label="Applications"><action name="Execute" command="fuzzel" /></item>
    <separator />
    <menu id="wallpaper" label="Wallpaper">
      <item label="Blue hour"><action name="Execute" command="setwall bluehour" /></item>
      <item label="City horizon"><action name="Execute" command="setwall city-horizon" /></item>
      <item label="Clouds"><action name="Execute" command="setwall clouds-2" /></item>
    </menu>
    <item label="Process monitor"><action name="Execute" command="foot -e top" /></item>
    <item label="wl-hello"><action name="Execute" command="wl-hello" /></item>
    <separator />
    <item label="Reconfigure"><action name="Reconfigure" /></item>
    <item label="Log out"><action name="Exit" /></item>
  </menu>
</openbox_menu>
EOF
cat > "$LC/environment" <<'EOF'
XKB_DEFAULT_RULES=evdev
XKB_DEFAULT_MODEL=pc105
XKB_DEFAULT_LAYOUT=us
XCURSOR_THEME=catppuccin-mocha-dark-cursors
XCURSOR_SIZE=24
EOF
cat > "$LC/autostart" <<'EOF'
# labwc runs this with `sh <file>` once the compositor is up.
swaybg -i /usr/share/backgrounds/default.png -m fill &
yambar -c /etc/xdg/yambar/config.yml &
foot &
EOF
cat > "$ROOT/usr/bin/setwall" <<'EOF'
#!/bin/sh
# setwall <name>: switch the wallpaper to /usr/share/backgrounds/<name>.png
[ -f "/usr/share/backgrounds/$1.png" ] || { echo "usage: setwall <name>" >&2; exit 1; }
killall swaybg 2>/dev/null
exec swaybg -i "/usr/share/backgrounds/$1.png" -m fill
EOF
chmod 755 "$ROOT/usr/bin/setwall"

# ---------------------------------------------------------------- panel
# A floating Catppuccin bar: launcher button + taskbar on the left, the
# clock in the middle, CPU/memory and a power button on the right.
mkdir -p "$ROOT/etc/xdg/yambar"
cat > "$ROOT/etc/xdg/yambar/config.yml" <<'EOF'
base: &base 1e1e2eff
surface0: &surface0 313244ff
surface1: &surface1 45475aff
text: &text cdd6f4ff
subtext: &subtext a6adc8ff
blue: &blue 89b4faff
mauve: &mauve cba6f7ff
green: &green a6e3a1ff
peach: &peach fab387ff
red: &red f38ba8ff
font: &font Inter Variable:size=10:weight=medium
icons: &icons JetBrainsMono Nerd Font:size=12

bar:
  location: top
  height: 32
  layer: top
  background: 1e1e2ee8
  foreground: *text
  font: *font
  spacing: 6
  margin: 8
  border:
    width: 1
    color: *surface1
    margin: 6
    bottom-margin: 0
  left:
    - label:
        content:
          list:
            spacing: 0
            on-click: fuzzel
            items:
              - string:
                  text: "  󰟆 "
                  font: JetBrainsMono Nerd Font:size=13
                  foreground: *base
                  deco: {background: {color: *mauve}}
              - string:
                  text: "phpkernel  "
                  font: Inter Variable:size=10:weight=bold
                  foreground: *base
                  deco: {background: {color: *mauve}}
    - foreign-toplevel:
        content:
          map:
            conditions:
              activated:
                - string:
                    text: " {app-id} "
                    max: 24
                    foreground: *text
                    deco:
                      stack:
                        - background: {color: *surface0}
                        - underline: {size: 2, color: *blue}
              ~activated:
                - string: {text: " {app-id} ", max: 24, foreground: *subtext}
  center:
    - clock:
        time-format: "%H:%M"
        date-format: "%a %d %b"
        content:
          - string: {text: "󰃭 ", font: *icons, foreground: *blue}
          - string: {text: "{date}   "}
          - string: {text: "󰅐 ", font: *icons, foreground: *blue}
          - string: {text: "{time}"}
  right:
    - cpu:
        poll-interval: 2000
        content:
          map:
            conditions:
              id < 0:
                - string: {text: " ", font: *icons, foreground: *green}
                - string: {text: "{cpu}%"}
    - mem:
        poll-interval: 2000
        content:
          - string: {text: "  󰍛 ", font: *icons, foreground: *peach}
          - string: {text: "{used:mb} MB"}
    - label:
        content:
          string:
            text: "  󰐥 "
            font: *icons
            foreground: *red
            on-click: labwc --exit
EOF

# ---------------------------------------------------------------- launcher
mkdir -p "$ROOT/etc/xdg/fuzzel" "$ROOT/usr/share/applications"
{
  cat <<'EOF'
[main]
font=Inter Variable:size=11,JetBrainsMono Nerd Font:size=11
prompt="  "
icon-theme=Papirus-Dark
icons-enabled=yes
terminal=foot -e
lines=6
width=36
horizontal-pad=24
vertical-pad=16
inner-pad=10
line-height=26
layer=overlay

[border]
width=2
radius=14
selection-radius=8

EOF
  cat "$DL/ctp-fuzzel-mocha-blue.ini"
} > "$ROOT/etc/xdg/fuzzel/fuzzel.ini"
sed -e 's/^Name=Foot$/Name=Terminal/' "$DEST/usr/share/applications/foot.desktop" \
  > "$ROOT/usr/share/applications/foot.desktop"
desktop() {  # <file> <name> <exec> <terminal?> <icon> <comment>
  printf '[Desktop Entry]\nType=Application\nName=%s\nComment=%s\nExec=%s\nTerminal=%s\nIcon=%s\n' \
    "$2" "$6" "$3" "$4" "$5" > "$ROOT/usr/share/applications/$1.desktop"
}
desktop wl-hello "wl-hello" wl-hello false preferences-desktop-display "Wayland test client"
desktop top "Process Monitor" top true utilities-system-monitor "Running processes (top)"
desktop vi "Text Editor" vi true vim "Edit text files (vi)"
desktop glmark2 "glmark2" "foot -H glmark2-es2-wayland" false applications-games "OpenGL ES 2.0 benchmark (llvmpipe)"
desktop glmark2-gl "glmark2 (desktop GL)" "foot -H glmark2-wayland" false applications-games "OpenGL 2.1 benchmark (llvmpipe)"
desktop eglgears "Gears" eglgears_wayland false applications-games "EGL gears with FPS counter"
desktop vkcube "Vulkan Cube" "vkcube --wsi wayland" false applications-games "Vulkan spinning cube (lavapipe)"
desktop dmesg "Kernel Log" "sh -c 'dmesg | less'" true utilities-log-viewer "Kernel messages"

# ---------------------------------------------------------------- fastfetch
# The PHP OS logo (userspace/fastfetch-logo.txt): "@" (the php letters) in
# white, the elephant-blue ellipse in Catppuccin lavender.
mkdir -p "$ROOT/usr/share/fastfetch/logos" "$ROOT/etc/xdg/fastfetch"
sed -e 's/@\+/$2&$1/g' -e 's/^/$1/' "$K/userspace/fastfetch-logo.txt" \
  > "$ROOT/usr/share/fastfetch/logos/phpos.txt"
cat > "$ROOT/etc/xdg/fastfetch/config.jsonc" <<'EOF'
{
  "logo": {
    "type": "file",
    "source": "/usr/share/fastfetch/logos/phpos.txt",
    "color": { "1": "38;2;180;190;254", "2": "38;2;255;255;255" },
    "padding": { "top": 1, "right": 3 }
  },
  "display": {
    "separator": "  ",
    "color": { "keys": "38;2;180;190;254", "title": "38;2;203;166;247" }
  },
  "modules": [
    "title", "separator", "os", "kernel", "uptime", "packages", "shell",
    "display", "wm", "theme", "icons", "font", "cursor", "terminal",
    "terminalfont", "cpu", "gpu", "memory", "swap", "disk", "locale",
    "break", "colors"
  ]
}
EOF

# ---------------------------------------------------------------- foot config
mkdir -p "$ROOT/etc/xdg/foot"
cp "$DL/ctp-foot-mocha.ini" "$ROOT/etc/xdg/foot/catppuccin-mocha.ini"
cat > "$ROOT/etc/xdg/foot/foot.ini" <<'EOF'
# No terminfo database is shipped: claim xterm, which busybox and most
# programs handle with their built-in ANSI defaults.
term=xterm-256color
include=/etc/xdg/foot/catppuccin-mocha.ini
font=JetBrainsMono Nerd Font:size=10.5
pad=14x12 center
initial-window-size-chars=96x28

[colors-dark]
alpha=0.94

[cursor]
style=beam
blink=yes

[mouse]
hide-when-typing=yes

[scrollback]
lines=2000

[tweak]
# foot's fast scrolling ftruncates a 512 MiB memfd and punches holes in it;
# ramfs files aren't sparse, so use plain buffers.
max-shm-pool-size-mb=0
EOF
# foot needs a UTF-8 locale; glibc's C.UTF-8 is a small locale directory.
mkdir -p "$ROOT/usr/lib/locale"
cp -a /usr/lib/locale/C.utf8 "$ROOT/usr/lib/locale/"

# ---------------------------------------------------------------- libinput quirks
# libinput's quirks_init_subsystem() failing is NOT fatal (libinput logs
# "Failed to load the device quirks" and carries on), but a tiny set of
# generic quirk files keeps it quiet and keeps keyboard/mouse defaults sane.
log "libinput quirks (generic only)"
mkdir -p "$ROOT/usr/share/libinput"
for q in 10-generic-keyboard.quirks 10-generic-mouse.quirks 10-generic-trackball.quirks; do
  [[ -f /usr/share/libinput/$q ]] && cp "/usr/share/libinput/$q" "$ROOT/usr/share/libinput/"
done

# ---------------------------------------------------------------- verify
log "Verifying dynamic resolution from wl-root alone"
for b in "${BINS[@]}"; do
  out="$(env -i LD_LIBRARY_PATH="$ROOT/usr/lib" "$ROOT/usr/lib/ld-linux-x86-64.so.2" \
         --inhibit-cache --list "$ROOT/usr/bin/$b")"
  if grep -q "not found" <<<"$out"; then echo "$out" >&2; die "$b has unresolved libs"; fi
  if grep -E '=> /' <<<"$out" | grep -v "=> $ROOT/usr/lib/" >&2; then
    die "$b resolves libs outside wl-root"
  fi
done
echo "all libraries resolve inside wl-root" >&2

# ---------------------------------------------------------------- host smoke test
if [[ "${SKIP_HOST_TEST:-0}" != 1 ]]; then
  log "Host smoke test: headless labwc + wl-hello"
  RT="$(mktemp -d "$WB/rt.XXXXXX")"
  chmod 700 "$RT"
  # wl-hello must run against the compositor's socket; labwc runs autostart
  # with sh, which picks wl-hello from PATH.
  set +e
  env -i PATH="$ROOT/usr/bin:/usr/bin:/bin" HOME="$RT" XDG_RUNTIME_DIR="$RT" \
    XDG_CONFIG_DIRS="$ROOT/etc/xdg" XDG_CONFIG_HOME="$RT/nonexistent" \
    FONTCONFIG_FILE="$ROOT/etc/fonts/fonts.conf" FONTCONFIG_SYSROOT="$ROOT" \
    XKB_CONFIG_ROOT="$ROOT/usr/share/xkeyboard-config-2" LIBINPUT_QUIRKS_DIR="$ROOT/usr/share/libinput" \
    XCURSOR_PATH="$ROOT/usr/share/icons" LD_LIBRARY_PATH="$ROOT/usr/lib" \
    WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_HEADLESS_OUTPUTS=1 LIBSEAT_BACKEND=noop \
    timeout 8 "$ROOT/usr/lib/ld-linux-x86-64.so.2" "$ROOT/usr/bin/labwc" -d \
    > "$WB/host-test.log" 2>&1
  rc=$?
  set -e
  echo "labwc exit code: $rc (124 = killed by timeout, expected)" >&2
  grep -E "wl-hello:" "$WB/host-test.log" | head -n 12 >&2 || true
  rm -rf "$RT"
  if ! grep -q "wl-hello: frame 5" "$WB/host-test.log"; then
    echo "host smoke test did not reach frame 5; see $WB/host-test.log" >&2
  fi
fi

# ---------------------------------------------------------------- report
log "Summary"
echo "entries: $(find "$ROOT" | wc -l)"
echo "size:    $(du -sh --apparent-size "$ROOT" | cut -f1)"
stat -c '%s %n' "$ROOT"/usr/lib/* "$ROOT"/usr/bin/* | sort -rn |
  awk -v r="$ROOT/" '{ sub(r, "", $2); printf "%9.1f KiB  %s\n", $1/1024, $2 }'
