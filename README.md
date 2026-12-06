# Net Warden (`net-warden`)

Ứng dụng giám sát, quản lý dữ liệu mạng gia đình và gửi báo cáo hàng ngày, được thiết kế cho **OpenWrt Router** + **Synology NAS**, viết bằng **Rust** (Interactive TUI + CLI + HTTP Collector) kết hợp với **OpenWrt Agent** (`.ipk` package).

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
│       └── release.yml             # CI build binary macOS/Linux & package OpenWrt .ipk
├── openwrt/
│   ├── Makefile                    # Makefile chuẩn OpenWrt SDK
│   ├── build-ipk.sh                # Script đóng gói net-warden-agent_*.ipk độc lập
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
    ├── storage.rs                  # Lưu snapshot theo ngày lên NAS, SQLite state & dọn dẹp >30 ngày
    ├── collector.rs                # Axum HTTP Collector (/api/v1/ingest, /health) & watchdog nền
    ├── ai.rs                       # Client AI Summary (Gemini, OpenAI, Anthropic, Ollama)
    ├── templates.rs                # Template HTML Email responsive cho Daily Report & Alert
    ├── email.rs                    # Gửi email SMTP (lettre)
    ├── alert.rs                    # Quản lý Alert với cơ chế cooldown chống spam
    ├── report.rs                   # Tổng hợp Daily Report, gọi cleanup & gửi email
    └── tui/
        ├── mod.rs                  # Khởi tạo terminal & vòng lặp sự kiện (ratatui/crossterm)
        ├── app.rs                  # State, lọc tìm kiếm, đánh dấu thiết bị tin cậy
        └── ui.rs                   # Giao diện 5 tabs (Overview, Devices, Reports, Alerts, Settings)
```

---

## 2. Các tính năng chính

### A. OpenWrt Agent (`net-warden-agent`)
- **Đóng gói chuẩn OpenWrt (`.ipk`)**: Cài đặt qua `opkg install`, tự động kích hoạt và chạy nền.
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
- **AI Summary**: Tích hợp **Gemini**, **OpenAI**, **Anthropic**, hoặc **Ollama** local để tóm tắt tình hình mạng bằng tiếng Việt hoặc tiếng Anh (thiết bị mới theo VLAN, độ an toàn, sức khoẻ router, kết quả dọn dẹp NAS). Nếu AI API gặp lỗi, report vẫn được tạo và gửi kèm thông báo fallback.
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
Chạy `net-warden` (hoặc `net-warden tui`) để mở giao diện terminal tương tác với 5 tabs:
1. **Overview**: Trạng thái NAS/Agent, sức khoẻ Router, bảng VLAN và danh sách thiết bị mới trong 24h.
2. **Devices & VLANs**: Danh sách toàn bộ thiết bị, lọc tìm kiếm (`/`), đánh dấu tin cậy (`t`).
3. **Reports & History**: Danh sách dữ liệu theo ngày trên NAS, danh sách HTML report đã lưu, kích hoạt tạo report (`g`) hoặc dọn dẹp NAS (`c`).
4. **Alerts**: Lịch sử các cảnh báo đã kích hoạt và trạng thái gửi email.
5. **Settings**: Xem cấu hình hiện tại và kiểm tra nhanh Email (`e`) hoặc AI (`a`).

**Các lệnh CLI hỗ trợ tự động hoá:**
- `net-warden serve`: Chạy HTTP Collector, watchdog giám sát lỗi và scheduler tự tạo Daily Report theo giờ cấu hình (`daily_time`).
- `net-warden report [--no-email]`: Tạo Daily Report ngay lập tức + chạy cleanup `> retention_days`.
- `net-warden cleanup [--days 30]`: Dọn dẹp thư mục dữ liệu cũ trên NAS.
- `net-warden test-email` / `net-warden test-ai`: Kiểm tra cấu hình SMTP và AI.
- `net-warden config init|path|show`: Khởi tạo, xem đường dẫn hoặc in cấu hình (đã ẩn secrets).

---

## 3. Cài đặt & Sử dụng

### Cài đặt CLI (Homebrew hoặc Cargo)
```bash
# Build từ source
cargo build --release

# Hoặc cài & chạy service qua Homebrew (sau khi publish tap)
brew install quangkhaidam93/tap/net-warden
brew services start net-warden
```

### Cấu hình (`config.toml`)
Chạy wizard khởi tạo:
```bash
net-warden config init
```
File cấu hình được lưu với quyền `0600` tại `~/.config/net-warden/config.toml` (hoặc `~/Library/Application Support/net-warden/config.toml` trên macOS). Có thể override secrets bằng biến môi trường:
- `NET_WARDEN_AGENT_TOKEN`
- `NET_WARDEN_SMTP_PASS`
- `NET_WARDEN_AI_KEY`
- `NET_WARDEN_CONFIG` (tuỳ chọn đường dẫn file config)

### Cài đặt OpenWrt Agent (`.ipk`)
```bash
# Đóng gói file .ipk
bash openwrt/build-ipk.sh 0.1.0

# Copy và cài đặt lên router OpenWrt
scp openwrt/dist/net-warden-agent_0.1.0-1_all.ipk root@192.168.1.1:/tmp/
ssh root@192.168.1.1 "opkg install /tmp/net-warden-agent_0.1.0-1_all.ipk"
```
Sau đó chỉnh `collector_url` và `auth_token` trong `/etc/config/net-warden` trên router rồi chạy:
```sh
/etc/init.d/net-warden-agent restart
```
