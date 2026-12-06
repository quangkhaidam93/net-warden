# Net Warden (`net-warden`)

Ứng dụng giám sát, quản lý dữ liệu mạng gia đình và gửi báo cáo hàng ngày, được thiết kế cho **OpenWrt Router** + **Synology NAS**, viết bằng **Rust** (Interactive TUI + CLI + HTTP Collector) kết hợp với **OpenWrt Agent** (`.apk` cho OpenWrt 24.10+/25.12 và `.ipk` cho `opkg`).

---

## 1. Cấu trúc dự án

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
│   ├── build-apk.sh                # Script đóng gói net-warden-agent-*.apk (apk-tools v3)
│   └── files/
│       ├── net-warden-agent.sh     # Script thu thập dữ liệu mạng (POSIX sh/ash)
│       ├── net-warden.init         # procd init script (/etc/init.d/net-warden-agent)
│       └── net-warden.config       # Cấu hình UCI (/etc/config/net-warden)
└── src/
    ├── main.rs                     # Entry point & điều phối CLI subcommands
    ├── cli.rs                      # Định nghĩa tham số dòng lệnh (clap)
    ├── config.rs                   # Đọc/ghi config.toml & override từ biến môi trường
    ├── models.rs                   # Data models (AgentPayload, Device, VLAN, Alert, Report)
    ├── oui.rs                      # Chuẩn hoá MAC & tra cứu nhà sản xuất (OUI)
    ├── nas_nfs.rs                  # Tìm kiếm Synology NAS trên LAN, liệt kê & mount NFS
    ├── storage.rs                  # Lưu snapshot theo ngày lên NAS, SQLite state & dọn dẹp >30 ngày
    ├── collector.rs                # Axum HTTP Collector (/api/v1/ingest, /health) & watchdog nền
    ├── ai.rs                       # Client AI Summary (Gemini, OpenAI, Anthropic, Ollama)
    ├── templates.rs                # Template HTML Email responsive cho Daily Report & Alert
    ├── email.rs                    # Gửi email SMTP (lettre)
    ├── alert.rs                    # Quản lý Alert với cơ chế cooldown chống spam
    ├── report.rs                   # Tổng hợp Daily Report, gọi cleanup & gửi email
    └── tui/
        ├── mod.rs                  # Khởi tạo terminal & vòng lặp sự kiện (ratatui/crossterm)
        ├── app.rs                  # State, lọc tìm kiếm, đánh dấu thiết bị tin cậy, xem theo ngày
        └── ui.rs                   # Giao diện 5 tabs (Overview, Devices, Reports, Alerts, Settings)
```

---

## 2. Các tính năng chính

### A. OpenWrt Agent (`net-warden-agent`)
- **Đóng gói chuẩn OpenWrt**: Hỗ trợ cả **`.apk`** (`apk-tools` v3 dùng `apk mkpkg` cho OpenWrt mới) và **`.ipk`** (`opkg` cho OpenWrt cũ).
- **Tự khởi động & tự phục hồi**: Dùng `procd` (`procd_set_param respawn 3600 5 0`) để tự chạy khi OpenWrt khởi động và tự restart nếu tiến trình gặp lỗi.
- **Thu thập dữ liệu toàn diện**:
  - **Router & System**: Hostname, phiên bản OpenWrt, Uptime, CPU Load (`1m/5m/15m`), RAM, dung lượng `/tmp`.
  - **WAN**: Trạng thái `up/down`, IP WAN, Gateway, độ trễ ping (`latency_ms`).
  - **VLAN / Interfaces**: Tên interface/VLAN, VLAN ID, Subnet CIDR, trạng thái `up/down`, lưu lượng `rx_bytes` / `tx_bytes`.
  - **Thiết bị kết nối**: Kết hợp bảng ARP (`ip -4 neigh show`) và DHCP leases (`/tmp/dhcp.leases`) để lấy MAC, IP, Hostname, trạng thái và phân loại theo từng VLAN.
  - **Wi-Fi Clients**: Đọc qua `iwinfo` (SSID, băng tần 2.4GHz/5GHz, cường độ tín hiệu `signal_dbm`, `noise_dbm`).
- **Offline Buffer**: Khi Collector tạm thời mất kết nối, snapshot được lưu tạm vào `/tmp/net-warden-buffer` (RAM) và tự động gửi bù khi có kết nối trở lại.

### B. Collector & Lưu trữ Synology NAS (`net-warden serve`)
- **HTTP Collector (`axum`)**: Nhận JSON payload qua `POST /api/v1/ingest` (xác thực qua header `X-Agent-Token`) và kiểm tra sức khoẻ qua `GET /health`.
- **Synology NAS NFS Wizard (`net-warden nas-wizard`)**: Tự động quét mạng LAN (cổng `2049`, `5000`), liệt kê thư mục NFS đang export (`showmount -e`) và mount vào máy Linux/macOS, hoặc dùng `mode = "local"` cho thư mục đã mount/bind-mount sẵn.
- **Lưu trữ dữ liệu theo ngày trên Synology NAS**:
  ```text
  <nas_path>/
  ├── data/
  │   └── YYYY-MM-DD/
  │       └── snapshots/
  │           └── HH-MM-SS.json
  ├── reports/
  │   └── YYYY-MM-DD.html
  └── state/
      └── net-warden.db               # SQLite lưu known_devices, vlans, alerts, agent_state
  ```
- **Tự động dọn dẹp (> 30 ngày)**: Khi tạo Daily Report (hoặc chạy `net-warden cleanup`), tự động xoá các thư mục ngày trong `data/` cũ hơn `retention_days` (mặc định `30` ngày) và ghi nhận dung lượng đã giải phóng.

### C. Daily Report HTML & AI Summary
- **Phát hiện thiết bị mới theo từng VLAN**: So sánh thiết bị mới xuất hiện trong 24h với danh sách đã biết (`known_devices`), tra cứu nhà sản xuất qua OUI (`src/oui.rs`) và phân biệt MAC ngẫu nhiên (Private/Randomized MAC).
- **AI Summary**: Tích hợp **Gemini**, **OpenAI**, **Anthropic**, hoặc **Ollama** local để tóm tắt tình hình mạng bằng tiếng Việt hoặc tiếng Anh. Nếu AI API gặp lỗi, report vẫn được tạo và gửi kèm thông báo fallback.
- **HTML Email Template**: Thiết kế responsive với inline CSS gồm: Header + Status badge (`HEALTHY` / `ATTENTION` / `CRITICAL`), AI Summary Card, 4 KPI Cards, bảng thiết bị mới theo từng VLAN, bảng tổng quan VLAN, thông số Router & lịch sử Alert 24h.

### D. Hệ thống Alert tức thời
Mọi cảnh báo đều được lưu vào SQLite và gửi HTML Email ngay lập tức (có **cooldown** mặc định `30` phút cho cùng một `alert_key` để tránh spam):
- `CRITICAL`: OpenWrt Agent mất kết nối quá `heartbeat_timeout_secs` (mặc định `300s`).
- `CRITICAL`: Synology NAS bị ngắt kết nối hoặc không ghi được dữ liệu (`check_nas_writable`).
- `CRITICAL`: WAN hoặc một VLAN interface chuyển trạng thái `DOWN`.
- `WARNING`: Router reboot bất thường (uptime giảm đột ngột).
- `WARNING`: CPU load hoặc RAM router vượt ngưỡng cấu hình (`cpu_load_threshold`, `mem_used_pct_threshold`).
- `WARNING`: Phát hiện thiết bị lạ xuất hiện trong các VLAN nhạy cảm (`alert_on_new_vlans`).
- `WARNING`: Lỗi trong quá trình dọn dẹp NAS, tạo report hoặc gửi email report.

### E. Interactive TUI & CLI (`net-warden`)
Chạy `net-warden` (hoặc `net-warden tui`) để mở giao diện terminal tương tác với 5 tabs (chuyển tab bằng `Tab`, `Shift+Tab` hoặc phím `1`–`5`):
1. **Overview**: Trạng thái NAS/Agent, sức khoẻ Router, bảng VLAN và danh sách thiết bị mới trong 24h.
2. **Devices & VLANs**: Danh sách toàn bộ thiết bị, lọc tìm kiếm (`/`), đánh dấu tin cậy (`t`).
3. **Reports & History**: Danh sách dữ liệu theo ngày trên NAS, dùng `↑`/`↓` + `Enter` để **xem chi tiết thiết bị & thông số router theo từng ngày**, kích hoạt tạo report (`g`) hoặc dọn dẹp NAS (`c`).
4. **Alerts**: Lịch sử các cảnh báo đã kích hoạt và trạng thái gửi email.
5. **Settings**: Xem cấu hình hiện tại và kiểm tra nhanh Email (`e`) hoặc AI (`a`).

**Các lệnh CLI hỗ trợ:**
- `net-warden serve`: Chạy HTTP Collector, watchdog giám sát lỗi và scheduler tự tạo Daily Report theo giờ cấu hình (`daily_time`).
- `net-warden report [--no-email]`: Tạo Daily Report ngay lập tức + chạy cleanup `> retention_days`.
- `net-warden cleanup [--days 30]`: Dọn dẹp thư mục dữ liệu cũ trên NAS.
- `net-warden nas-wizard`: Wizard tìm kiếm Synology NAS trên LAN, chọn thư mục NFS và mount.
- `net-warden test-nas` / `test-email` / `test-ai`: Kiểm tra kết nối NAS, SMTP và AI.
- `net-warden config init|path|show`: Khởi tạo, xem đường dẫn hoặc in cấu hình (đã ẩn secrets).

---

## 3. Cài đặt & Cập nhật

### A. Collector + TUI trên macOS / Linux (Homebrew)
```bash
# Cài đặt lần đầu
brew tap quangkhaidam93/tap
brew trust quangkhaidam93/tap
brew install net-warden

# Chạy Collector dưới nền
brew services start quangkhaidam93/tap/net-warden

# Cập nhật khi có phiên bản mới
brew update && brew upgrade net-warden
brew services restart quangkhaidam93/tap/net-warden
```

### B. OpenWrt Agent trên Router

#### Trường hợp 1: OpenWrt bản mới dùng `apk` (24.10+ / 25.12+)
```sh
cd /tmp
wget https://github.com/quangkhaidam93/net-warden/releases/download/v0.1.4/net-warden-agent-0.1.4-r1.apk
apk add --allow-untrusted /tmp/net-warden-agent-0.1.4-r1.apk
```

#### Trường hợp 2: OpenWrt dùng `opkg`
```sh
cd /tmp
wget https://github.com/quangkhaidam93/net-warden/releases/download/v0.1.4/net-warden-agent_0.1.4-1_all.ipk
opkg update && opkg install /tmp/net-warden-agent_0.1.4-1_all.ipk
```
*(Nếu chép file từ máy tính sang OpenWrt qua SSH, dùng `scp -O <file> root@192.168.1.1:/tmp/` vì Dropbear trên OpenWrt không có `sftp-server`).*

---

## 4. Hướng dẫn cấu hình chi tiết

### A. Cấu hình Collector & TUI (`config.toml`)
Chạy wizard khởi tạo `net-warden config init`, hoặc xem đường dẫn file config bằng `net-warden config path` (mặc định `~/.config/net-warden/config.toml` hoặc `~/Library/Application Support/net-warden/config.toml` trên macOS, quyền `0600`).

```toml
[collector]
listen_addr = "0.0.0.0:8080"
# Chuỗi bí mật dùng chung với auth_token trên OpenWrt (tạo bằng: openssl rand -hex 24)
agent_token = "change-me-to-a-random-secret"

[storage]
# "local": thư mục cục bộ hoặc đã mount/bind-mount sẵn (Proxmox LXC, macOS Finder SMB/NFS)
# "nfs": mount NFS trực tiếp từ Synology NAS (cấu hình qua `net-warden nas-wizard`)
mode = "local"
nas_path = "/home/user/net-warden-nas"
nfs_host = ""                 # Điền tự động khi dùng mode = "nfs" (VD: "192.168.1.250")
nfs_export = ""               # Điền tự động khi dùng mode = "nfs" (VD: "/volume1/net-warden")
retention_days = 30           # Xoá dữ liệu cũ hơn N ngày khi tạo report
min_free_mb = 1024

[report]
daily_time = "08:00"          # Giờ gửi Daily Report hàng ngày (HH:MM, giờ máy chạy serve)
language = "vi"               # Ngôn ngữ report & AI Summary: "vi" hoặc "en"
cleanup_on_report = true      # Tự động dọn dẹp > retention_days khi tạo report

[alert]
enabled = true
heartbeat_timeout_secs = 300  # Báo CRITICAL nếu không nhận dữ liệu từ OpenWrt quá N giây
cooldown_mins = 30            # Thời gian nghỉ giữa 2 lần gửi cùng 1 loại alert
cpu_load_threshold = 3.0      # Báo WARNING nếu load 1m của router vượt ngưỡng
mem_used_pct_threshold = 90.0 # Báo WARNING nếu RAM router vượt ngưỡng %
alert_on_new_vlans = ["lan", "main"] # Gửi alert ngay khi có thiết bị lạ vào VLAN này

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
provider = "gemini"           # "gemini", "openai", "anthropic", hoặc "ollama"
model = "gemini-2.5-flash"
api_key = "your-api-key"
# base_url = "http://127.0.0.1:11434" # Tuỳ chọn cho Ollama hoặc OpenAI-compatible endpoint
```

**Biến môi trường ghi đè secrets (tuỳ chọn):**
- `NET_WARDEN_AGENT_TOKEN`
- `NET_WARDEN_SMTP_PASS`
- `NET_WARDEN_AI_KEY`
- `NET_WARDEN_CONFIG` (đường dẫn file `config.toml` tuỳ chỉnh)

**Áp dụng sau khi sửa `config.toml`:**
- Nếu chạy bằng Homebrew service: `brew services restart quangkhaidam93/tap/net-warden`
- Nếu chạy trực tiếp `net-warden serve`: dừng (`Ctrl+C`) rồi chạy lại.
- Nếu đang mở TUI: nhấn `q` thoát rồi mở lại `net-warden`.

---

### B. Cấu hình OpenWrt Agent (`/etc/config/net-warden`)

File cấu hình UCI trên router nằm tại `/etc/config/net-warden`:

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

| Tham số UCI (`net-warden.main.*`) | Biến môi trường (khi chạy ngoài OpenWrt) | Mặc định | Ý nghĩa |
| :--- | :--- | :--- | :--- |
| `enabled` | — | `1` | `1` = bật agent, `0` = tắt |
| `collector_url` | `NET_WARDEN_COLLECTOR_URL` | `http://192.168.1.10:8080/api/v1/ingest` | Địa chỉ HTTP Collector (dùng IP LAN thật của máy Collector) |
| `auth_token` | `NET_WARDEN_AGENT_TOKEN` | `change-me-to-a-random-secret` | Khớp với `collector.agent_token` trong `config.toml` |
| `agent_id` | `NET_WARDEN_AGENT_ID` | `openwrt-main` | Tên định danh router gửi về Collector |
| `interval_sec` | `NET_WARDEN_INTERVAL` | `60` | Chu kỳ thu thập & gửi dữ liệu (giây) |
| `ping_target` | `NET_WARDEN_PING_TARGET` | `1.1.1.1` | IP kiểm tra độ trễ WAN (`latency_ms`), để trống nếu không muốn ping |
| `buffer_dir` | `NET_WARDEN_BUFFER_DIR` | `/tmp/net-warden-buffer` | Thư mục RAM lưu tạm khi mất kết nối Collector |
| `max_buffer_files` | `NET_WARDEN_MAX_BUFFER` | `30` | Số lượng snapshot tối đa giữ trong buffer |

**Các lệnh cấu hình & quản lý service trên OpenWrt:**
```sh
# Xem toàn bộ cấu hình hiện tại
uci show net-warden

# Chỉnh sửa cấu hình và lưu lại
uci set net-warden.main.collector_url='http://192.168.1.10:8080/api/v1/ingest'
uci set net-warden.main.auth_token='chuoi-bi-mat-cua-ban'
uci set net-warden.main.interval_sec='60'
uci commit net-warden

# Áp dụng cấu hình mới / quản lý service
/etc/init.d/net-warden-agent restart   # start | stop | restart | enable | disable

# Chạy thu thập thử 1 lần ra JSON (không gửi)
/usr/bin/net-warden-agent --once
```
> **Lưu ý:** Nếu đặt `interval_sec >= 300`, hãy tăng `alert.heartbeat_timeout_secs` trong `config.toml` lên cao hơn (ví dụ `900`) để tránh báo nhầm Alert Agent offline.

---

## 5. Debug & Xử lý lỗi thường gặp

### 1. Kiểm tra OpenWrt Agent có gửi dữ liệu thành công không
- **Kiểm tra buffer trên OpenWrt** (nếu thư mục không tồn tại hoặc rỗng nghĩa là đang gửi thông suốt; nếu có các file `.json` nghĩa là chưa gửi được tới Collector):
  ```sh
  ls -la /tmp/net-warden-buffer 2>/dev/null
  ```
- **Test gửi tay 1 lần bằng `uclient-fetch`** (có sẵn trên OpenWrt, không cần cài `curl`):
  ```sh
  /usr/bin/net-warden-agent --once > /tmp/test.json
  uclient-fetch -T 10 -O - \
    --header="Content-Type: application/json" \
    --header="X-Agent-Token: $(uci -q get net-warden.main.auth_token)" \
    --post-file=/tmp/test.json \
    "$(uci -q get net-warden.main.collector_url)"
  ```
  - Trả về `{"new_devices":...,"status":"accepted"}`: gửi thành công.
  - Trả về `401 Unauthorized`: `auth_token` trên OpenWrt không khớp `collector.agent_token` trong `config.toml`.
- **Kiểm tra trên máy Collector**:
  - Mở `net-warden` TUI: thanh trên cùng hiện `Agent: <tên-router> (<N>s ago)`.
  - Kiểm tra file snapshot trên NAS: `ls -lt <nas_path>/data/$(date +%Y-%m-%d)/snapshots/ | head -n 5`.
  - Xem log Homebrew service: `tail -f "$(brew --prefix)/var/log/net-warden.log" "$(brew --prefix)/var/log/net-warden.err.log"`.

### 2. Lỗi `Failed to send request: Operation not permitted` trên OpenWrt
- Xảy ra khi `collector_url` bị đặt là `http://0.0.0.0:8080/api/v1/ingest`.
- `0.0.0.0` chỉ là `listen_addr` để Collector lắng nghe. Trên OpenWrt phải đặt là **IP LAN thật** của máy chạy `net-warden serve` (xem trên Linux bằng `hostname -I`):
  ```sh
  uci set net-warden.main.collector_url='http://<IP-LAN-COLLECTOR>:8080/api/v1/ingest'
  uci commit net-warden
  /etc/init.d/net-warden-agent restart
  ```

### 3. Lỗi `scp` lên OpenWrt (`ash: /usr/libexec/sftp-server: not found`)
- Dropbear SSH trên OpenWrt không có `sftp-server`. Thêm cờ `-O` (legacy SCP):
  ```bash
  scp -O net-warden-agent-0.1.4-r1.apk root@192.168.1.1:/tmp/
  ```

### 4. Lỗi `mount.nfs: Operation not permitted` khi dùng `net-warden nas-wizard`
- **Trên Synology DSM** (`Control Panel → Shared Folder → Edit → NFS Permissions`): kiểm tra đúng IP/subnet client, quyền `Read/Write`, `Squash: Map all users to admin`, và tích **Allow connections from non-privileged ports** + **Allow users to access mounted subfolders**.
- **Trên Proxmox LXC (unprivileged)**: kiểm tra `systemd-detect-virt`; nếu là `lxc`, kernel sẽ chặn mount NFS bên trong container. Hãy mount NFS trên Proxmox Host rồi bind-mount vào container và dùng `mode = "local"` trong `config.toml`.

### 5. Lỗi `brew upgrade net-warden` báo bản cũ `already installed`
- Chạy `brew update` trước khi upgrade để kéo metadata mới từ `quangkhaidam93/tap`:
  ```bash
  brew update && brew upgrade net-warden
  ```

