use crate::config::AppConfig;
use crate::oui::lookup_vendor;
use anyhow::{anyhow, Context, Result};
use std::collections::HashMap;
use std::io::{self, Write};
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::task::JoinSet;

#[derive(Debug, Clone)]
pub struct DiscoveredNas {
    pub ip: String,
    pub hostname: Option<String>,
    pub vendor: Option<String>,
    pub nfs_open: bool,
    pub dsm_open: bool,
}

#[derive(Debug, Clone)]
pub struct NfsExport {
    pub path: String,
    pub allowed_clients: String,
}

/// Detect the local IPv4 address on the active LAN interface without sending packets.
pub fn detect_local_ipv4() -> Option<Ipv4Addr> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("1.1.1.1:80").ok()?;
    match sock.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(v4) if !v4.is_loopback() => Some(v4),
        _ => None,
    }
}

/// Read local ARP table (`arp -a`) to enrich discovered IPs with hostname and vendor (e.g. Synology).
fn read_arp_table() -> HashMap<String, (Option<String>, Option<String>)> {
    let mut map = HashMap::new();
    if let Ok(out) = Command::new("arp").arg("-a").output() {
        let text = String::from_utf8_lossy(&out.stdout);
        for (ip, host, mac) in parse_arp_output(&text) {
            let vendor = mac.map(|m| lookup_vendor(&m));
            map.insert(ip, (host, vendor));
        }
    }
    map
}

pub fn parse_arp_output(text: &str) -> Vec<(String, Option<String>, Option<String>)> {
    let mut out = Vec::new();
    for line in text.lines() {
        // Typical format: "diskstation.local (192.168.1.20) at 00:11:32:aa:bb:cc on en0 ..."
        // or "? (192.168.1.20) at 00:11:32:aa:bb:cc [ether] on eth0"
        let Some(open_paren) = line.find('(') else {
            continue;
        };
        let Some(close_paren) = line[open_paren..].find(')') else {
            continue;
        };
        let ip = line[open_paren + 1..open_paren + close_paren].trim().to_string();
        if ip.parse::<Ipv4Addr>().is_err() {
            continue;
        }
        let host_raw = line[..open_paren].trim();
        let hostname = if host_raw.is_empty() || host_raw == "?" {
            None
        } else {
            Some(host_raw.to_string())
        };
        let mac = line
            .split_whitespace()
            .find(|tok| tok.contains(':') && tok.len() >= 11 && tok.len() <= 17)
            .map(|s| s.to_string());
        out.push((ip, hostname, mac));
    }
    out
}

/// Scan the local /24 subnet concurrently for NFS (2049) and Synology DSM (5000).
pub async fn discover_local_nas() -> Vec<DiscoveredNas> {
    let arp_info = read_arp_table();
    let base_octets = match detect_local_ipv4() {
        Some(ip) => ip.octets(),
        None => return vec![],
    };

    let mut set = JoinSet::new();
    for last in 1u8..=254u8 {
        let ip = Ipv4Addr::new(base_octets[0], base_octets[1], base_octets[2], last);
        set.spawn(async move {
            let nfs_addr = SocketAddr::from((ip, 2049));
            let dsm_addr = SocketAddr::from((ip, 5000));
            let timeout = Duration::from_millis(350);

            let (nfs_res, dsm_res) = tokio::join!(
                tokio::time::timeout(timeout, TcpStream::connect(nfs_addr)),
                tokio::time::timeout(timeout, TcpStream::connect(dsm_addr))
            );
            let nfs_open = matches!(nfs_res, Ok(Ok(_)));
            let dsm_open = matches!(dsm_res, Ok(Ok(_)));

            if nfs_open || dsm_open {
                Some((ip.to_string(), nfs_open, dsm_open))
            } else {
                None
            }
        });
    }

    let mut found = Vec::new();
    while let Some(res) = set.join_next().await {
        if let Ok(Some((ip, nfs_open, dsm_open))) = res {
            let (hostname, vendor) = arp_info.get(&ip).cloned().unwrap_or((None, None));
            found.push(DiscoveredNas {
                ip,
                hostname,
                vendor,
                nfs_open,
                dsm_open,
            });
        }
    }

    // Sort Synology/NFS devices first, then by IP
    found.sort_by(|a, b| {
        let a_syn = a.vendor.as_deref() == Some("Synology") || a.dsm_open;
        let b_syn = b.vendor.as_deref() == Some("Synology") || b.dsm_open;
        b_syn
            .cmp(&a_syn)
            .then_with(|| b.nfs_open.cmp(&a.nfs_open))
            .then_with(|| a.ip.cmp(&b.ip))
    });
    found
}

fn find_showmount_bin() -> &'static str {
    for candidate in ["/sbin/showmount", "/usr/sbin/showmount", "/usr/local/sbin/showmount"] {
        if Path::new(candidate).exists() {
            return candidate;
        }
    }
    "showmount"
}

/// Query NFS exports on a Synology NAS using `showmount -e <host>`.
pub fn list_nfs_exports(host: &str) -> Result<Vec<NfsExport>> {
    let bin = find_showmount_bin();
    let out = Command::new(bin)
        .arg("-e")
        .arg(host)
        .output()
        .with_context(|| format!("Failed to execute `{bin} -e` (is nfs-common / rpcbind installed?)"))?;

    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(anyhow!("showmount -e {host} failed: {}", stderr.trim()));
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    Ok(parse_showmount_output(&stdout))
}

pub fn parse_showmount_output(stdout: &str) -> Vec<NfsExport> {
    let mut exports = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("Exports list on") {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        if let Some(path) = parts.next() {
            if path.starts_with('/') {
                let allowed = parts.collect::<Vec<_>>().join(" ");
                exports.push(NfsExport {
                    path: path.to_string(),
                    allowed_clients: if allowed.is_empty() {
                        "*".to_string()
                    } else {
                        allowed
                    },
                });
            }
        }
    }
    exports
}

pub fn is_mounted(mount_point: &Path) -> bool {
    let Ok(out) = Command::new("mount").output() else {
        return false;
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let target = mount_point.to_string_lossy();
    text.lines()
        .any(|line| line.contains(&format!(" on {target} ")) || line.contains(&format!(" on {target}(")))
}

/// Mount an NFS export to `mount_point`. Uses `sudo` fallback if direct `mount` lacks permission.
pub fn mount_nfs(host: &str, export_path: &str, mount_point: &Path) -> Result<()> {
    std::fs::create_dir_all(mount_point)
        .with_context(|| format!("Failed to create mount point {}", mount_point.display()))?;

    if is_mounted(mount_point) {
        return Ok(());
    }

    let remote = format!("{host}:{export_path}");
    let mp_str = mount_point.to_string_lossy().to_string();

    #[cfg(target_os = "macos")]
    let args = ["-t", "nfs", "-o", "resvport,rw", &remote, &mp_str];
    #[cfg(not(target_os = "macos"))]
    let args = ["-t", "nfs", "-o", "rw", &remote, &mp_str];

    let out = Command::new("mount").args(args).output()?;
    if out.status.success() {
        return Ok(());
    }

    let err_msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
    println!("Direct mount required elevated privileges ({err_msg}). Retrying with sudo...");

    let status = Command::new("sudo")
        .arg("mount")
        .args(args)
        .status()
        .context("Failed to execute `sudo mount`")?;

    if status.success() {
        Ok(())
    } else {
        Err(anyhow!(
            "NFS mount failed. Ensure NFS service & permissions for this client IP are enabled on Synology DSM (Control Panel -> File Services -> NFS, and Shared Folder -> Edit -> NFS Permissions)."
        ))
    }
}

fn prompt_line(label: &str, default: &str) -> Result<String> {
    if default.is_empty() {
        print!("{label}: ");
    } else {
        print!("{label} [{default}]: ");
    }
    io::stdout().flush()?;
    let mut input = String::new();
    io::stdin().read_line(&mut input)?;
    let trimmed = input.trim();
    if trimmed.is_empty() {
        Ok(default.to_string())
    } else {
        Ok(trimmed.to_string())
    }
}

/// Interactive wizard to discover Synology NAS on LAN, list & pick NFS shared folder, mount it, and save config.
pub async fn run_nfs_wizard(cfg: &mut AppConfig, cfg_path: &Path) -> Result<()> {
    println!("=== Net Warden · Synology NAS NFS Setup Wizard ===");
    println!("Scanning local network for Synology NAS / NFS servers (port 2049, 5000)...");

    let devices = discover_local_nas().await;
    let selected_ip = if devices.is_empty() {
        println!("No NFS/Synology devices auto-detected on your local /24 subnet.");
        prompt_line("Enter Synology NAS IP address", "192.168.1.20")?
    } else {
        println!("\nDiscovered devices:");
        for (i, d) in devices.iter().enumerate() {
            let mut tags = Vec::new();
            if let Some(ref v) = d.vendor {
                tags.push(v.as_str());
            }
            if d.nfs_open {
                tags.push("NFS:2049");
            }
            if d.dsm_open {
                tags.push("DSM:5000");
            }
            let host_str = d
                .hostname
                .as_deref()
                .map(|h| format!(" ({h})"))
                .unwrap_or_default();
            println!("  [{}] {}{} [{}]", i + 1, d.ip, host_str, tags.join(", "));
        }
        println!("  [0] Enter IP manually");

        let choice = prompt_line("Select Synology NAS", "1")?;
        let idx: usize = choice.parse().unwrap_or(0);
        if idx >= 1 && idx <= devices.len() {
            devices[idx - 1].ip.clone()
        } else {
            prompt_line("Enter Synology NAS IP address", "192.168.1.20")?
        }
    };

    println!("\nQuerying NFS exports on {selected_ip}...");
    let selected_export = match list_nfs_exports(&selected_ip) {
        Ok(exports) if !exports.is_empty() => {
            println!("Available NFS shared folders:");
            for (i, ex) in exports.iter().enumerate() {
                println!("  [{}] {} (allowed: {})", i + 1, ex.path, ex.allowed_clients);
            }
            println!("  [0] Enter export path manually");
            let choice = prompt_line("Select shared folder to mount", "1")?;
            let idx: usize = choice.parse().unwrap_or(0);
            if idx >= 1 && idx <= exports.len() {
                exports[idx - 1].path.clone()
            } else {
                prompt_line("Enter NFS export path", "/volume1/net-warden")?
            }
        }
        Ok(_) => {
            println!("No NFS exports returned by showmount -e {selected_ip}.");
            prompt_line("Enter NFS export path manually", "/volume1/net-warden")?
        }
        Err(err) => {
            println!("Could not query exports automatically ({err}).");
            prompt_line("Enter NFS export path manually", "/volume1/net-warden")?
        }
    };

    let default_mp = dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("net-warden-nas");
    let mp_input = prompt_line(
        "Local mount point directory",
        &default_mp.display().to_string(),
    )?;
    let mount_point = PathBuf::from(mp_input);

    println!("\nMounting {selected_ip}:{selected_export} -> {} ...", mount_point.display());
    mount_nfs(&selected_ip, &selected_export, &mount_point)?;
    println!("Mounted successfully!");

    cfg.storage.mode = "nfs".to_string();
    cfg.storage.nfs_host = selected_ip;
    cfg.storage.nfs_export = selected_export;
    cfg.storage.nas_path = mount_point;
    cfg.save(cfg_path)?;

    println!("Saved NFS configuration to {}", cfg_path.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_showmount_output() {
        let sample = "\
Exports list on 192.168.1.20:
/volume1/net-warden                192.168.1.0/24
/volume1/Public                    *
";
        let exports = parse_showmount_output(sample);
        assert_eq!(exports.len(), 2);
        assert_eq!(exports[0].path, "/volume1/net-warden");
        assert_eq!(exports[0].allowed_clients, "192.168.1.0/24");
        assert_eq!(exports[1].path, "/volume1/Public");
        assert_eq!(exports[1].allowed_clients, "*");
    }

    #[test]
    fn test_parse_arp_output() {
        let sample = "\
diskstation.lan (192.168.1.20) at 00:11:32:aa:bb:cc on en0 ifscope [ethernet]
? (192.168.1.1) at 18:e8:29:11:22:33 [ether] on eth0
";
        let rows = parse_arp_output(sample);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].0, "192.168.1.20");
        assert_eq!(rows[0].1.as_deref(), Some("diskstation.lan"));
        assert_eq!(rows[0].2.as_deref(), Some("00:11:32:aa:bb:cc"));
        assert_eq!(rows[1].1, None);
    }
}
