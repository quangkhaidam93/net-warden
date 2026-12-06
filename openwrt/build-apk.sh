#!/usr/bin/env bash
set -euo pipefail

# Standalone .apk (v2 tarball) builder for OpenWrt 24.10+ / Snapshot (apk-tools)
VERSION="${1:-0.1.3}"
PKG_VER="${VERSION}-r1"
ARCH="noarch"
PKG_NAME="net-warden-agent"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
OUT_DIR="${SCRIPT_DIR}/dist"
WORK_DIR="$(mktemp -d)"

trap 'rm -rf "$WORK_DIR"' EXIT

mkdir -p "$OUT_DIR"
mkdir -p "$WORK_DIR/control" "$WORK_DIR/data/usr/bin" "$WORK_DIR/data/etc/init.d" "$WORK_DIR/data/etc/config"

cp "$SCRIPT_DIR/files/net-warden-agent.sh" "$WORK_DIR/data/usr/bin/net-warden-agent"
chmod 755 "$WORK_DIR/data/usr/bin/net-warden-agent"

cp "$SCRIPT_DIR/files/net-warden.init" "$WORK_DIR/data/etc/init.d/net-warden-agent"
chmod 755 "$WORK_DIR/data/etc/init.d/net-warden-agent"

cp "$SCRIPT_DIR/files/net-warden.config" "$WORK_DIR/data/etc/config/net-warden"
chmod 600 "$WORK_DIR/data/etc/config/net-warden"

DATA_SIZE=$(du -sk "$WORK_DIR/data" | awk '{print $1 * 1024}')
BUILD_DATE=$(date +%s)

cat > "$WORK_DIR/control/.PKGINFO" <<EOF
pkgname = ${PKG_NAME}
pkgver = ${PKG_VER}
pkgdesc = Net Warden OpenWrt network telemetry agent with procd auto-restart
url = https://github.com/quangkhaidam93/net-warden
builddate = ${BUILD_DATE}
packager = quangkhaidam93
size = ${DATA_SIZE}
arch = ${ARCH}
origin = ${PKG_NAME}
license = MIT
depend = jsonfilter
EOF

cat > "$WORK_DIR/control/.post-install" <<'EOF'
#!/bin/sh
/etc/init.d/net-warden-agent enable
/etc/init.d/net-warden-agent restart
exit 0
EOF
chmod 755 "$WORK_DIR/control/.post-install"

cat > "$WORK_DIR/control/.pre-deinstall" <<'EOF'
#!/bin/sh
/etc/init.d/net-warden-agent stop
/etc/init.d/net-warden-agent disable
exit 0
EOF
chmod 755 "$WORK_DIR/control/.pre-deinstall"

(cd "$WORK_DIR/control" && tar --format=ustar -czf "$WORK_DIR/control.tar.gz" .PKGINFO .post-install .pre-deinstall)
(cd "$WORK_DIR/data" && tar --format=ustar -czf "$WORK_DIR/data.tar.gz" usr etc)

APK_FILE="$OUT_DIR/${PKG_NAME}-${PKG_VER}.apk"
cat "$WORK_DIR/control.tar.gz" "$WORK_DIR/data.tar.gz" > "$APK_FILE"

echo "Built OpenWrt APK package: $APK_FILE"
