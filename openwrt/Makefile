include $(TOPDIR)/rules.mk

PKG_NAME:=net-warden-agent
PKG_VERSION:=0.1.1
PKG_RELEASE:=1

PKG_MAINTAINER:=quangkhaidam93
PKG_LICENSE:=MIT

include $(INCLUDE_DIR)/package.mk

define Package/net-warden-agent
  SECTION:=net
  CATEGORY:=Network
  TITLE:=Net Warden OpenWrt Network Collector Agent
  PKGARCH:=all
  DEPENDS:=+curl +jsonfilter
endef

define Package/net-warden-agent/description
  Lightweight POSIX shell agent for OpenWrt that collects router health,
  VLAN interfaces, ARP/DHCP devices, Wi-Fi clients, and WAN status, and
  reports snapshots to a Net Warden Collector.
endef

define Package/net-warden-agent/conffiles
/etc/config/net-warden
endef

define Build/Compile
endef

define Package/net-warden-agent/install
	$(INSTALL_DIR) $(1)/usr/bin
	$(INSTALL_BIN) ./files/net-warden-agent.sh $(1)/usr/bin/net-warden-agent

	$(INSTALL_DIR) $(1)/etc/init.d
	$(INSTALL_BIN) ./files/net-warden.init $(1)/etc/init.d/net-warden-agent

	$(INSTALL_DIR) $(1)/etc/config
	$(INSTALL_CONF) ./files/net-warden.config $(1)/etc/config/net-warden
endef

define Package/net-warden-agent/postinst
#!/bin/sh
[ -n "$${IPKG_INSTROOT}" ] || {
	/etc/init.d/net-warden-agent enable
	/etc/init.d/net-warden-agent restart
}
exit 0
endef

define Package/net-warden-agent/prerm
#!/bin/sh
[ -n "$${IPKG_INSTROOT}" ] || {
	/etc/init.d/net-warden-agent stop
	/etc/init.d/net-warden-agent disable
}
exit 0
endef

$(eval $(call BuildPackage,net-warden-agent))
