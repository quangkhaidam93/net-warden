# Net Warden (`net-warden`)

Ứng dụng giám sát, quản lý dữ liệu mạng gia đình và gửi báo cáo hàng ngày, được thiết kế cho **OpenWrt Router** + **Aruba Instant (IAP)** + **Synology NAS**, viết bằng **Rust** (Interactive TUI + CLI + HTTP Collector) kết hợp với **OpenWrt Agent** (`.apk` cho OpenWrt 24.10+/25.12 và `.ipk` cho `opkg`).

---

## 1. Kiến trúc tổng thể

```text
[Wi-Fi Clients] ──▶ [Aruba Instant IAP]
                          │ (HTTPS :4343 REST API `show clients`)
                          ▼
[Wired Clients] ──▶ [Switch] ──▶ [OpenWrt Router] ──(HTTP POST JSON)──▶ [net-warden serve]
                                  (net-warden-agent)                       │
                                                                           ├─▶ [Synology NAS / Local]
                                                                           ├─▶ [AI Summary API]
                                                                           └─▶ [SMTP HTML Email]
```

---

## 2. Cấu trúc dự án

```text
net-warden/
├── Cargo.toml                      # Khai báo crate & dependencies Rust
├── Dockerfile                      # Chạy Collector trực tiếp trên Synology NAS (Docker)
├── Formula/
│   └── net-warden.rb               # Homebrew Formula (hỗ trợ brew install / upgrade / services)
├── .github/
│   └── workflows/
│       └── release.yml             # CI build binary macOS/Linux & package OpenWrt .ipk / .apk
├── openwrt/
│   ├── Makefile                    # Makefile chuẩn OpenWrt SDK
│   ├── build-ipk.sh                # Script đóng gói net-warden-agent_*.ipk (opkg)
│   ├── build-apk.sh                # Script đóng gói net-warden-agent-*.apk (apk-tools v3 via apk mkpkg)
│   └── files/
│       ├── net-warden-agent.sh     # Script thu thập dữ liệu mạng (POSIX sh/ash)
│       ├── net-warden.init         # procd init script (/etc/init.d/net-warden-agent)
│       └── net-warden.config       # Cấu hình UCI (/etc/config/net-warden)
└── src/
    ├── main.rs                     # Entry point & điều phối CLI subcommands
    ├── cli.rs                      # Định nghĩa tham số dòng lệnh (clap)
    ├── config.rs                   # Đọc/ghi config.toml, giải mã secrets & override từ env
    ├── crypto.rs                   # Mã hoá/giải mã secrets bằng ChaCha20-Poly1305 (enc:v1:...)
    ├── models.rs                   # Data models (AgentPayload, Device, VLAN, Alert, Report)
    ├── oui.rs                      # Chuẩn hoá MAC & tra cứu nhà sản xuất (OUI)
    ├── nas_nfs.rs                  # Tìm kiếm Synology NAS trên LAN, liệt kê & mount NFS
    ├── aruba.rs                    # Aruba Instant (IAP) REST client (login/show clients/logout)
    ├── storage.rs                  # Lưu snapshot theo ngày lên NAS, SQLite state & dọn dẹp >30 ngày
    ├── collector.rs                # Axum HTTP Collector (/api/v1/ingest, /health), Aruba poller & watchdog
    ├── ai.rs                       # Client AI Summary (Gemini, OpenAI, Anthropic, Ollama)
    ├── templates.rs                # Template HTML Email responsive cho Daily Report & Alert
    ├── email.rs                    # Gửi email SMTP (lettre)
    ├── alert.rs                    # Quản lý Alert với cơ chế cooldown chống spam
    ├── report.rs                   # Tổng hợp Daily Report, gọi cleanup & gửi email
    └── tui/
        ├── mod.rs                  # Khởi tạo terminal & vòng lặp sự kiện (ratatui/crossterm)
        ├── app.rs                  # State, lọc thiết bị, xem theo ngày, map VLAN, chỉnh sửa Settings
        └── ui.rs                   # Giao diện 6 tabs (Overview, Devices, Reports, Alerts, Settings, VLAN Map)
```

---

## 3. Các tính năng chính

### A. OpenWrt Agent (`net-warden-agent`)
- **Đóng gói chuẩn OpenWrt**: Hỗ trợ cả **`.apk`** (`apk-tools` v3 dùng `apk mkpkg` cho OpenWrt 24.10+/25.12+) và **`.ipk`** (`opkg` cho OpenWrt cũ).
- **Tự khởi động & tự phục hồi**: Dùng `procd` (`procd_set_param respawn 3600 5 0`) để tự chạy khi OpenWrt khởi động và tự restart nếu tiến trình gặp lỗi.
- **Thu thập dữ liệu toàn diện**:
  - **Router & System**: Hostname, phiên bản OpenWrt, Uptime, CPU Load (`1m/5m/15m`), RAM, dung lượng `/tmp`.
  - **WAN**: Trạng thái `up/down`, IP WAN, Gateway, độ trễ ping (`latency_ms`).
  - **VLAN / Interfaces**: Tên interface gốc (`br-lan`, `eth0.10`, `eth0.20`, ...), VLAN ID, Subnet CIDR, trạng thái `up/down`, lưu lượng `rx_bytes` / `tx_bytes`.
  - **Thiết bị kết nối**: Kết hợp bảng ARP (`ip -4 neigh show`) và DHCP leases (`/tmp/dhcp.leases`) để lấy MAC, IP, Hostname, trạng thái và phân loại theo từng VLAN.
  - **Wi-Fi Clients (trên router nếu có)**: Đọc qua `iwinfo` (SSID, băng tần 2.4GHz/5GHz, cường độ tín hiệu).
- **Offline Buffer**: Khi Collector tạm thời mất kết nối, snapshot được lưu tạm vào `/tmp/net-warden-buffer` (RAM) và tự động gửi bù khi có kết nối trở lại.

### B. Tích hợp Aruba Instant (IAP)
- Khi Wi-Fi được phát bởi **Aruba Instant (IAP)** cắm qua Switch tới OpenWrt, Collector có thể poll định kỳ Aruba REST API (`https://<AP_IP>:4343/rest/login`, `/rest/show-cmd?iap_ip_addr=...&cmd=show%20clients`, `/rest/logout`).
- Hỗ trợ parse bảng `show clients` của Aruba (bao gồm cả `OS X`, tên trống, nhiều AP trong cluster như `AP F1`, `AP G0`) và tự động cập nhật `connection_type` thành `Wi-Fi (<ESSID> · <Band>)` thay vì `Wired`.

### C. Collector, Heartbeat & Lưu trữ Synology NAS (`net-warden serve`)
- **HTTP Collector (`axum`)**: Nhận JSON payload qua `POST /api/v1/ingest` (xác thực `X-Agent-Token`) và kiểm tra sức khoẻ qua `GET /health`.
- **Tự đồng bộ Heartbeat**: Collector ghi nhận `last_seen` theo thời điểm nhận thực tế (`Utc::now()`) để tránh lệch đồng hồ NTP, và tự tính ngưỡng timeout theo `max(heartbeat_timeout_secs, interval_sec * 2 + 60)`.
- **Synology NAS NFS Wizard (`net-warden nas-wizard`)**: Tự động quét mạng LAN (cổng `2049`, `5000`), liệt kê thư mục NFS đang export (`showmount -e`) và mount vào máy Linux/macOS, hoặc dùng `mode = "local"` cho thư mục đã mount/bind-mount sẵn.
- **Lưu trữ dữ liệu theo ngày trên NAS**:
  ```text
  <nas_path>/
  ├── data/
  │   └── YYYY-MM-DD/
  │       └── snapshots/
  │           └── HH-MM-SS.json
  ├── reports/
  │   └── YYYY-MM-DD.html
  └── state/
      └── net-warden.db               # SQLite lưu devices, vlans, wifi_clients, alerts, agent_state
  ```
- **Tự động dọn dẹp (> 30 ngày)**: Khi tạo Daily Report (hoặc chạy `net-warden cleanup`), tự động xoá các thư mục ngày trong `data/` cũ hơn `retention_days` (mặc định `30` ngày).

### D. Daily Report HTML, AI Summary & Alert
- **Phát hiện thiết bị mới theo từng VLAN**: So sánh thiết bị mới xuất hiện trong 24h với `known_devices`, tra cứu nhà sản xuất qua OUI (`src/oui.rs`) và phân biệt MAC ngẫu nhiên (`Randomized / Private MAC`).
- **Mapping tên VLAN (`[vlan_names]`)**: Đổi tên kỹ thuật (`br-lan` → `Home`, `eth0.20` → `IoT`) trong cả TUI, Daily Report HTML, AI Summary và Alert.
- **AI Summary**: Hỗ trợ **Gemini**, **OpenAI**, **Anthropic**, hoặc **Ollama** local (tiếng Việt/Anh). Nếu AI API lỗi, report vẫn gửi bình thường kèm thông báo fallback.
- **HTML Email Template**: Thiết kế responsive inline CSS gồm: Header + Status badge, AI Summary Card, 4 KPI Cards, bảng thiết bị mới theo từng VLAN, bảng tổng quan VLAN, Router Health & lịch sử Alert 24h.
- **Hệ thống Alert tức thời (có cooldown 30 phút)**:
  - `CRITICAL`: Agent mất kết nối quá ngưỡng timeout; NAS không ghi được; WAN hoặc VLAN `DOWN`.
  - `WARNING`: Router reboot bất thường; CPU/RAM vượt ngưỡng; thiết bị lạ vào VLAN nhạy cảm (`alert_on_new_vlans`); lỗi dọn dẹp/AI/email.

### E. Bảo mật & Mã hoá cấu hình (`net-warden config encrypt`)
- Hỗ trợ mã hoá các trường nhạy cảm (`agent_token`, `smtp_password`, `ai.api_key`, `aruba.password`) trong `config.toml` bằng **ChaCha20-Poly1305** (`enc:v1:...`).
- Master key 32-byte lưu riêng tại `.master.key` (quyền `0600`) hoặc qua biến môi trường `NET_WARDEN_MASTER_KEY`.
- Tự động giải mã trong RAM khi chạy và giữ nguyên mã hoá khi lưu từ TUI.

### F. Interactive TUI & CLI (`net-warden`)
Chạy `net-warden` để mở TUI gồm 6 tabs (chuyển nhanh bằng `Tab`, `Shift+Tab`, `1`–`6`, hoặc `S` vào thẳng Settings):
1. **Overview**: Trạng thái NAS/Agent, sức khoẻ Router, bảng VLAN và danh sách thiết bị mới trong 24h.
2. **Devices & VLANs**: Toàn bộ thiết bị, lọc tìm kiếm (`/`), đánh dấu tin cậy (`t`).
3. **Reports & History**: Dữ liệu theo ngày trên NAS, dùng `↑`/`↓` + `Enter` để **xem chi tiết từng ngày**, tạo report (`g`), dọn dẹp NAS (`c`).
4. **Alerts**: Lịch sử cảnh báo và trạng thái gửi email.
5. **Settings (phím tắt `S` hoặc `5`)**: Màn hình chỉnh sửa trực tiếp 25 thông số cấu hình (`Enter`/`Space` để sửa hoặc bật/tắt, `K` để mã hoá toàn bộ secrets), test Email (`e`), test AI (`a`).
6. **VLAN Map (`6`)**: Chọn VLAN thô và gán tên hiển thị tuỳ ý (`Enter`/`e` để sửa, `x` để xoá), tự lưu vào `config.toml`.

**Các lệnh CLI:**
- `net-warden serve`: Chạy HTTP Collector, Aruba poller, watchdog và scheduler Daily Report.
- `net-warden report [--no-email]`: Tạo Daily Report ngay + chạy cleanup `> retention_days`.
- `net-warden cleanup [--days 30]`: Dọn dẹp thư mục dữ liệu cũ trên NAS.
- `net-warden nas-wizard`: Wizard tìm kiếm Synology NAS trên LAN, chọn thư mục NFS và mount.
- `net-warden test-nas` / `test-aruba` / `test-email` / `test-ai`: Kiểm tra nhanh từng kết nối.
- `net-warden config init|path|show|encrypt`: Khởi tạo, xem đường dẫn, in cấu hình (ẩn secrets), hoặc mã hoá secrets.

---

## 4. Cài đặt & Cập nhật

### A. Collector + TUI trên macOS / Linux (Homebrew)
```bash
# Cài đặt lần đầu
brew tap quangkhaidam93/tap
brew trust quangkhaidam93/tap
brew install net-warden

# Chạy Collector dưới nền
brew services start quangkhaidam93/tap/net-warden

# Cập nhật phiên bản mới
brew update && brew upgrade net-warden
brew services restart quangkhaidam93/tap/net-warden
```

### B. OpenWrt Agent trên Router

#### OpenWrt bản mới dùng `apk` (24.10+ / 25.12+)
```sh
cd /tmp
wget https://github.com/quangkhaidam93/net-warden/releases/download/v0.1.5/net-warden-agent-0.1.5-r1.apk
apk add --allow-untrusted /tmp/net-warden-agent-0.1.5-r1.apk
```

#### OpenWrt dùng `opkg`
```sh
cd /tmp
wget https://github.com/quangkhaidam93/net-warden/releases/download/v0.1.5/net-warden-agent_0.1.5-1_all.ipk
opkg update && opkg install /tmp/net-warden-agent_0.1.5-1_all.ipk
```
*(Nếu chép file từ máy tính sang OpenWrt qua SSH, dùng `scp -O <file> root@192.168.1.1:/tmp/` vì Dropbear trên OpenWrt không có `sftp-server`).*

---

## 5. Hướng dẫn cấu hình chi tiết

### A. Cấu hình Collector & TUI (`config.toml`)
Bạn có thể chỉnh trực tiếp ngay trong TUI bằng phím tắt **`S`** (tab **Settings**), chạy `net-warden config init`, hoặc sửa file tại `net-warden config path` (`~/.config/net-warden/config.toml` hoặc `~/Library/Application Support/net-warden/config.toml`, quyền `0600`):

```toml
[collector]
listen_addr = "0.0.0.0:8080"
agent_token = "change-me-to-a-random-secret" # hoặc enc:v1:... sau khi chạy `net-warden config encrypt`

[storage]
mode = "local"                # "local" hoặc "nfs"
nas_path = "/home/user/net-warden-nas"
nfs_host = ""
nfs_export = ""
retention_days = 30
min_free_mb = 1024

[report]
daily_time = "08:00"
language = "vi"               # "vi" hoặc "en"
cleanup_on_report = true

[alert]
enabled = true
heartbeat_timeout_secs = 300
cooldown_mins = 30
cpu_load_threshold = 3.0
mem_used_pct_threshold = 90.0
alert_on_new_vlans = ["lan", "main", "Home"]

[email]
enabled = true
smtp_host = "smtp.gmail.com"
smtp_port = 587
smtp_user = "your-email@gmail.com"
smtp_password = "your-16-char-app-password"
from = "Net Warden <your-email@gmail.com>"
to = ["nhan-bao-cao@gmail.com"]
use_starttls = true

[ai]
enabled = true
provider = "gemini"           # "gemini", "openai", "anthropic", "ollama"
model = "gemini-2.5-flash"
api_key = "your-api-key"

[aruba]
enabled = true
host = "192.168.1.231"        # IP vật lý của Master AP (bật `allow-rest-api` trên Aruba CLI)
port = 4343
username = "admin"
password = "your-aruba-password"
poll_interval_secs = 60
accept_invalid_certs = true

[vlan_names]
br-lan = "Home"
"eth0.20" = "IoT"
```

**Biến môi trường ghi đè secrets / master key:**
- `NET_WARDEN_MASTER_KEY`
- `NET_WARDEN_AGENT_TOKEN`
- `NET_WARDEN_SMTP_PASS`
- `NET_WARDEN_AI_KEY`
- `NET_WARDEN_ARUBA_PASS`
- `NET_WARDEN_CONFIG`

**Áp dụng sau khi sửa cấu hình:**
- Nếu chạy qua Homebrew service: `brew services restart quangkhaidam93/tap/net-warden`
- Nếu chạy trực tiếp `net-warden serve`: dừng (`Ctrl+C`) rồi chạy lại.

---

### B. Cấu hình OpenWrt Agent (`/etc/config/net-warden`)

```sh
config agent 'main'
	option enabled '1'
	option collector_url 'http://192.168.1.10:8080/api/v1/ingest'
	option auth_token 'change-me-to-a-random-secret'
	option agent_id 'openwrt-main'
	option interval_sec '60'
	option ping_target '1.1.1.1'
	option buffer_dir '/tmp/net-warden-buffer'
	option max_buffer_files '30'
```

| Tham số UCI (`net-warden.main.*`) | Biến môi trường (ngoài OpenWrt) | Mặc định | Ý nghĩa |
| :--- | :--- | :--- | :--- |
| `enabled` | — | `1` | `1` = bật agent, `0` = tắt |
| `collector_url` | `NET_WARDEN_COLLECTOR_URL` | `http://192.168.1.10:8080/api/v1/ingest` | Địa chỉ HTTP Collector (dùng IP LAN thật) |
| `auth_token` | `NET_WARDEN_AGENT_TOKEN` | `change-me-to-a-random-secret` | Khớp với `collector.agent_token` |
| `agent_id` | `NET_WARDEN_AGENT_ID` | `openwrt-main` | Tên định danh router |
| `interval_sec` | `NET_WARDEN_INTERVAL` | `60` | Chu kỳ thu thập & gửi dữ liệu (giây) |
| `ping_target` | `NET_WARDEN_PING_TARGET` | `1.1.1.1` | IP kiểm tra độ trễ WAN (`latency_ms`) |
| `buffer_dir` | `NET_WARDEN_BUFFER_DIR` | `/tmp/net-warden-buffer` | Thư mục RAM lưu tạm khi mất kết nối |
| `max_buffer_files` | `NET_WARDEN_MAX_BUFFER` | `30` | Số snapshot tối đa giữ trong buffer |

```sh
uci set net-warden.main.collector_url='http://<IP-LAN-COLLECTOR>:8080/api/v1/ingest'
uci set net-warden.main.auth_token='<AGENT-TOKEN>'
uci set net-warden.main.interval_sec='600'
uci commit net-warden
/etc/init.d/net-warden-agent restart
```

---

## 6. Debug & Xử lý lỗi thường gặp

1. **Kiểm tra Agent gửi dữ liệu thành công chưa:**
   - Kiểm tra buffer trên OpenWrt (rỗng = gửi thông suốt; có file `.json` = lỗi kết nối): `ls -la /tmp/net-warden-buffer 2>/dev/null`
   - Test gửi tay bằng `uclient-fetch` (không cần `curl`):
     ```sh
     /usr/bin/net-warden-agent --once > /tmp/test.json
     uclient-fetch -T 10 -O - \
       --header="Content-Type: application/json" \
       --header="X-Agent-Token: $(uci -q get net-warden.main.auth_token)" \
       --post-file=/tmp/test.json \
       "$(uci -q get net-warden.main.collector_url)"
     ```
   - Kiểm tra trên Collector: mở `net-warden` TUI hoặc xem `<nas_path>/data/$(date +%Y-%m-%d)/snapshots/`.
2. **Lỗi `Failed to send request: Operation not permitted` trên OpenWrt:**
   - Do `collector_url` đang để `0.0.0.0`. Đổi sang IP LAN thật của máy Collector (`hostname -I` trên Linux).
3. **Lỗi `scp` lên OpenWrt (`ash: /usr/libexec/sftp-server: not found`):**
   - Thêm cờ `-O`: `scp -O <file> root@192.168.1.1:/tmp/`.
4. **Lỗi `mount.nfs: Operation not permitted` khi chạy `net-warden nas-wizard`:**
   - Trên Synology DSM: bật `Read/Write`, `Squash: Map all users to admin`, và tích `Allow connections from non-privileged ports`.
   - Nếu chạy trong unprivileged Proxmox LXC (`systemd-detect-virt` ra `lxc`): mount NFS trên Proxmox Host rồi bind-mount vào container và dùng `mode = "local"`.
5. **Aruba IAP báo `Status-code: 7` hoặc `Status-code: 5`:**
   - Bật `allow-rest-api` + `commit apply` trên Aruba CLI (`configure terminal`).
   - Dùng **IP vật lý của Master AP** (không dùng Virtual Controller IP) cho `aruba.host`.
6. **Lỗi `brew upgrade net-warden` báo bản cũ `already installed`:**
   - Chạy `brew update && brew upgrade net-warden`.
