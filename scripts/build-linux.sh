#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

VERSION="$(sed -nE 's/^version\s*=\s*"([0-9]+\.[0-9]+\.[0-9]+)"/\1/p' Cargo.toml | head -n1)"
if [[ -z "$VERSION" ]]; then
  echo "无法从 Cargo.toml 读取版本号" >&2
  exit 1
fi

SKIP_BUILD=0
STRICT=0
OFFLINE=0
TARGETS=()

for arg in "$@"; do
  case "$arg" in
    --skip-build) SKIP_BUILD=1 ;;
    --strict) STRICT=1 ;;
    --offline) OFFLINE=1 ;;
    all) TARGETS+=(tar deb rpm appimage pacman flatpak) ;;
    tar|deb|rpm|appimage|pacman|flatpak) TARGETS+=("$arg") ;;
    -h|--help)
      cat <<EOF
用法: $0 [--skip-build] [--strict] [--offline] [all|tar|deb|rpm|appimage|pacman|flatpak ...]
EOF
      exit 0
      ;;
    *)
      echo "未知参数: $arg" >&2
      exit 1
      ;;
  esac
done

if [[ ${#TARGETS[@]} -eq 0 ]]; then
  TARGETS=(tar deb rpm appimage pacman flatpak)
fi

if [[ $SKIP_BUILD -eq 0 ]]; then
  CARGO_ARGS=(build --release --locked --bin audio-sync)
  if [[ $OFFLINE -eq 1 ]]; then
    CARGO_ARGS+=(--offline)
  fi
  echo "==> 构建 release 二进制 (v$VERSION)..."
  cargo "${CARGO_ARGS[@]}"
fi

BIN_PATH="$ROOT_DIR/target/release/audio-sync"
if [[ ! -x "$BIN_PATH" ]]; then
  echo "未找到可执行文件: $BIN_PATH" >&2
  exit 1
fi

DIST_DIR="$ROOT_DIR/dist"
mkdir -p "$DIST_DIR"

APP_ID="io.github.tanggetian.audiosync"
DESKTOP_FILE="$ROOT_DIR/packaging/linux/$APP_ID.desktop"
METAINFO_FILE="$ROOT_DIR/packaging/linux/$APP_ID.metainfo.xml"
ICON_FILE="$ROOT_DIR/assets/app.png"

need_cmd() {
  local cmd="$1"
  if command -v "$cmd" >/dev/null 2>&1; then
    return 0
  fi
  if [[ $STRICT -eq 1 ]]; then
    echo "缺少必需打包工具: $cmd" >&2
    exit 1
  fi
  echo "--> 跳过（未找到工具 $cmd）"
  return 1
}

build_tar() {
  echo "==> 打包 tar.gz..."
  local stage
  stage="$(mktemp -d)"
  trap 'rm -rf "$stage"' RETURN
  local pkg_dir="$stage/audio-sync-v$VERSION-linux-x86_64"
  mkdir -p "$pkg_dir"
  cp "$BIN_PATH" "$pkg_dir/audio-sync"
  chmod 755 "$pkg_dir/audio-sync"
  cp "$DESKTOP_FILE" "$pkg_dir/$APP_ID.desktop"
  cp "$ICON_FILE" "$pkg_dir/$APP_ID.png"
  cp "$ROOT_DIR/LICENSE" "$ROOT_DIR/LICENSE.zh-CN" "$ROOT_DIR/README.md" "$ROOT_DIR/README.zh-CN.md" "$pkg_dir/"
  # GPL-3.0 全文（LICENSE 中引用的 docs/GPL-3.0.*）随包附带
  mkdir -p "$pkg_dir/docs"
  cp "$ROOT_DIR/docs/GPL-3.0.en.txt" "$ROOT_DIR/docs/GPL-3.0.zh-CN.txt" "$pkg_dir/docs/"
  # 写入便携包安装脚本（展开 APP_ID 变量，PREFIX 延迟到运行时求值）
  cat >"$pkg_dir/install.sh" <<EOF
#!/usr/bin/env bash
set -euo pipefail
PREFIX="\${1:-\$HOME/.local}"
install -Dm755 audio-sync "\$PREFIX/bin/audio-sync"
install -Dm644 $APP_ID.desktop "\$PREFIX/share/applications/$APP_ID.desktop"
install -Dm644 $APP_ID.png "\$PREFIX/share/icons/hicolor/256x256/apps/$APP_ID.png"
echo "已安装到 \$PREFIX"
EOF
  chmod 755 "$pkg_dir/install.sh"
  tar -C "$stage" -czf "$DIST_DIR/audio-sync-v$VERSION-linux-x86_64.tar.gz" "audio-sync-v$VERSION-linux-x86_64"
}

build_deb() {
  need_cmd dpkg-deb || return 0
  echo "==> 打包 .deb..."
  local stage
  stage="$(mktemp -d)"
  trap 'rm -rf "$stage"' RETURN
  mkdir -p "$stage/DEBIAN" \
    "$stage/usr/bin" \
    "$stage/usr/share/applications" \
    "$stage/usr/share/icons/hicolor/256x256/apps" \
    "$stage/usr/share/metainfo" \
    "$stage/usr/share/doc/audio-sync"
  # 根目录与 DEBIAN 目录统一 755，避免 mktemp 默认 700 带进 deb 归档
  chmod 755 "$stage" "$stage/DEBIAN"
  install -Dm755 "$BIN_PATH" "$stage/usr/bin/audio-sync"
  install -Dm644 "$DESKTOP_FILE" "$stage/usr/share/applications/$APP_ID.desktop"
  install -Dm644 "$ICON_FILE" "$stage/usr/share/icons/hicolor/256x256/apps/$APP_ID.png"
  install -Dm644 "$METAINFO_FILE" "$stage/usr/share/metainfo/$APP_ID.metainfo.xml"
  install -Dm644 "$ROOT_DIR/LICENSE" "$stage/usr/share/doc/audio-sync/LICENSE"
  install -Dm644 "$ROOT_DIR/LICENSE.zh-CN" "$stage/usr/share/doc/audio-sync/LICENSE.zh-CN"
  install -Dm644 "$ROOT_DIR/docs/GPL-3.0.en.txt" "$stage/usr/share/doc/audio-sync/GPL-3.0.en.txt"
  install -Dm644 "$ROOT_DIR/docs/GPL-3.0.zh-CN.txt" "$stage/usr/share/doc/audio-sync/GPL-3.0.zh-CN.txt"
  cat >"$stage/DEBIAN/control" <<EOF
Package: audio-sync
Version: $VERSION
Section: sound
Priority: optional
Architecture: amd64
Depends: libc6, libpulse0, libasound2 | libasound2t64, libgl1
Maintainer: tanggetian <tanggetian@users.noreply.github.com>
Description: Audio Sync for desktop (LAN Wi-Fi audio sync receiver and source)
 LAN Wi-Fi audio sync desktop app compatible with Android 1.1.x (protocol v2),
 featuring low-latency clock sync, jitter buffering, Opus/PCM/ADPCM codecs,
 and lossless local monitor sync on Linux via PulseAudio / PipeWire.
EOF
  dpkg-deb --build --root-owner-group "$stage" "$DIST_DIR/audio-sync_${VERSION}_amd64.deb"
}

build_rpm() {
  need_cmd rpmbuild || return 0
  echo "==> 打包 .rpm..."
  local top
  top="$(mktemp -d)"
  trap 'rm -rf "$top"' RETURN
  mkdir -p "$top"/{BUILD,RPMS,SOURCES,SPECS,SRPMS}
  cp "$BIN_PATH" "$top/SOURCES/audio-sync"
  cp "$DESKTOP_FILE" "$top/SOURCES/$APP_ID.desktop"
  cp "$ICON_FILE" "$top/SOURCES/$APP_ID.png"
  cp "$METAINFO_FILE" "$top/SOURCES/$APP_ID.metainfo.xml"
  cp "$ROOT_DIR/LICENSE" "$ROOT_DIR/LICENSE.zh-CN" "$top/SOURCES/"
  cp "$ROOT_DIR/docs/GPL-3.0.en.txt" "$ROOT_DIR/docs/GPL-3.0.zh-CN.txt" "$top/SOURCES/"
  rpmbuild -bb \
    --define "_topdir $top" \
    --define "pkg_version $VERSION" \
    "$ROOT_DIR/packaging/linux/rpm/audio-sync.spec"
  cp "$top"/RPMS/x86_64/audio-sync-*.rpm "$DIST_DIR/"
}

build_appimage() {
  need_cmd appimagetool || return 0
  echo "==> 打包 AppImage..."
  local stage
  stage="$(mktemp -d)"
  trap 'rm -rf "$stage"' RETURN
  local appdir="$stage/AppDir"
  mkdir -p "$appdir/usr/bin" \
    "$appdir/usr/share/applications" \
    "$appdir/usr/share/icons/hicolor/256x256/apps" \
    "$appdir/usr/share/metainfo"
  install -Dm755 "$BIN_PATH" "$appdir/usr/bin/audio-sync"
  install -Dm644 "$DESKTOP_FILE" "$appdir/$APP_ID.desktop"
  install -Dm644 "$DESKTOP_FILE" "$appdir/usr/share/applications/$APP_ID.desktop"
  install -Dm644 "$ICON_FILE" "$appdir/$APP_ID.png"
  install -Dm644 "$ICON_FILE" "$appdir/.DirIcon"
  install -Dm644 "$ICON_FILE" "$appdir/usr/share/icons/hicolor/256x256/apps/$APP_ID.png"
  install -Dm644 "$METAINFO_FILE" "$appdir/usr/share/metainfo/$APP_ID.metainfo.xml"
  install -Dm644 "$ROOT_DIR/LICENSE" "$appdir/usr/share/licenses/$APP_ID/LICENSE"
  install -Dm644 "$ROOT_DIR/LICENSE.zh-CN" "$appdir/usr/share/licenses/$APP_ID/LICENSE.zh-CN"
  install -Dm644 "$ROOT_DIR/docs/GPL-3.0.en.txt" "$appdir/usr/share/licenses/$APP_ID/GPL-3.0.en.txt"
  install -Dm644 "$ROOT_DIR/docs/GPL-3.0.zh-CN.txt" "$appdir/usr/share/licenses/$APP_ID/GPL-3.0.zh-CN.txt"
  cat >"$appdir/AppRun" <<'EOF'
#!/usr/bin/env bash
HERE="$(dirname "$(readlink -f "${0}")")"
exec "$HERE/usr/bin/audio-sync" "$@"
EOF
  chmod 755 "$appdir/AppRun"
  ARCH=x86_64 appimagetool --appimage-extract-and-run "$appdir" "$DIST_DIR/audio-sync-v$VERSION-x86_64.AppImage"
}

build_pacman() {
  need_cmd makepkg || return 0
  if [[ $EUID -eq 0 ]]; then
    echo "makepkg 不能以 root 运行，跳过 pacman 打包"
    return 0
  fi
  echo "==> 打包 Arch pacman (.pkg.tar.zst)..."
  local stage
  stage="$(mktemp -d)"
  trap 'rm -rf "$stage"' RETURN
  cp "$ROOT_DIR/packaging/linux/arch/PKGBUILD" "$stage/PKGBUILD"
  # PKGBUILD 内的 pkgver 与 Cargo.toml 版本保持一致，避免发版时遗漏
  sed -i "s/^pkgver=.*/pkgver=$VERSION/" "$stage/PKGBUILD"
  (
    cd "$stage"
    if [[ $SKIP_BUILD -eq 1 ]]; then
      AUDIO_SYNC_SRC_DIR="$ROOT_DIR" AUDIO_SYNC_SKIP_CARGO_BUILD=1 PKGDEST="$DIST_DIR" makepkg -f -d --noconfirm
    else
      AUDIO_SYNC_SRC_DIR="$ROOT_DIR" PKGDEST="$DIST_DIR" makepkg -f --noconfirm
    fi
  )
}

build_flatpak() {
  need_cmd flatpak-builder || return 0
  need_cmd flatpak || return 0
  echo "==> 打包 Flatpak (.flatpak)..."
  local stage
  stage="$(mktemp -d)"
  trap 'rm -rf "$stage"' RETURN
  flatpak-builder --force-clean --repo="$stage/repo" "$stage/build" \
    "$ROOT_DIR/packaging/linux/flatpak/$APP_ID.yml"
  flatpak build-bundle "$stage/repo" "$DIST_DIR/audio-sync-v$VERSION-x86_64.flatpak" "$APP_ID"
}

for t in "${TARGETS[@]}"; do
  case "$t" in
    tar) build_tar ;;
    deb) build_deb ;;
    rpm) build_rpm ;;
    appimage) build_appimage ;;
    pacman) build_pacman ;;
    flatpak) build_flatpak ;;
  esac
done

echo "==> 打包完成，产物列表："
ls -lh "$DIST_DIR"
