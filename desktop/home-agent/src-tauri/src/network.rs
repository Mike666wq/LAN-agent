use crate::store::{extract_uri_host, is_ip_literal, is_same_ipv4_slash24};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::time::Duration;

const DEFAULT_STUN_HOSTS: &[(&str, u16)] = &[
    ("stun.miwifi.com", 3478),
    ("stun.hitv.com", 3478),
    ("stun.qq.com", 3478),
];

/// Returns true only when 127.0.0.1:<port> is neither accepting connections (catches 0.0.0.0
/// listeners such as VMware vmnat on Windows where SO_REUSEADDR can allow bind) nor failing bind.
pub fn is_local_tcp_port_available(port: u16) -> bool {
    let addr: SocketAddr = match format!("127.0.0.1:{port}").parse() {
        Ok(a) => a,
        Err(_) => return false,
    };
    if TcpStream::connect_timeout(&addr, Duration::from_millis(150)).is_ok() {
        return false;
    }
    TcpListener::bind(addr).is_ok()
}

pub fn resolve_rpc_portal(preferred: &str) -> String {
    if let Some(port_str) = preferred.rsplit(':').next() {
        if let Ok(port) = port_str.parse::<u16>() {
            if is_local_tcp_port_available(port) {
                return preferred.to_string();
            }
        }
    }
    if let Ok(listener) = TcpListener::bind("127.0.0.1:0") {
        if let Ok(addr) = listener.local_addr() {
            return format!("127.0.0.1:{}", addr.port());
        }
    }
    preferred.to_string()
}

/// Returns true only when this host has a local IPv4 interface in the same /24 as gateway_lan_ip
/// AND gateway_lan_ip:mihomo_port accepts TCP connections (never probes :11010!).
pub fn detect_home_lan(gateway_lan_ip: &str, mihomo_port: u16) -> bool {
    let gw = gateway_lan_ip.trim();
    if gw.is_empty() {
        return false;
    }
    let local_ips = list_local_ipv4();
    let same_subnet = local_ips.iter().any(|ip| is_same_ipv4_slash24(ip, gw));
    if !same_subnet {
        return false;
    }
    let addr: SocketAddr = match format!("{gw}:{mihomo_port}").parse() {
        Ok(a) => a,
        Err(_) => return false,
    };
    TcpStream::connect_timeout(&addr, Duration::from_millis(800)).is_ok()
}

pub fn resolve_peer_hosts(peers: &[String]) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for peer in peers {
        let host = extract_uri_host(peer);
        if host.is_empty() || is_ip_literal(&host) || map.contains_key(&host) {
            continue;
        }
        if let Some(ip) = resolve_host_ipv4(&host, 11010) {
            map.insert(host, ip);
        }
    }
    map
}

pub fn resolve_stun_servers() -> Vec<String> {
    let mut out = Vec::new();
    for (host, port) in DEFAULT_STUN_HOSTS {
        if let Some(ip) = resolve_host_ipv4(host, *port) {
            out.push(format!("{ip}:{port}"));
        }
    }
    out
}

fn resolve_host_ipv4(host: &str, port: u16) -> Option<String> {
    let addrs = format!("{host}:{port}").to_socket_addrs().ok()?;
    for a in addrs {
        if let IpAddr::V4(v4) = a.ip() {
            return Some(v4.to_string());
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn list_local_ipv4() -> Vec<String> {
    use std::process::Command;
    let out = match Command::new("ifconfig").output() {
        Ok(o) => String::from_utf8_lossy(&o.stdout).to_string(),
        Err(_) => return Vec::new(),
    };
    let mut ips = Vec::new();
    for line in out.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("inet ") {
            if let Some(ip) = rest.split_whitespace().next() {
                if !ip.starts_with("127.") && !ip.starts_with("169.254.") {
                    ips.push(ip.to_string());
                }
            }
        }
    }
    ips
}

#[cfg(target_os = "windows")]
fn list_local_ipv4() -> Vec<String> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    const CREATE_NO_WINDOW: u32 = 0x08000000;
    let out = match Command::new("powershell.exe")
        .creation_flags(CREATE_NO_WINDOW)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "(Get-NetIPAddress -AddressFamily IPv4 | Where-Object { $_.IPAddress -notlike '127.*' -and $_.IPAddress -notlike '169.254.*' }).IPAddress",
        ])
        .output()
    {
        Ok(o) => String::from_utf8_lossy(&o.stdout).to_string(),
        Err(_) => return Vec::new(),
    };
    out.lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn list_local_ipv4() -> Vec<String> {
    Vec::new()
}
