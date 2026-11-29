//! System resource monitoring and live server metrics collection.

use crate::server::{ServerInstance, ServerStatus};
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;
use sysinfo::{
    CpuRefreshKind, MemoryRefreshKind, Pid, ProcessRefreshKind, ProcessesToUpdate, RefreshKind,
    System,
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

#[derive(Debug, Clone, Default)]
pub struct HostMetrics {
    pub total_memory_mb: u64,
    pub used_memory_mb: u64,
    pub available_memory_mb: u64,
    pub cpu_usage_percent: f32,
    pub cpu_temp_celsius: Option<f32>,
}

#[derive(Debug, Clone, Default)]
pub struct ServerMetrics {
    pub pid: u32,
    pub rss_mb: u64,
    pub ram_percent_of_xmx: f32,
    pub cpu_percent: f32,
    pub players_online: Option<u32>,
    pub players_max: Option<u32>,
}

#[derive(Debug, Clone, Default)]
pub struct MonitorSnapshot {
    pub host: HostMetrics,
    pub servers: HashMap<String, ServerMetrics>,
}

/// Parses Linux thermal zone millidegrees (e.g. `"54321\n"`) into Celsius (`54.321`).
pub fn parse_thermal_temp_millidegrees(raw: &str) -> Option<f32> {
    let val = raw.trim().parse::<f32>().ok()?;
    if val > 1000.0 {
        Some(val / 1000.0)
    } else {
        Some(val)
    }
}

/// Reads SoC temperature from `/sys/class/thermal/thermal_zone0/temp` on Linux/Raspberry Pi.
pub fn read_cpu_temperature_celsius() -> Option<f32> {
    let paths = [
        "/sys/class/thermal/thermal_zone0/temp",
        "/sys/class/hwmon/hwmon0/temp1_input",
    ];
    for p in paths {
        if let Ok(content) = std::fs::read_to_string(p) {
            if let Some(temp) = parse_thermal_temp_millidegrees(&content) {
                return Some(temp);
            }
        }
    }
    None
}

pub struct SystemMonitor {
    sys: System,
}

impl Default for SystemMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemMonitor {
    pub fn new() -> Self {
        let sys = System::new_with_specifics(
            RefreshKind::nothing()
                .with_cpu(CpuRefreshKind::everything())
                .with_memory(MemoryRefreshKind::everything()),
        );
        Self { sys }
    }

    /// Refreshes host CPU/RAM/thermal stats and only the tracked server PIDs
    /// to keep overhead minimal (< 1% CPU on SBCs).
    pub fn sample(&mut self, servers: &[ServerInstance]) -> MonitorSnapshot {
        self.sys.refresh_cpu_usage();
        self.sys.refresh_memory();

        let total_memory_mb = self.sys.total_memory() / (1024 * 1024);
        let available_memory_mb = self.sys.available_memory() / (1024 * 1024);
        let used_memory_mb = total_memory_mb.saturating_sub(available_memory_mb);
        let cpu_usage_percent = self.sys.global_cpu_usage();
        let cpu_temp_celsius = read_cpu_temperature_celsius();

        let running_pids: Vec<(String, Pid, u32)> = servers
            .iter()
            .filter(|s| s.status == ServerStatus::Running)
            .filter_map(|s| s.pid.map(|p| (s.id.clone(), Pid::from_u32(p), s.memory_mb)))
            .collect();

        let mut server_metrics = HashMap::new();
        if !running_pids.is_empty() {
            let pid_list: Vec<Pid> = running_pids.iter().map(|(_, p, _)| *p).collect();
            self.sys.refresh_processes_specifics(
                ProcessesToUpdate::Some(&pid_list),
                true,
                ProcessRefreshKind::nothing().with_memory().with_cpu(),
            );

            for (srv_id, pid, xmx_mb) in running_pids {
                if let Some(proc_info) = self.sys.process(pid) {
                    let rss_mb = proc_info.memory() / (1024 * 1024);
                    let ram_pct = if xmx_mb > 0 {
                        (rss_mb as f32 / xmx_mb as f32) * 100.0
                    } else {
                        0.0
                    };
                    server_metrics.insert(
                        srv_id,
                        ServerMetrics {
                            pid: pid.as_u32(),
                            rss_mb,
                            ram_percent_of_xmx: ram_pct,
                            cpu_percent: proc_info.cpu_usage(),
                            players_online: None,
                            players_max: None,
                        },
                    );
                }
            }
        }

        MonitorSnapshot {
            host: HostMetrics {
                total_memory_mb,
                used_memory_mb,
                available_memory_mb,
                cpu_usage_percent,
                cpu_temp_celsius,
            },
            servers: server_metrics,
        }
    }

    pub fn read_temp_from_path(path: &Path) -> Option<f32> {
        let content = std::fs::read_to_string(path).ok()?;
        parse_thermal_temp_millidegrees(&content)
    }
}

fn encode_varint(mut val: i32) -> Vec<u8> {
    let mut out = Vec::with_capacity(5);
    let mut uval = val as u32;
    loop {
        let mut temp = (uval & 0x7F) as u8;
        uval >>= 7;
        if uval != 0 {
            temp |= 0x80;
        }
        out.push(temp);
        if uval == 0 {
            break;
        }
    }
    let _ = &mut val;
    out
}

async fn read_varint_async<R: AsyncRead + Unpin>(reader: &mut R) -> std::io::Result<i32> {
    let mut num_read = 0u32;
    let mut result = 0i32;
    loop {
        let byte = reader.read_u8().await?;
        let value = (byte & 0x7F) as i32;
        result |= value << (7 * num_read);
        num_read += 1;
        if num_read > 5 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "VarInt too big",
            ));
        }
        if (byte & 0x80) == 0 {
            break;
        }
    }
    Ok(result)
}

/// Parses a Minecraft Server List Ping JSON payload and returns `(online, max)`.
pub fn parse_slp_players_json(json_str: &str) -> Option<(u32, u32)> {
    let val: serde_json::Value = serde_json::from_str(json_str).ok()?;
    let players = val.get("players")?;
    let online = players.get("online")?.as_u64()? as u32;
    let max = players.get("max")?.as_u64()? as u32;
    Some((online, max))
}

/// Queries a local Minecraft server via Server List Ping (SLP) on `127.0.0.1:<port>`.
/// Returns `Some((online_players, max_players))` on success.
pub async fn query_server_players(port: u16) -> Option<(u32, u32)> {
    tokio::time::timeout(Duration::from_millis(400), async {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).await.ok()?;

        let host = b"127.0.0.1";
        let mut handshake_body = Vec::with_capacity(16);
        handshake_body.extend(encode_varint(0x00)); // Packet ID: Handshake
        handshake_body.extend(encode_varint(-1)); // Protocol version (-1 = status query)
        handshake_body.extend(encode_varint(host.len() as i32));
        handshake_body.extend_from_slice(host);
        handshake_body.extend_from_slice(&port.to_be_bytes());
        handshake_body.extend(encode_varint(1)); // Next state: Status

        let mut packet = encode_varint(handshake_body.len() as i32);
        packet.extend_from_slice(&handshake_body);
        // Status Request packet: length=1, id=0x00
        packet.extend_from_slice(&[0x01, 0x00]);

        stream.write_all(&packet).await.ok()?;
        stream.flush().await.ok()?;

        let _pkt_len = read_varint_async(&mut stream).await.ok()?;
        let pkt_id = read_varint_async(&mut stream).await.ok()?;
        if pkt_id != 0x00 {
            return None;
        }
        let json_len = read_varint_async(&mut stream).await.ok()?;
        if json_len <= 0 || json_len > 1_048_576 {
            return None;
        }
        let mut json_buf = vec![0u8; json_len as usize];
        stream.read_exact(&mut json_buf).await.ok()?;
        let json_str = std::str::from_utf8(&json_buf).ok()?;
        parse_slp_players_json(json_str)
    })
    .await
    .ok()
    .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_slp_players_json() {
        let sample = r#"{"version":{"name":"1.21.4","protocol":769},"players":{"max":20,"online":3},"description":{"text":"MinePi"}}"#;
        assert_eq!(parse_slp_players_json(sample), Some((3, 20)));
        assert_eq!(parse_slp_players_json("{}"), None);
    }

    #[test]
    fn test_encode_varint() {
        assert_eq!(encode_varint(0), vec![0x00]);
        assert_eq!(encode_varint(127), vec![0x7f]);
        assert_eq!(encode_varint(128), vec![0x80, 0x01]);
    }

    #[test]
    fn test_parse_thermal_temp() {
        assert_eq!(parse_thermal_temp_millidegrees("54321\n"), Some(54.321));
        assert_eq!(parse_thermal_temp_millidegrees("42.5"), Some(42.5));
        assert_eq!(parse_thermal_temp_millidegrees("invalid"), None);
    }

    #[test]
    fn test_system_monitor_sample_host() {
        let mut monitor = SystemMonitor::new();
        let snap = monitor.sample(&[]);
        assert!(snap.host.total_memory_mb > 0);
        assert!(snap.servers.is_empty());
    }
}
