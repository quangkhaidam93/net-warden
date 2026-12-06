#!/bin/sh
# Net Warden OpenWrt Agent
# Collects router health, VLANs, ARP/DHCP devices, Wi-Fi clients, and WAN status
# and posts JSON snapshots to the Net Warden Collector.

set -u

load_config() {
	if command -v uci >/dev/null 2>&1; then
		COLLECTOR_URL="$(uci -q get net-warden.main.collector_url || echo 'http://192.168.1.10:8080/api/v1/ingest')"
		AUTH_TOKEN="$(uci -q get net-warden.main.auth_token || echo 'change-me-to-a-random-secret')"
		AGENT_ID="$(uci -q get net-warden.main.agent_id || hostname)"
		INTERVAL_SEC="$(uci -q get net-warden.main.interval_sec || echo '60')"
		PING_TARGET="$(uci -q get net-warden.main.ping_target || echo '1.1.1.1')"
		BUFFER_DIR="$(uci -q get net-warden.main.buffer_dir || echo '/tmp/net-warden-buffer')"
		MAX_BUFFER_FILES="$(uci -q get net-warden.main.max_buffer_files || echo '30')"
	else
		COLLECTOR_URL="${NET_WARDEN_COLLECTOR_URL:-http://127.0.0.1:8080/api/v1/ingest}"
		AUTH_TOKEN="${NET_WARDEN_AGENT_TOKEN:-change-me-to-a-random-secret}"
		AGENT_ID="${NET_WARDEN_AGENT_ID:-openwrt-main}"
		INTERVAL_SEC="${NET_WARDEN_INTERVAL:-60}"
		PING_TARGET="${NET_WARDEN_PING_TARGET:-1.1.1.1}"
		BUFFER_DIR="${NET_WARDEN_BUFFER_DIR:-/tmp/net-warden-buffer}"
		MAX_BUFFER_FILES="${NET_WARDEN_MAX_BUFFER:-30}"
	fi
}

json_escape() {
	printf '%s' "$1" | sed 's/\\/\\\\/g; s/"/\\"/g; s/	/\\t/g' | tr -d '\r\n'
}

collect_system_json() {
	local hostname_val openwrt_ver uptime_secs load_1 load_5 load_15 mem_total mem_free tmp_free
	hostname_val="$(cat /proc/sys/kernel/hostname 2>/dev/null || hostname)"
	openwrt_ver=""
	if [ -f /etc/openwrt_release ]; then
		openwrt_ver="$(. /etc/openwrt_release 2>/dev/null; echo "${DISTRIB_DESCRIPTION:-OpenWrt}")"
	fi
	uptime_secs="$(awk '{printf "%d", $1}' /proc/uptime 2>/dev/null || echo 0)"
	load_1="$(awk '{print $1}' /proc/loadavg 2>/dev/null || echo 0.0)"
	load_5="$(awk '{print $2}' /proc/loadavg 2>/dev/null || echo 0.0)"
	load_15="$(awk '{print $3}' /proc/loadavg 2>/dev/null || echo 0.0)"
	mem_total="$(awk '/MemTotal:/ {print $2}' /proc/meminfo 2>/dev/null || echo 0)"
	mem_free="$(awk '/MemAvailable:/ {print $2}' /proc/meminfo 2>/dev/null || true)"
	[ -z "$mem_free" ] && mem_free="$(awk '/MemFree:/ {print $2}' /proc/meminfo 2>/dev/null || echo 0)"
	tmp_free="$(df -k /tmp 2>/dev/null | awk 'NR==2 {print $4}' || echo 0)"

	printf '{"hostname":"%s","openwrt_version":"%s","uptime_secs":%s,"load_1m":%s,"load_5m":%s,"load_15m":%s,"mem_total_kb":%s,"mem_free_kb":%s,"tmp_free_kb":%s}' \
		"$(json_escape "$hostname_val")" \
		"$(json_escape "$openwrt_ver")" \
		"${uptime_secs:-0}" "${load_1:-0}" "${load_5:-0}" "${load_15:-0}" \
		"${mem_total:-0}" "${mem_free:-0}" "${tmp_free:-0}"
}

collect_wan_json() {
	local wan_up="false" wan_ip="" wan_gw="" latency="null"
	if command -v ubus >/dev/null 2>&1 && command -v jsonfilter >/dev/null 2>&1; then
		local wan_raw
		wan_raw="$(ubus call network.interface.wan status 2>/dev/null || true)"
		if [ -n "$wan_raw" ]; then
			local is_up
			is_up="$(printf '%s' "$wan_raw" | jsonfilter -e '@.up' 2>/dev/null || echo 'false')"
			[ "$is_up" = "true" ] && wan_up="true"
			wan_ip="$(printf '%s' "$wan_raw" | jsonfilter -e '@["ipv4-address"][0].address' 2>/dev/null || true)"
			wan_gw="$(printf '%s' "$wan_raw" | jsonfilter -e '@.route[0].nexthop' 2>/dev/null || true)"
		fi
	fi

	if [ -n "$PING_TARGET" ] && command -v ping >/dev/null 2>&1; then
		local rtt
		rtt="$(ping -c 1 -W 2 "$PING_TARGET" 2>/dev/null | sed -n 's/.*time=\([0-9.]*\).*/\1/p' | head -n 1)"
		[ -n "$rtt" ] && latency="$rtt"
	fi

	printf '{"interface":"wan","up":%s,"ip_address":"%s","gateway":"%s","latency_ms":%s}' \
		"$wan_up" "$(json_escape "$wan_ip")" "$(json_escape "$wan_gw")" "$latency"
}

collect_vlans_json() {
	local first=1
	printf '['
	if command -v ip >/dev/null 2>&1; then
		# Enumerate interfaces with IPv4 addresses (excluding lo)
		ip -o -4 addr show 2>/dev/null | awk '$2 != "lo" {print $2, $4}' | while read -r ifname cidr; do
			[ -z "$ifname" ] && continue
			local up="false" rx=0 tx=0 vlan_id="null" vlan_name="$ifname"
			if [ -f "/sys/class/net/${ifname}/operstate" ]; then
				local st
				st="$(cat "/sys/class/net/${ifname}/operstate" 2>/dev/null || echo down)"
				[ "$st" = "up" ] || [ "$st" = "unknown" ] && up="true"
			fi
			[ -f "/sys/class/net/${ifname}/statistics/rx_bytes" ] && rx="$(cat "/sys/class/net/${ifname}/statistics/rx_bytes" 2>/dev/null || echo 0)"
			[ -f "/sys/class/net/${ifname}/statistics/tx_bytes" ] && tx="$(cat "/sys/class/net/${ifname}/statistics/tx_bytes" 2>/dev/null || echo 0)"

			case "$ifname" in
				*.*)
					local vid="${ifname##*.}"
					case "$vid" in
						''|*[!0-9]*) ;;
						*) vlan_id="$vid" ;;
					esac
					;;
			esac

			# Map common OpenWrt bridge/interface names
			if command -v uci >/dev/null 2>&1; then
				local mapped
				mapped="$(uci show network 2>/dev/null | awk -F'[.=]' -v dev="$ifname" '$3=="device" && $4=="\x27"dev"\x27" {print $2; exit}')"
				[ -n "$mapped" ] && vlan_name="$mapped"
			fi

			if [ "$first" -eq 0 ]; then
				printf ','
			fi
			first=0
			printf '{"name":"%s","vlan_id":%s,"device":"%s","subnet":"%s","up":%s,"rx_bytes":%s,"tx_bytes":%s}' \
				"$(json_escape "$vlan_name")" "$vlan_id" "$(json_escape "$ifname")" "$(json_escape "$cidr")" \
				"$up" "${rx:-0}" "${tx:-0}"
		done
	fi
	printf ']'
}

lookup_dhcp_hostname() {
	local target_mac="$1"
	if [ -f /tmp/dhcp.leases ]; then
		awk -v mac="$target_mac" 'tolower($2) == tolower(mac) && $4 != "*" {print $4; exit}' /tmp/dhcp.leases 2>/dev/null
	fi
}

collect_devices_json() {
	local first=1
	printf '['
	if command -v ip >/dev/null 2>&1; then
		ip -4 neigh show 2>/dev/null | awk '$1 !~ /^127\./ && $0 ~ /lladdr/ {
			ip=$1; dev=""; mac=""; state=$NF;
			for(i=1;i<=NF;i++){
				if($i=="dev") dev=$(i+1);
				if($i=="lladdr") mac=$(i+1);
			}
			if(mac!="" && dev!="lo") print ip, dev, mac, state;
		}' | while read -r ipaddr dev mac state; do
			local host
			host="$(lookup_dhcp_hostname "$mac")"
			if [ "$first" -eq 0 ]; then
				printf ','
			fi
			first=0
			printf '{"mac":"%s","ip":"%s","hostname":"%s","interface":"%s","vlan_name":"%s","state":"%s","source":"arp"}' \
				"$(json_escape "$mac")" "$(json_escape "$ipaddr")" "$(json_escape "$host")" \
				"$(json_escape "$dev")" "$(json_escape "$dev")" "$(json_escape "$state")"
		done
	fi
	printf ']'
}

collect_wifi_json() {
	local first=1
	printf '['
	if command -v iwinfo >/dev/null 2>&1; then
		local ifaces
		ifaces="$(iwinfo 2>/dev/null | awk '/^[a-zA-Z0-9._-]+/ && $0 ~ /ESSID/ {print $1}')"
		for wif in $ifaces; do
			local ssid band
			ssid="$(iwinfo "$wif" info 2>/dev/null | sed -n 's/.*ESSID: "\(.*\)"/\1/p' | head -n 1)"
			band="$(iwinfo "$wif" info 2>/dev/null | awk '/Channel:/ {if($2>14) print "5GHz"; else print "2.4GHz"; exit}')"
			iwinfo "$wif" assoclist 2>/dev/null | awk '
				/^[0-9A-Fa-f]{2}(:[0-9A-Fa-f]{2}){5}/ {
					mac=$1; sig=$2; noise=$5;
					gsub(/[^0-9-]/, "", sig); gsub(/[^0-9-]/, "", noise);
					print mac, (sig==""?0:sig), (noise==""?0:noise);
				}' | while read -r mac sig noise; do
				if [ "$first" -eq 0 ]; then
					printf ','
				fi
				first=0
				printf '{"mac":"%s","ssid":"%s","band":"%s","signal_dbm":%s,"noise_dbm":%s,"rx_bitrate_kbps":0,"tx_bitrate_kbps":0}' \
					"$(json_escape "$mac")" "$(json_escape "$ssid")" "$(json_escape "$band")" "${sig:-0}" "${noise:-0}"
			done
		done
	fi
	printf ']'
}

build_payload() {
	local ts sys_json wan_json vlans_json devs_json wifi_json
	ts="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
	sys_json="$(collect_system_json)"
	wan_json="$(collect_wan_json)"
	vlans_json="$(collect_vlans_json)"
	devs_json="$(collect_devices_json)"
	wifi_json="$(collect_wifi_json)"

	printf '{"agent_id":"%s","timestamp":"%s","system":%s,"wan":%s,"vlans":%s,"devices":%s,"wifi_clients":%s}' \
		"$(json_escape "$AGENT_ID")" "$ts" "$sys_json" "$wan_json" "$vlans_json" "$devs_json" "$wifi_json"
}

post_payload() {
	local payload_file="$1"
	if command -v curl >/dev/null 2>&1; then
		curl -fsS -m 10 \
			-H "Content-Type: application/json" \
			-H "X-Agent-Token: ${AUTH_TOKEN}" \
			--data-binary "@${payload_file}" \
			"$COLLECTOR_URL" >/dev/null 2>&1
		return $?
	elif command -v uclient-fetch >/dev/null 2>&1; then
		uclient-fetch -q -T 10 -O /dev/null \
			--header="Content-Type: application/json" \
			--header="X-Agent-Token: ${AUTH_TOKEN}" \
			--post-file="$payload_file" \
			"$COLLECTOR_URL" 2>/dev/null
		return $?
	else
		logger -t net-warden-agent "Neither curl nor uclient-fetch found" 2>/dev/null || true
		return 1
	fi
}

flush_buffer() {
	[ -d "$BUFFER_DIR" ] || return 0
	for f in "$BUFFER_DIR"/*.json; do
		[ -f "$f" ] || continue
		if post_payload "$f"; then
			rm -f "$f"
		else
			break
		fi
	done
}

buffer_payload() {
	local src="$1"
	mkdir -p "$BUFFER_DIR"
	local count
	count="$(ls -1 "$BUFFER_DIR"/*.json 2>/dev/null | wc -l | tr -d ' ')"
	while [ "$count" -ge "$MAX_BUFFER_FILES" ]; do
		local oldest
		oldest="$(ls -1t "$BUFFER_DIR"/*.json 2>/dev/null | tail -n 1)"
		[ -n "$oldest" ] && rm -f "$oldest" || break
		count=$((count - 1))
	done
	cp "$src" "$BUFFER_DIR/$(date +%s)-$$.json"
}

main_loop() {
	load_config
	local tmp_file="/tmp/net-warden-current.json"
	while true; do
		load_config
		build_payload > "$tmp_file"
		if post_payload "$tmp_file"; then
			flush_buffer
		else
			buffer_payload "$tmp_file"
		fi
		rm -f "$tmp_file"
		sleep "${INTERVAL_SEC:-60}"
	done
}

if [ "${1:-}" = "--once" ]; then
	load_config
	build_payload
	printf '\n'
else
	main_loop
fi
