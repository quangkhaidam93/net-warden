#!/usr/bin/env bash
set -euo pipefail

# Standalone .ipk builder for OpenWrt (opkg format: tar.gz outer archive)
VERSION="${1:-0.1.0}"
ARCH="all"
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

cat > "$WORK_DIR/control/control" <<EOF
Package: ${PKG_NAME}
Version: ${VERSION}-1
Architecture: ${ARCH}
Maintainer: quangkhaidam93
Section: net
Priority: optional
Depends: jsonfilter
Description: Net Warden OpenWrt network telemetry agent with procd auto-restart
EOF

cat > "$WORK_DIR/control/conffiles" <<EOF
/etc/config/net-warden
EOF

cat > "$WORK_DIR/control/postinst" <<'EOF'
#!/bin/sh
[ -n "${IPKG_INSTROOT}" ] || {
	/etc/init.d/net-warden-agent enable
	/etc/init.d/net-warden-agent restart
}
exit 0
EOF
chmod 755 "$WORK_DIR/control/postinst"

cat > "$WORK_DIR/control/prerm" <<'EOF'
#!/bin/sh
[ -n "${IPKG_INSTROOT}" ] || {
	/etc/init.d/net-warden-agent stop
	/etc/init.d/net-warden-agent disable
}
exit 0
EOF
chmod 755 "$WORK_DIR/control/prerm"

printf '2.0\n' > "$WORK_DIR/debian-binary"

(cd "$WORK_DIR/control" && tar --format=ustar -czf "$WORK_DIR/control.tar.gz" .)
(cd "$WORK_DIR/data" && tar --format=ustar -czf "$WORK_DIR/data.tar.gz" .)

IPK_FILE="$OUT_DIR/${PKG_NAME}_${VERSION}-1_${ARCH}.ipk"
(cd "$WORK_DIR" && tar --format=ustar -czf "$IPK_FILE" ./debian-binary ./control.tar.gz ./data.tar.gz)

echo "Built OpenWrt package: $IPK_FILE"
