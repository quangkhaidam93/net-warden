#!/bin/sh
set -eu

# OpenWrt apk-tools v3 package builder using `apk mkpkg`
VERSION="${1:-0.1.4}"
PKG_VER="${VERSION}-r1"
ARCH="noarch"
PKG_NAME="net-warden-agent"
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
OUT_DIR="${SCRIPT_DIR}/dist"
WORK_DIR="$(mktemp -d)"

cleanup() {
    rm -rf "$WORK_DIR"
}
trap cleanup EXIT

if ! command -v apk >/dev/null 2>&1; then
    echo "Error: 'apk' (apk-tools v3) not found. Run inside OpenWrt or 'openwrt/rootfs:x86-64-snapshot' container." >&2
    exit 1
fi

mkdir -p "$OUT_DIR"
mkdir -p "$WORK_DIR/scripts" "$WORK_DIR/data/usr/bin" "$WORK_DIR/data/etc/init.d" "$WORK_DIR/data/etc/config"

cp "$SCRIPT_DIR/files/net-warden-agent.sh" "$WORK_DIR/data/usr/bin/net-warden-agent"
chmod 755 "$WORK_DIR/data/usr/bin/net-warden-agent"

cp "$SCRIPT_DIR/files/net-warden.init" "$WORK_DIR/data/etc/init.d/net-warden-agent"
chmod 755 "$WORK_DIR/data/etc/init.d/net-warden-agent"

cp "$SCRIPT_DIR/files/net-warden.config" "$WORK_DIR/data/etc/config/net-warden"
chmod 600 "$WORK_DIR/data/etc/config/net-warden"

cat > "$WORK_DIR/scripts/post-install" <<'EOF'
#!/bin/sh
/etc/init.d/net-warden-agent enable
/etc/init.d/net-warden-agent restart
exit 0
EOF
chmod 755 "$WORK_DIR/scripts/post-install"

cat > "$WORK_DIR/scripts/pre-deinstall" <<'EOF'
#!/bin/sh
/etc/init.d/net-warden-agent stop
/etc/init.d/net-warden-agent disable
exit 0
EOF
chmod 755 "$WORK_DIR/scripts/pre-deinstall"

APK_FILE="$OUT_DIR/${PKG_NAME}-${PKG_VER}.apk"

apk mkpkg \
    --info "name:${PKG_NAME}" \
    --info "version:${PKG_VER}" \
    --info "description:Net Warden OpenWrt network telemetry agent with procd auto-restart" \
    --info "arch:${ARCH}" \
    --info "origin:${PKG_NAME}" \
    --info "url:https://github.com/quangkhaidam93/net-warden" \
    --info "maintainer:quangkhaidam93" \
    --info "license:MIT" \
    --info "depends:jsonfilter" \
    --script "post-install:$WORK_DIR/scripts/post-install" \
    --script "pre-deinstall:$WORK_DIR/scripts/pre-deinstall" \
    --files "$WORK_DIR/data" \
    --output "$APK_FILE"

echo "Built OpenWrt APK (v3): $APK_FILE"
