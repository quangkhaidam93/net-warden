/// Normalize a MAC address to uppercase colon-separated format (AA:BB:CC:DD:EE:FF).
pub fn normalize_mac(mac: &str) -> String {
    let hex: String = mac
        .chars()
        .filter(|c| c.is_ascii_hexdigit())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if hex.len() != 12 {
        return mac.trim().to_ascii_uppercase();
    }
    format!(
        "{}:{}:{}:{}:{}:{}",
        &hex[0..2],
        &hex[2..4],
        &hex[4..6],
        &hex[6..8],
        &hex[8..10],
        &hex[10..12]
    )
}

/// Look up vendor name from a MAC address using a built-in OUI prefix table
/// and detect randomized (locally administered) MAC addresses.
pub fn lookup_vendor(mac: &str) -> String {
    let norm = normalize_mac(mac);
    if norm.len() < 8 {
        return "Unknown".to_string();
    }

    let prefix = &norm[0..8];
    for (p, vendor) in OUI_TABLE {
        if *p == prefix {
            return (*vendor).to_string();
        }
    }

    // Check locally administered bit (second hex digit of first byte: 2, 6, A, E)
    if let Some(second_char) = norm.chars().nth(1) {
        if matches!(second_char, '2' | '6' | 'A' | 'E') {
            return "Randomized / Private MAC".to_string();
        }
    }

    "Unknown Vendor".to_string()
}

const OUI_TABLE: &[(&str, &str)] = &[
    ("00:03:93", "Apple"),
    ("00:17:F2", "Apple"),
    ("00:1B:63", "Apple"),
    ("00:25:00", "Apple"),
    ("04:0C:CE", "Apple"),
    ("14:7D:DA", "Apple"),
    ("28:CF:DA", "Apple"),
    ("3C:06:30", "Apple"),
    ("50:ED:3C", "Apple"),
    ("64:B0:A6", "Apple"),
    ("70:56:81", "Apple"),
    ("88:66:5A", "Apple"),
    ("A4:83:E7", "Apple"),
    ("AC:BC:32", "Apple"),
    ("DC:A9:04", "Apple"),
    ("F0:18:98", "Apple"),
    ("00:11:32", "Synology"),
    ("00:11:33", "Synology"),
    ("90:09:D0", "Synology"),
    ("B8:27:EB", "Raspberry Pi"),
    ("DC:A6:32", "Raspberry Pi"),
    ("E4:5F:01", "Raspberry Pi"),
    ("2C:CF:67", "Raspberry Pi"),
    ("24:0A:C4", "Espressif (IoT)"),
    ("30:AE:A4", "Espressif (IoT)"),
    ("7C:DF:A1", "Espressif (IoT)"),
    ("A4:CF:12", "Espressif (IoT)"),
    ("C8:F0:9E", "Espressif (IoT)"),
    ("EC:FA:BC", "Espressif (IoT)"),
    ("00:17:88", "Philips Hue"),
    ("EC:B5:FA", "Philips Hue"),
    ("04:CF:8C", "Xiaomi"),
    ("28:6C:07", "Xiaomi"),
    ("34:CE:00", "Xiaomi"),
    ("50:EC:50", "Xiaomi"),
    ("64:90:C1", "Xiaomi"),
    ("78:11:DC", "Xiaomi"),
    ("54:EF:44", "Aqara / Lumi"),
    ("00:15:5D", "Microsoft Hyper-V"),
    ("00:50:56", "VMware"),
    ("08:00:27", "VirtualBox"),
    ("52:54:00", "QEMU / KVM"),
    ("00:E0:4C", "Realtek"),
    ("00:1B:21", "Intel"),
    ("3C:97:0E", "Intel"),
    ("A4:4C:C8", "Dell"),
    ("00:1A:11", "Google"),
    ("3C:5A:B4", "Google"),
    ("54:60:09", "Google"),
    ("F4:F5:D8", "Google"),
    ("00:16:32", "Samsung"),
    ("34:23:BA", "Samsung"),
    ("50:CC:F8", "Samsung"),
    ("84:25:DB", "Samsung"),
    ("BC:14:EF", "Samsung"),
    ("18:E8:29", "Ubiquiti"),
    ("24:5A:4C", "Ubiquiti"),
    ("74:83:C2", "Ubiquiti"),
    ("B4:FB:E4", "Ubiquiti"),
    ("F0:9F:C2", "Ubiquiti"),
    ("50:C7:BF", "TP-Link"),
    ("60:32:B1", "TP-Link"),
    ("B0:BE:76", "TP-Link"),
    ("E8:48:B8", "TP-Link"),
    ("04:D4:C4", "ASUS"),
    ("1C:87:2C", "ASUS"),
    ("50:46:5D", "ASUS"),
    ("00:04:4B", "NVIDIA"),
    ("48:B0:2D", "NVIDIA"),
    ("00:0C:29", "VMware"),
    ("AC:67:B2", "Espressif (IoT)"),
    ("70:B3:D5", "IEEE Registration"),
];
