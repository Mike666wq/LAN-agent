use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use uuid::Uuid;

pub const CONFIG_FILE_NAME: &str = "config.json";
pub const DEFAULT_RPC_PORTAL: &str = "127.0.0.1:15889";
pub const DEFAULT_RPC_WHITELIST: &str = "127.0.0.1,::1";
pub const WINDOWS_TUN_NAME: &str = "HomeAgentTUN";
pub const EASYTIER_VERSION: &str = "2.6.4";

const KEYRING_SERVICE: &str = "top.lanagent.homeagent";
const KEYRING_ACCOUNT: &str = "network_secret";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Mode {
    TransparentTun,
    SystemProxy,
    LocalProxy,
}

impl Default for Mode {
    fn default() -> Self {
        Mode::TransparentTun
    }
}

impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Mode::TransparentTun => "整机透明网关 (TUN)",
            Mode::SystemProxy => "系统代理",
            Mode::LocalProxy => "仅本地代理",
        }
    }

    pub fn summary(self) -> &'static str {
        match self {
            Mode::TransparentTun => "原生虚拟网卡接管全系统流量 + Mint :53 零污染 DNS",
            Mode::SystemProxy => "免 TUN 虚拟网卡，自动设置系统 HTTP/SOCKS 代理",
            Mode::LocalProxy => "零权限，仅开放本地 7897 / 8080 / 10808 端口",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    pub mode: Mode,
    pub network_name: String,
    pub peers: String,
    pub local_virtual_ip: String,
    pub hostname: String,
    pub gateway_lan_ip: String,
    pub gateway_et_ip: String,
    pub mihomo_port: u16,
    pub pac_port: u16,
    pub local_socks_port: u16,
    pub machine_id: String,
}

impl Default for Config {
    fn default() -> Self {
        let default_host = default_hostname();
        Self {
            mode: Mode::TransparentTun,
            network_name: "my-home-mesh".to_string(),
            peers: "tcp://relay.example.com:11010,udp://relay.example.com:11010".to_string(),
            local_virtual_ip: "10.100.0.11/24".to_string(),
            hostname: default_host,
            gateway_lan_ip: "192.168.31.60".to_string(),
            gateway_et_ip: "10.100.0.2".to_string(),
            mihomo_port: 7897,
            pac_port: 8080,
            local_socks_port: 10808,
            machine_id: Uuid::new_v4().to_string(),
        }
    }
}

impl Config {
    pub fn sanitize(&mut self) {
        self.network_name = non_blank(&self.network_name, "my-home-mesh");
        self.peers = non_blank(
            &self.peers,
            "tcp://relay.example.com:11010,udp://relay.example.com:11010",
        );
        self.local_virtual_ip = non_blank(&self.local_virtual_ip, "10.100.0.11/24");
        self.hostname = non_blank(&self.hostname, &default_hostname());
        self.gateway_lan_ip = non_blank(&self.gateway_lan_ip, "192.168.31.60");
        self.gateway_et_ip = non_blank(&self.gateway_et_ip, "10.100.0.2");
        self.mihomo_port = clamp_port(self.mihomo_port, 7897);
        self.pac_port = clamp_port(self.pac_port, 8080);
        self.local_socks_port = clamp_port(self.local_socks_port, 10808);
        if self.machine_id.trim().is_empty() {
            self.machine_id = Uuid::new_v4().to_string();
        }
    }

    pub fn peer_list(&self) -> Vec<String> {
        self.peers
            .split(|c: char| c == ',' || c.is_whitespace())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .collect()
    }
}

fn default_hostname() -> String {
    if cfg!(target_os = "macos") {
        "home-agent-mac".to_string()
    } else if cfg!(target_os = "windows") {
        "home-agent-win".to_string()
    } else {
        "home-agent-desktop".to_string()
    }
}

fn non_blank(value: &str, fallback: &str) -> String {
    let t = value.trim();
    if t.is_empty() {
        fallback.to_string()
    } else {
        t.to_string()
    }
}

fn clamp_port(value: u16, fallback: u16) -> u16 {
    if value >= 1024 {
        value
    } else {
        fallback
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MeshPeer {
    pub ipv4: String,
    pub hostname: String,
    pub cost: String,
    pub latency_ms: String,
    pub loss: String,
    pub rx: String,
    pub tx: String,
    pub tunnel: String,
    pub nat: String,
    pub version: String,
    pub is_local: bool,
    pub is_p2p: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MeshNode {
    pub virtual_ip: String,
    pub hostname: String,
    pub proxy_cidrs: String,
    pub stun_type: String,
}

pub fn config_path(config_dir: &Path) -> PathBuf {
    config_dir.join(CONFIG_FILE_NAME)
}

pub fn load_config(config_dir: &Path) -> Config {
    let path = config_path(config_dir);
    if !path.is_file() {
        let cfg = Config::default();
        let _ = save_config(config_dir, &cfg);
        return cfg;
    }
    match fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<Config>(&s).ok())
    {
        Some(mut cfg) => {
            let had_machine_id = !cfg.machine_id.trim().is_empty();
            cfg.sanitize();
            if !had_machine_id {
                let _ = save_config(config_dir, &cfg);
            }
            cfg
        }
        None => Config::default(),
    }
}

pub fn save_config(config_dir: &Path, cfg: &Config) -> Result<(), String> {
    fs::create_dir_all(config_dir).map_err(|e| format!("无法创建配置目录: {e}"))?;
    let mut clean = cfg.clone();
    clean.sanitize();
    let json =
        serde_json::to_string_pretty(&clean).map_err(|e| format!("序列化配置失败: {e}"))?;
    let path = config_path(config_dir);
    let tmp = config_dir.join(format!("{CONFIG_FILE_NAME}.tmp"));
    fs::write(&tmp, json).map_err(|e| format!("写入配置失败: {e}"))?;
    fs::rename(&tmp, &path).map_err(|e| format!("保存配置失败: {e}"))?;
    Ok(())
}

pub struct SecretStore;

impl SecretStore {
    fn entry() -> Result<keyring::Entry, String> {
        keyring::Entry::new(KEYRING_SERVICE, KEYRING_ACCOUNT)
            .map_err(|e| format!("初始化系统凭据库失败: {e}"))
    }

    pub fn has_secret() -> bool {
        Self::get_secret().map(|s| !s.is_empty()).unwrap_or(false)
    }

    pub fn get_secret() -> Result<String, String> {
        let entry = Self::entry()?;
        match entry.get_password() {
            Ok(pw) => Ok(pw),
            Err(keyring::Error::NoEntry) => Ok(String::new()),
            Err(e) => Err(format!("读取系统凭据库失败: {e}")),
        }
    }

    pub fn set_secret(secret: &str) -> Result<(), String> {
        let entry = Self::entry()?;
        if secret.is_empty() {
            let _ = entry.delete_credential();
            return Ok(());
        }
        entry
            .set_password(secret)
            .map_err(|e| format!("写入系统凭据库失败: {e}"))
    }
}

pub fn is_ip_literal(host: &str) -> bool {
    let h = host.trim();
    if h.is_empty() {
        return true;
    }
    if h.starts_with('[') && h.ends_with(']') {
        return true;
    }
    parse_ipv4_octets(h).is_some()
}

pub fn extract_uri_host(uri: &str) -> String {
    let t = uri.trim();
    let after_scheme = match t.find("://") {
        Some(idx) => &t[idx + 3..],
        None => return String::new(),
    };
    let authority = after_scheme
        .split('/')
        .next()
        .unwrap_or("")
        .split('?')
        .next()
        .unwrap_or("");
    if authority.starts_with('[') {
        authority
            .find(']')
            .map(|end| authority[1..end].to_string())
            .unwrap_or_default()
    } else {
        authority
            .split(':')
            .next()
            .unwrap_or("")
            .trim()
            .to_string()
    }
}

pub fn replace_uri_host(uri: &str, ip: &str) -> String {
    let t = uri.trim();
    let ip_t = ip.trim();
    if t.is_empty() || ip_t.is_empty() {
        return t.to_string();
    }
    let scheme_idx = match t.find("://") {
        Some(idx) => idx,
        None => return t.to_string(),
    };
    let scheme = &t[..scheme_idx];
    let rest = &t[scheme_idx + 3..];
    let path_start = rest.find(|c| c == '/' || c == '?').unwrap_or(rest.len());
    let authority = &rest[..path_start];
    let suffix = &rest[path_start..];
    if authority.starts_with('[') {
        return t.to_string();
    }
    let (host, port_part) = match authority.rfind(':') {
        Some(colon) => (&authority[..colon], &authority[colon..]),
        None => (authority, ""),
    };
    if is_ip_literal(host) {
        return t.to_string();
    }
    format!("{scheme}://{ip_t}{port_part}{suffix}")
}

pub fn build_effective_peers(
    cfg: &Config,
    is_home_lan: bool,
    resolved_hosts: &HashMap<String, String>,
) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut push_unique = |s: String| {
        if !s.is_empty() && seen.insert(s.clone()) {
            out.push(s);
        }
    };

    if is_home_lan {
        let gw = cfg.gateway_lan_ip.trim();
        if !gw.is_empty() {
            push_unique(format!("tcp://{gw}:11010"));
            push_unique(format!("udp://{gw}:11010"));
        }
    }

    for peer in cfg.peer_list() {
        let host = extract_uri_host(&peer);
        if let Some(ip) = resolved_hosts.get(&host).filter(|s| !s.trim().is_empty()) {
            push_unique(replace_uri_host(&peer, ip));
        } else {
            push_unique(peer);
        }
    }
    out
}

#[derive(Debug, Clone, Copy)]
pub struct ForwardOptions {
    pub forward_mihomo: bool,
    pub forward_pac: bool,
    pub enable_socks: bool,
}

impl Default for ForwardOptions {
    fn default() -> Self {
        Self {
            forward_mihomo: true,
            forward_pac: true,
            enable_socks: true,
        }
    }
}

/// Build EasyTier CLI arguments WITHOUT network_secret (passed strictly via ET_NETWORK_SECRET env).
#[cfg(test)]
pub fn build_easytier_args(
    cfg: &Config,
    mode: Mode,
    effective_peers: &[String],
    resolved_stuns: &[String],
    rpc_portal: &str,
    is_macos: bool,
) -> Vec<String> {
    build_easytier_args_with_options(
        cfg,
        mode,
        effective_peers,
        resolved_stuns,
        rpc_portal,
        is_macos,
        ForwardOptions::default(),
    )
}

pub fn build_easytier_args_with_options(
    cfg: &Config,
    mode: Mode,
    effective_peers: &[String],
    resolved_stuns: &[String],
    rpc_portal: &str,
    is_macos: bool,
    fwd: ForwardOptions,
) -> Vec<String> {
    let mut args = vec![
        "--console-log-level".to_string(),
        "warn".to_string(),
        "--no-listener".to_string(),
        "--ipv4".to_string(),
        cfg.local_virtual_ip.trim().to_string(),
        "--hostname".to_string(),
        cfg.hostname.trim().to_string(),
    ];

    let mid = cfg.machine_id.trim();
    if !mid.is_empty() {
        args.push("--machine-id".to_string());
        args.push(mid.to_string());
    }

    args.push("--network-name".to_string());
    args.push(cfg.network_name.trim().to_string());

    match mode {
        Mode::TransparentTun => {
            // macOS requires kernel-assigned utunN names; only name the adapter on Windows.
            if !is_macos {
                args.push("--dev-name".to_string());
                args.push(WINDOWS_TUN_NAME.to_string());
            }
            args.push("--bind-device".to_string());
            args.push("true".to_string());
            args.push("--exit-nodes".to_string());
            args.push(cfg.gateway_et_ip.trim().to_string());
            // Use two /1 split routes instead of 0.0.0.0/0 so longest-prefix matching beats
            // DHCP default routes even when EasyTier assigns RouteMetric=9000 on Windows.
            args.push("--manual-routes".to_string());
            args.push("0.0.0.0/1".to_string());
            args.push("128.0.0.0/1".to_string());
        }
        Mode::SystemProxy | Mode::LocalProxy => {
            args.push("--no-tun".to_string());
            args.push("--bind-device".to_string());
            args.push("false".to_string());
        }
    }

    let fallback_peers = cfg.peer_list();
    let peers = if effective_peers.is_empty() {
        &fallback_peers
    } else {
        effective_peers
    };
    for p in peers {
        args.push("-p".to_string());
        args.push(p.clone());
    }

    let stuns: Vec<&str> = resolved_stuns
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    if !stuns.is_empty() {
        args.push("--stun-servers".to_string());
        for s in stuns {
            args.push(s.to_string());
        }
    }

    let gw_et = cfg.gateway_et_ip.trim();
    if fwd.forward_mihomo {
        args.push("--port-forward".to_string());
        args.push(format!(
            "tcp://127.0.0.1:{}/{gw_et}:{}",
            cfg.mihomo_port, cfg.mihomo_port
        ));
    }
    if fwd.forward_pac {
        args.push("--port-forward".to_string());
        args.push(format!(
            "tcp://127.0.0.1:{}/{gw_et}:{}",
            cfg.pac_port, cfg.pac_port
        ));
    }
    if fwd.enable_socks {
        args.push("--socks5".to_string());
        args.push(cfg.local_socks_port.to_string());
    }
    args.push("--rpc-portal".to_string());
    args.push(non_blank(rpc_portal, DEFAULT_RPC_PORTAL));
    args.push("--rpc-portal-whitelist".to_string());
    args.push(DEFAULT_RPC_WHITELIST.to_string());
    args
}

pub fn parse_easytier_peer_table(raw: &str) -> Vec<MeshPeer> {
    let mut out = Vec::new();
    let mut headers: Vec<String> = Vec::new();
    for line in raw.lines() {
        let t = line.trim();
        if !t.starts_with('|') {
            continue;
        }
        let cols = split_markdown_row(t);
        if cols.len() < 4 {
            continue;
        }
        let c0 = cols[0];
        if c0.is_empty() || c0.starts_with('-') {
            continue;
        }
        if c0.eq_ignore_ascii_case("ipv4") {
            headers = cols.iter().map(|h| h.to_lowercase()).collect();
            continue;
        }
        let col_by_name = |candidates: &[&str], fallback_idx: Option<usize>| -> String {
            if !headers.is_empty() {
                for (i, h) in headers.iter().enumerate() {
                    if candidates.iter().any(|c| h.contains(c)) {
                        return cols.get(i).copied().unwrap_or("").to_string();
                    }
                }
                return String::new();
            }
            fallback_idx
                .and_then(|i| cols.get(i).copied())
                .unwrap_or("")
                .to_string()
        };
        let cost = col_by_name(&["cost"], Some(2));
        let is_local = cost.eq_ignore_ascii_case("local");
        let is_p2p = cost.eq_ignore_ascii_case("p2p");
        out.push(MeshPeer {
            ipv4: c0.to_string(),
            hostname: col_by_name(&["hostname"], Some(1)),
            cost,
            latency_ms: col_by_name(&["lat"], Some(3)),
            loss: col_by_name(&["loss"], Some(4)),
            rx: col_by_name(&["rx"], Some(5)),
            tx: col_by_name(&["tx"], Some(6)),
            tunnel: col_by_name(&["tunnel"], None),
            nat: col_by_name(&["nat"], Some(7)),
            version: col_by_name(&["version"], None),
            is_local,
            is_p2p,
        });
    }
    out
}

pub fn parse_easytier_node_table(raw: &str) -> Option<MeshNode> {
    let mut vip = String::new();
    let mut host = String::new();
    let mut cidrs = String::new();
    let mut stun = String::new();
    for line in raw.lines() {
        let t = line.trim();
        if !t.starts_with('|') {
            continue;
        }
        let cols = split_markdown_row(t);
        if cols.len() < 2 {
            continue;
        }
        let k = cols[0].to_lowercase();
        let v = cols[1].trim().to_string();
        if k.starts_with("virtual ip") {
            vip = v;
        } else if k == "hostname" {
            host = v;
        } else if k.starts_with("proxy cidr") {
            cidrs = v;
        } else if k.contains("stun type") {
            stun = v;
        }
    }
    if vip.is_empty() && host.is_empty() {
        return None;
    }
    Some(MeshNode {
        virtual_ip: vip,
        hostname: host,
        proxy_cidrs: cidrs,
        stun_type: stun,
    })
}

pub fn is_same_ipv4_slash24(a: &str, b: &str) -> bool {
    match (parse_ipv4_octets(a), parse_ipv4_octets(b)) {
        (Some(pa), Some(pb)) => pa[0] == pb[0] && pa[1] == pb[1] && pa[2] == pb[2],
        _ => false,
    }
}

pub fn parse_ipv4_octets(raw: &str) -> Option<[u8; 4]> {
    let s = raw.trim().split('/').next()?.trim();
    let parts: Vec<&str> = s.split('.').collect();
    if parts.len() != 4 {
        return None;
    }
    let mut out = [0u8; 4];
    for (i, p) in parts.iter().enumerate() {
        let pt = p.trim();
        if pt.is_empty() || pt.len() > 3 {
            return None;
        }
        out[i] = pt.parse::<u8>().ok()?;
    }
    Some(out)
}

pub fn redact_secrets(line: &str) -> String {
    if line.is_empty() {
        return String::new();
    }
    static FLAG_RE: OnceLock<Regex> = OnceLock::new();
    static KV_RE: OnceLock<Regex> = OnceLock::new();
    static RUST_RE: OnceLock<Regex> = OnceLock::new();

    let flag_re = FLAG_RE.get_or_init(|| Regex::new(r"(--network-secret[=\s]+)([^\s\x22']+)").unwrap());
    let kv_re = KV_RE.get_or_init(|| Regex::new(r"(?i)((?:ET_)?network_secret\s*=\s*[\x22']?)([^\s\x22']+)").unwrap());
    let rust_re = RUST_RE.get_or_init(|| Regex::new(r"(?i)(network_secret\s*:\s*Some\(\x22)([^\x22]+)(\x22)").unwrap());

    let s = flag_re.replace_all(line, "${1}<REDACTED>");
    let s = kv_re.replace_all(&s, "${1}<REDACTED>");
    let s = rust_re.replace_all(&s, "${1}<REDACTED>${3}");
    s.into_owned()
}

fn split_markdown_row(row: &str) -> Vec<&str> {
    let trimmed = row.strip_prefix('|').unwrap_or(row);
    let trimmed = trimmed.strip_suffix('|').unwrap_or(trimmed);
    trimmed.split('|').map(str::trim).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slash24_matching_works() {
        assert!(is_same_ipv4_slash24("10.100.0.11/24", "10.100.0.2"));
        assert!(is_same_ipv4_slash24("192.168.31.104", "192.168.31.60/24"));
        assert!(!is_same_ipv4_slash24("10.200.0.11/24", "10.100.0.2"));
        assert!(!is_same_ipv4_slash24("invalid", "10.100.0.2"));
        assert!(!is_same_ipv4_slash24("10.100.0.999", "10.100.0.2"));
    }

    #[test]
    fn uri_host_extraction_and_replacement() {
        assert_eq!(extract_uri_host("tcp://relay.example.com:11010"), "relay.example.com");
        assert_eq!(extract_uri_host("udp://1.2.3.4:11010"), "1.2.3.4");
        assert_eq!(
            replace_uri_host("tcp://relay.example.com:11010", "203.0.113.10"),
            "tcp://203.0.113.10:11010"
        );
        assert_eq!(
            replace_uri_host("udp://203.0.113.10:11010", "198.51.100.1"),
            "udp://203.0.113.10:11010"
        );
    }

    #[test]
    fn effective_peers_prepends_home_lan_and_dedups() {
        let cfg = Config {
            peers: "tcp://relay.example.com:11010,udp://relay.example.com:11010".into(),
            gateway_lan_ip: "192.168.31.60".into(),
            ..Config::default()
        };
        let mut resolved = HashMap::new();
        resolved.insert("relay.example.com".to_string(), "203.0.113.9".to_string());

        let home_peers = build_effective_peers(&cfg, true, &resolved);
        assert_eq!(home_peers[0], "tcp://192.168.31.60:11010");
        assert_eq!(home_peers[1], "udp://192.168.31.60:11010");
        assert_eq!(home_peers[2], "tcp://203.0.113.9:11010");
        assert_eq!(home_peers[3], "udp://203.0.113.9:11010");

        let away_peers = build_effective_peers(&cfg, false, &resolved);
        assert_eq!(away_peers, vec!["tcp://203.0.113.9:11010", "udp://203.0.113.9:11010"]);
    }

    #[test]
    fn tun_args_never_contain_secret_and_respect_platform_dev_name() {
        let cfg = Config::default();
        let peers = vec!["tcp://203.0.113.9:11010".to_string()];
        let stuns = vec!["119.29.29.29:3478".to_string()];

        let mac_args = build_easytier_args(&cfg, Mode::TransparentTun, &peers, &stuns, DEFAULT_RPC_PORTAL, true);
        assert!(mac_args.contains(&"--no-listener".to_string()));
        assert!(!mac_args.contains(&"--network-secret".to_string()));
        assert!(!mac_args.contains(&"--dev-name".to_string()));
        assert!(!mac_args.contains(&"--no-tun".to_string()));
        assert!(mac_args.contains(&"--exit-nodes".to_string()));
        assert!(mac_args.contains(&"--manual-routes".to_string()));
        assert!(mac_args.contains(&"0.0.0.0/1".to_string()));
        assert!(mac_args.contains(&"128.0.0.0/1".to_string()));
        assert!(!mac_args.contains(&"0.0.0.0/0".to_string()));
        assert!(mac_args.contains(&"--bind-device".to_string()));
        assert!(mac_args.contains(&"true".to_string()));
        assert!(mac_args.contains(&"--machine-id".to_string()));

        let win_args = build_easytier_args(&cfg, Mode::TransparentTun, &peers, &stuns, DEFAULT_RPC_PORTAL, false);
        assert!(win_args.contains(&"--dev-name".to_string()));
        assert!(win_args.contains(&WINDOWS_TUN_NAME.to_string()));

        let skipped = build_easytier_args_with_options(
            &cfg,
            Mode::TransparentTun,
            &peers,
            &stuns,
            DEFAULT_RPC_PORTAL,
            false,
            ForwardOptions {
                forward_mihomo: false,
                forward_pac: false,
                enable_socks: true,
            },
        );
        assert!(!skipped.iter().any(|a| a.contains(":7897")));
        assert!(!skipped.iter().any(|a| a.contains(":8080")));
        assert!(skipped.contains(&"--socks5".to_string()));
    }

    #[test]
    fn proxy_mode_args_use_notun_and_bind_device_false() {
        let cfg = Config::default();
        let peers = vec!["tcp://203.0.113.9:11010".to_string()];
        for mode in [Mode::SystemProxy, Mode::LocalProxy] {
            let args = build_easytier_args(&cfg, mode, &peers, &[], DEFAULT_RPC_PORTAL, true);
            assert!(args.contains(&"--no-tun".to_string()));
            assert!(args.contains(&"--bind-device".to_string()));
            assert!(args.contains(&"false".to_string()));
            assert!(!args.contains(&"--exit-nodes".to_string()));
            assert!(!args.contains(&"--network-secret".to_string()));
            assert!(args.contains(&"tcp://127.0.0.1:7897/10.100.0.2:7897".to_string()));
        }
    }

    #[test]
    fn peer_and_node_table_parsers() {
        let peer_raw = "\
| ipv4          | hostname   | cost  | lat(ms) | loss | rx       | tx       | tunnel | nat       | version |
|---------------|------------|-------|---------|------|----------|----------|--------|-----------|---------|
| 10.100.0.11/24| my-mac     | Local | -       | -    | -        | -        | -      | Unknown   | 2.6.4   |
| 10.100.0.2/24 | mint       | p2p   | 12.40   | 0.0% | 1.2 MB   | 350 KB   | udp    | PortRestr | 2.6.4   |
| 10.100.0.1/24 | relay-node | relay | 48.00   | 1.0% | 200 KB   | 180 KB   | tcp    | NoPAT     | 2.6.4   |
";
        let peers = parse_easytier_peer_table(peer_raw);
        assert_eq!(peers.len(), 3);
        assert!(peers[0].is_local);
        assert_eq!(peers[1].hostname, "mint");
        assert!(peers[1].is_p2p);
        assert_eq!(peers[2].cost, "relay");

        let peer_raw_v264 = "\
| ipv4           | hostname  | cost  | lat(ms) | loss | rx | tx | NAT     |
|----------------|-----------|-------|---------|------|----|----|---------|
| 10.100.0.99/24 | smoke-mac | Local | -       | -    | -  | -  | Unknown |
";
        let peers_v264 = parse_easytier_peer_table(peer_raw_v264);
        assert_eq!(peers_v264.len(), 1);
        assert!(peers_v264[0].is_local);
        assert_eq!(peers_v264[0].nat, "Unknown");
        assert_eq!(peers_v264[0].tunnel, "");

        let node_raw = "\
| Virtual IP    | 10.100.0.11/24 |
| Hostname      | my-mac         |
| Proxy CIDRs   | 192.168.31.0/24|
| Stun Type     | FullCone       |
";
        let node = parse_easytier_node_table(node_raw).unwrap();
        assert_eq!(node.virtual_ip, "10.100.0.11/24");
        assert_eq!(node.hostname, "my-mac");
        assert_eq!(node.proxy_cidrs, "192.168.31.0/24");
        assert_eq!(node.stun_type, "FullCone");
    }

    #[test]
    fn redact_secrets_hides_all_formats() {
        assert_eq!(
            redact_secrets("easytier-core --network-secret super_secret_123 --ipv4 10.100.0.11/24"),
            "easytier-core --network-secret <REDACTED> --ipv4 10.100.0.11/24"
        );
        assert_eq!(
            redact_secrets("ET_NETWORK_SECRET=mySecretValue"),
            "ET_NETWORK_SECRET=<REDACTED>"
        );
        assert_eq!(
            redact_secrets("network_secret: Some(\"abcDEF\")"),
            "network_secret: Some(\"<REDACTED>\")"
        );
    }
}
