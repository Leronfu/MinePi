//! ZeroTier virtual LAN integration for exposing MinePi servers without port forwarding.

use serde::Deserialize;
use std::process::Stdio;
use tokio::process::Command;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZeroTierNetwork {
    pub id: String,
    pub name: String,
    pub status: String,
    pub device: String,
    pub assigned_addresses: Vec<String>,
}

impl ZeroTierNetwork {
    /// Returns the first assigned IPv4 address without CIDR suffix (e.g. `10.147.20.5`).
    pub fn ipv4(&self) -> Option<String> {
        self.assigned_addresses.iter().find_map(|addr| {
            let ip = addr.split('/').next()?.trim();
            if ip.contains('.') && !ip.contains(':') {
                Some(ip.to_string())
            } else {
                None
            }
        })
    }
}

#[derive(Debug, Clone, Default)]
pub struct ZeroTierStatus {
    pub installed: bool,
    pub node_id: Option<String>,
    pub version: Option<String>,
    pub online: bool,
    pub networks: Vec<ZeroTierNetwork>,
    pub error: Option<String>,
}

impl ZeroTierStatus {
    /// Returns the primary IPv4 address from the first `OK` network (or any network with an IPv4).
    pub fn primary_ipv4(&self) -> Option<String> {
        self.networks
            .iter()
            .filter(|n| n.status.eq_ignore_ascii_case("OK"))
            .find_map(|n| n.ipv4())
            .or_else(|| self.networks.iter().find_map(|n| n.ipv4()))
    }
}

/// Validates and normalizes a 16-character hexadecimal ZeroTier Network ID.
pub fn validate_network_id(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.len() != 16 || !trimmed.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(
            "Network ID must be exactly 16 hexadecimal characters (e.g. 8056c2e21c000001)."
                .to_string(),
        );
    }
    Ok(trimmed.to_ascii_lowercase())
}

/// Parses `zerotier-cli info` output (`200 info <node_id> <version> ONLINE`).
pub fn parse_zerotier_info(output: &str) -> Option<(String, String, bool)> {
    let line = output.lines().find(|l| !l.trim().is_empty())?.trim();
    let parts: Vec<&str> = line.split_whitespace().collect();
    if parts.len() >= 5 && parts[0] == "200" && parts[1] == "info" {
        let node_id = parts[2].to_string();
        let version = parts[3].to_string();
        let online = parts[4].eq_ignore_ascii_case("ONLINE");
        return Some((node_id, version, online));
    }
    None
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawZeroTierNetwork {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    port_device_name: String,
    #[serde(default)]
    assigned_addresses: Vec<String>,
}

/// Parses `zerotier-cli -j listnetworks` JSON output.
pub fn parse_zerotier_networks_json(json_str: &str) -> Result<Vec<ZeroTierNetwork>, String> {
    let raw: Vec<RawZeroTierNetwork> = serde_json::from_str(json_str)
        .map_err(|e| format!("Failed to parse ZeroTier JSON: {}", e))?;

    Ok(raw
        .into_iter()
        .map(|n| ZeroTierNetwork {
            id: n.id,
            name: if n.name.is_empty() {
                "(unnamed)".to_string()
            } else {
                n.name
            },
            status: n.status,
            device: n.port_device_name,
            assigned_addresses: n.assigned_addresses,
        })
        .collect())
}

enum CliError {
    NotInstalled,
    PermissionDenied(String),
    CommandFailed(String),
}

async fn run_zerotier_cli(args: &[&str]) -> Result<String, CliError> {
    let direct = Command::new("zerotier-cli")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .await;

    let out = match direct {
        Ok(o) => o,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(CliError::NotInstalled);
        }
        Err(e) => {
            return Err(CliError::CommandFailed(e.to_string()));
        }
    };

    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).to_string());
    }

    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let combined = format!("{} {}", stdout, stderr);
    let needs_sudo = combined.contains("authtoken")
        || combined.contains("Permission denied")
        || combined.contains("401");

    if needs_sudo {
        let mut sudo_args = vec!["-n", "zerotier-cli"];
        sudo_args.extend_from_slice(args);
        if let Ok(sudo_out) = Command::new("sudo")
            .args(&sudo_args)
            .stdin(Stdio::null())
            .output()
            .await
        {
            if sudo_out.status.success() {
                return Ok(String::from_utf8_lossy(&sudo_out.stdout).to_string());
            }
            let sudo_err = String::from_utf8_lossy(&sudo_out.stderr).trim().to_string();
            return Err(CliError::PermissionDenied(format!(
                "ZeroTier requires root/sudo access ({}). Tip: run `sudo usermod -aG zerotier-one $USER` or allow passwordless sudo.",
                if sudo_err.is_empty() {
                    "authtoken.secret permission denied"
                } else {
                    &sudo_err
                }
            )));
        }
    }

    Err(CliError::CommandFailed(combined.trim().to_string()))
}

/// Queries local `zerotier-cli` for daemon status and connected networks.
pub async fn fetch_zerotier_status() -> ZeroTierStatus {
    let info_out = match run_zerotier_cli(&["info"]).await {
        Ok(s) => s,
        Err(CliError::NotInstalled) => {
            return ZeroTierStatus {
                installed: false,
                ..Default::default()
            };
        }
        Err(CliError::PermissionDenied(msg)) | Err(CliError::CommandFailed(msg)) => {
            return ZeroTierStatus {
                installed: true,
                error: Some(msg),
                ..Default::default()
            };
        }
    };

    let (node_id, version, online) = match parse_zerotier_info(&info_out) {
        Some((id, ver, on)) => (Some(id), Some(ver), on),
        None => (None, None, false),
    };

    let networks = match run_zerotier_cli(&["-j", "listnetworks"]).await {
        Ok(json_str) => parse_zerotier_networks_json(&json_str).unwrap_or_default(),
        Err(CliError::PermissionDenied(msg)) | Err(CliError::CommandFailed(msg)) => {
            return ZeroTierStatus {
                installed: true,
                node_id,
                version,
                online,
                networks: Vec::new(),
                error: Some(msg),
            };
        }
        Err(CliError::NotInstalled) => Vec::new(),
    };

    ZeroTierStatus {
        installed: true,
        node_id,
        version,
        online,
        networks,
        error: None,
    }
}

/// Joins a ZeroTier network by its 16-character hexadecimal ID.
pub async fn join_zerotier_network(network_id: &str) -> Result<String, String> {
    let nwid = validate_network_id(network_id)?;
    match run_zerotier_cli(&["join", &nwid]).await {
        Ok(out) => Ok(format!("Joined ZeroTier network {} ({})", nwid, out.trim())),
        Err(CliError::NotInstalled) => {
            Err("ZeroTier is not installed. Press [i] to install it.".to_string())
        }
        Err(CliError::PermissionDenied(msg)) | Err(CliError::CommandFailed(msg)) => Err(msg),
    }
}

/// Leaves a ZeroTier network by its 16-character hexadecimal ID.
pub async fn leave_zerotier_network(network_id: &str) -> Result<String, String> {
    let nwid = validate_network_id(network_id)?;
    match run_zerotier_cli(&["leave", &nwid]).await {
        Ok(_) => Ok(format!("Left ZeroTier network {}", nwid)),
        Err(CliError::NotInstalled) => Err("ZeroTier is not installed.".to_string()),
        Err(CliError::PermissionDenied(msg)) | Err(CliError::CommandFailed(msg)) => Err(msg),
    }
}

/// Attempts non-interactive ZeroTier installation on Linux when passwordless sudo is available.
pub async fn install_zerotier() -> Result<String, String> {
    let sudo_ok = Command::new("sudo")
        .args(["-n", "true"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await
        .map(|s| s.success())
        .unwrap_or(false);

    if !sudo_ok {
        return Err(
            "Sudo password required. Run in terminal: curl -s https://install.zerotier.com | sudo bash"
                .to_string(),
        );
    }

    let out = Command::new("sh")
        .args([
            "-c",
            "curl -fsSL https://install.zerotier.com | sudo -n bash && sudo -n systemctl enable --now zerotier-one",
        ])
        .stdin(Stdio::null())
        .output()
        .await
        .map_err(|e| format!("Failed to launch ZeroTier installer: {}", e))?;

    if out.status.success() {
        Ok("ZeroTier installed and service started.".to_string())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        Err(format!("ZeroTier installation failed: {}", err.trim()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_validate_network_id() {
        assert_eq!(
            validate_network_id("8056C2E21C000001"),
            Ok("8056c2e21c000001".to_string())
        );
        assert!(validate_network_id("1234").is_err());
        assert!(validate_network_id("zzzzzzzzzzzzzzzz").is_err());
    }

    #[test]
    fn test_parse_zerotier_info() {
        let out = "200 info a1b2c3d4e5 1.14.0 ONLINE\n";
        assert_eq!(
            parse_zerotier_info(out),
            Some(("a1b2c3d4e5".to_string(), "1.14.0".to_string(), true))
        );
        let offline = "200 info a1b2c3d4e5 1.14.0 OFFLINE\n";
        assert_eq!(
            parse_zerotier_info(offline),
            Some(("a1b2c3d4e5".to_string(), "1.14.0".to_string(), false))
        );
        assert_eq!(parse_zerotier_info("invalid"), None);
    }

    #[test]
    fn test_parse_zerotier_networks_json_and_ipv4() {
        let json = r#"[
            {
                "id": "8056c2e21c000001",
                "name": "earth.zerotier.net",
                "status": "OK",
                "portDeviceName": "zt0",
                "assignedAddresses": ["fd80:56c2:e21c::1/88", "10.147.20.42/24"]
            }
        ]"#;
        let nets = parse_zerotier_networks_json(json).expect("valid json");
        assert_eq!(nets.len(), 1);
        assert_eq!(nets[0].name, "earth.zerotier.net");
        assert_eq!(nets[0].ipv4(), Some("10.147.20.42".to_string()));

        let st = ZeroTierStatus {
            installed: true,
            networks: nets,
            ..Default::default()
        };
        assert_eq!(st.primary_ipv4(), Some("10.147.20.42".to_string()));
    }
}
