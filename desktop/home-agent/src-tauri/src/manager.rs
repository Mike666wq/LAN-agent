use crate::network;
use crate::store::{
    self, Config, ForwardOptions, MeshNode, MeshPeer, Mode, SecretStore, DEFAULT_RPC_PORTAL,
    EASYTIER_VERSION,
};
use crate::sysproxy;
use chrono::Local;
use serde::Serialize;
use std::collections::{HashMap, VecDeque};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const MAX_LOG_LINES: usize = 300;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusSnapshot {
    pub phase: String, // "stopped" | "starting" | "running" | "stopping"
    pub running: bool,
    pub mode: Mode,
    pub mode_label: String,
    pub mode_summary: String,
    pub home_lan: bool,
    pub dns_active: bool,
    pub sysproxy_active: bool,
    pub has_secret: bool,
    pub stale_dns_detected: bool,
    pub last_error: Option<String>,
    pub gateway_lan_ip: String,
    pub gateway_et_ip: String,
    pub mihomo_port: u16,
    pub pac_port: u16,
    pub local_socks_port: u16,
    pub easytier_version: String,
    pub platform: String,
    pub peers: Vec<MeshPeer>,
    pub node: Option<MeshNode>,
    pub rx_total: String,
    pub tx_total: String,
    pub secret_store_label: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigView {
    pub config: Config,
    pub has_secret: bool,
    pub secret_store_label: String,
}

struct InnerState {
    phase: String,
    active_mode: Mode,
    home_lan: bool,
    dns_active: bool,
    sysproxy_active: bool,
    stale_dns_detected: bool,
    last_error: Option<String>,
    peers: Vec<MeshPeer>,
    node: Option<MeshNode>,
    logs: VecDeque<String>,
    child: Option<Child>,
    privileged_active: bool,
    poller_gen: u64,
    log_offsets: HashMap<String, u64>,
    active_rpc_portal: String,
}

pub struct HomeAgentManager {
    config_dir: PathBuf,
    state_dir: PathBuf,
    resources_dir: PathBuf,
    inner: Arc<Mutex<InnerState>>,
}

impl HomeAgentManager {
    pub fn new(config_dir: PathBuf, resources_dir: PathBuf) -> Self {
        let state_dir = config_dir.join("state");
        let _ = fs::create_dir_all(&config_dir);
        let _ = fs::create_dir_all(&state_dir);

        let stale_dns = detect_stale_dns(&state_dir);
        let stale_proxy = sysproxy::has_stale_sysproxy_backup(&state_dir);
        if stale_proxy {
            let _ = sysproxy::restore_system_proxy(&state_dir);
        }

        let cfg = store::load_config(&config_dir);
        let home_lan = network::detect_home_lan(&cfg.gateway_lan_ip, cfg.mihomo_port);

        let mut logs = VecDeque::new();
        logs.push_back(format!(
            "[{}] Home Agent 就绪（EasyTier v{EASYTIER_VERSION}）",
            now_hms()
        ));
        if stale_dns {
            logs.push_back(format!(
                "[{}] WARN: 检测到上次异常退出残留的 DNS 状态，请点击「一键恢复 DNS」。",
                now_hms()
            ));
        }

        Self {
            config_dir,
            state_dir,
            resources_dir,
            inner: Arc::new(Mutex::new(InnerState {
                phase: "stopped".to_string(),
                active_mode: cfg.mode,
                home_lan,
                dns_active: false,
                sysproxy_active: false,
                stale_dns_detected: stale_dns,
                last_error: None,
                peers: Vec::new(),
                node: None,
                logs,
                child: None,
                privileged_active: false,
                poller_gen: 0,
                log_offsets: HashMap::new(),
                active_rpc_portal: DEFAULT_RPC_PORTAL.to_string(),
            })),
        }
    }

    pub fn config_view(&self) -> ConfigView {
        ConfigView {
            config: store::load_config(&self.config_dir),
            has_secret: SecretStore::has_secret(),
            secret_store_label: secret_store_label().to_string(),
        }
    }

    pub fn save_config(&self, mut cfg: Config, new_secret: Option<String>) -> Result<bool, String> {
        cfg.sanitize();
        store::save_config(&self.config_dir, &cfg)?;
        if let Some(sec) = new_secret {
            let trimmed = sec.trim().to_string();
            if !trimmed.is_empty() {
                SecretStore::set_secret(&trimmed)?;
                self.append_log("已更新 EasyTier 网络密钥（已加密存入系统凭据库）。");
            }
        }
        let was_running = {
            let mut st = self.inner.lock().unwrap();
            let running = st.phase == "running" || st.phase == "starting";
            if !running {
                st.active_mode = cfg.mode;
            }
            running
        };
        if was_running {
            self.append_log("检测到运行中修改配置，正在自动重启回家网关...");
            self.stop()?;
            thread::sleep(Duration::from_millis(350));
            self.start()?;
            return Ok(true);
        }
        Ok(false)
    }

    pub fn status(&self) -> StatusSnapshot {
        let cfg = store::load_config(&self.config_dir);
        let st = self.inner.lock().unwrap();
        let (rx_total, tx_total) = aggregate_traffic(&st.peers);
        let mode = if st.phase == "running" || st.phase == "starting" {
            st.active_mode
        } else {
            cfg.mode
        };
        StatusSnapshot {
            phase: st.phase.clone(),
            running: st.phase == "running" || st.phase == "starting",
            mode,
            mode_label: mode.label().to_string(),
            mode_summary: mode.summary().to_string(),
            home_lan: st.home_lan,
            dns_active: st.dns_active,
            sysproxy_active: st.sysproxy_active,
            has_secret: SecretStore::has_secret(),
            stale_dns_detected: st.stale_dns_detected,
            last_error: st.last_error.clone(),
            gateway_lan_ip: cfg.gateway_lan_ip,
            gateway_et_ip: cfg.gateway_et_ip,
            mihomo_port: cfg.mihomo_port,
            pac_port: cfg.pac_port,
            local_socks_port: cfg.local_socks_port,
            easytier_version: EASYTIER_VERSION.to_string(),
            platform: std::env::consts::OS.to_string(),
            peers: st.peers.clone(),
            node: st.node.clone(),
            rx_total,
            tx_total,
            secret_store_label: secret_store_label().to_string(),
        }
    }

    pub fn logs(&self) -> Vec<String> {
        self.inner.lock().unwrap().logs.iter().cloned().collect()
    }

    pub fn clear_logs(&self) {
        self.inner.lock().unwrap().logs.clear();
    }

    pub fn start(&self) -> Result<(), String> {
        {
            let st = self.inner.lock().unwrap();
            if st.phase == "running" || st.phase == "starting" {
                return Ok(());
            }
        }

        let cfg = store::load_config(&self.config_dir);
        let secret = SecretStore::get_secret()?;
        if secret.trim().is_empty() {
            let msg = "尚未配置 EasyTier 网络密钥，请先点击「配置」填写。".to_string();
            self.set_error(msg.clone());
            return Err(msg);
        }

        let core_bin = self.core_binary_path();
        let cli_bin = self.cli_binary_path();
        if !core_bin.is_file() || !cli_bin.is_file() {
            let msg = format!(
                "缺少 EasyTier 内置组件（{}）。请先执行 fetch:easytier 或重新下载完整安装包。",
                core_bin.display()
            );
            self.set_error(msg.clone());
            return Err(msg);
        }

        let home_lan = network::detect_home_lan(&cfg.gateway_lan_ip, cfg.mihomo_port);
        let resolved_hosts = network::resolve_peer_hosts(&cfg.peer_list());
        let resolved_stuns = network::resolve_stun_servers();
        let effective_peers = store::build_effective_peers(&cfg, home_lan, &resolved_hosts);

        // Pre-flight port conflict checks so occupied host ports (e.g. VMware vmnat :8080 or Clash Verge :7897)
        // never crash EasyTier with os error 10048 / 10013.
        let mihomo_free = network::is_local_tcp_port_available(cfg.mihomo_port);
        let pac_free = network::is_local_tcp_port_available(cfg.pac_port);
        let socks_free = network::is_local_tcp_port_available(cfg.local_socks_port);
        let rpc_portal = network::resolve_rpc_portal(DEFAULT_RPC_PORTAL);

        if cfg.mode != Mode::TransparentTun && !mihomo_free {
            let msg = format!(
                "本地端口 {} 已被其他程序（如 Clash Verge）占用。请关闭占用程序，或在「配置 → 高级网络参数」修改 Mihomo 端口；也可改用「整机透明网关 (TUN)」。",
                cfg.mihomo_port
            );
            self.set_error(msg.clone());
            return Err(msg);
        }

        let fwd = ForwardOptions {
            forward_mihomo: mihomo_free,
            forward_pac: pac_free,
            enable_socks: socks_free,
        };
        if !mihomo_free {
            self.append_log(&format!(
                "WARN: 本地端口 {} 已被占用，TUN 模式已自动跳过该本地转发（整机透明代理不受影响）。",
                cfg.mihomo_port
            ));
        }
        if !pac_free {
            self.append_log(&format!(
                "WARN: 本地端口 {} 已被占用（如 VMware vmnat），已自动跳过 PAC 本地端口转发。",
                cfg.pac_port
            ));
        }
        if !socks_free {
            self.append_log(&format!(
                "WARN: 本地端口 {} 已被占用，已自动跳过 SOCKS5 本地端口。",
                cfg.local_socks_port
            ));
        }
        if rpc_portal != DEFAULT_RPC_PORTAL {
            self.append_log(&format!("提示: RPC 默认端口已被占用，自动切换至 {rpc_portal}。"));
        }

        let args = store::build_easytier_args_with_options(
            &cfg,
            cfg.mode,
            &effective_peers,
            &resolved_stuns,
            &rpc_portal,
            cfg!(target_os = "macos"),
            fwd,
        );

        self.append_log(&format!(
            "准备启动 [{}] · {} · 预解析 {} 个中转域名 / {} 个 STUN",
            cfg.mode.label(),
            if home_lan { "在家局域网直连优先" } else { "在外模式" },
            resolved_hosts.len(),
            resolved_stuns.len()
        ));

        let gen = {
            let mut st = self.inner.lock().unwrap();
            st.phase = "starting".to_string();
            st.active_mode = cfg.mode;
            st.home_lan = home_lan;
            st.dns_active = false;
            st.sysproxy_active = false;
            st.last_error = None;
            st.peers.clear();
            st.node = None;
            st.poller_gen += 1;
            st.log_offsets.clear();
            st.active_rpc_portal = rpc_portal.clone();
            st.poller_gen
        };

        let result = match cfg.mode {
            Mode::TransparentTun => {
                self.start_tun_privileged(&cfg, &secret, &args, &core_bin, &cli_bin, &rpc_portal)
            }
            Mode::SystemProxy | Mode::LocalProxy => self.start_notun_user(&cfg, &secret, &args, &core_bin),
        };

        if let Err(err) = result {
            let mut st = self.inner.lock().unwrap();
            if st.poller_gen == gen {
                st.phase = "stopped".to_string();
                st.last_error = Some(err.clone());
                st.privileged_active = false;
                st.child = None;
                st.poller_gen += 1;
            }
            drop(st);
            self.append_log(&format!("启动失败: {err}"));
            return Err(err);
        }

        // Handle cancellation race if Stop/Save ran while waiting on the OS admin prompt.
        let cancelled = {
            let st = self.inner.lock().unwrap();
            st.poller_gen != gen
        };
        if cancelled {
            let _ = fs::write(self.state_dir.join("stop.flag"), "stop\n");
            return Ok(());
        }

        self.spawn_poller(gen, cfg, cli_bin, rpc_portal);
        Ok(())
    }

    fn start_notun_user(
        &self,
        cfg: &Config,
        secret: &str,
        args: &[String],
        core_bin: &Path,
    ) -> Result<(), String> {
        let mut cmd = Command::new(core_bin);
        cmd.args(args)
            .env("ET_NETWORK_SECRET", secret)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x08000000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("启动 easytier-core 失败: {e}"))?;

        if let Some(stdout) = child.stdout.take() {
            let inner = Arc::clone(&self.inner);
            thread::spawn(move || pipe_reader(stdout, inner, "easytier"));
        }
        if let Some(stderr) = child.stderr.take() {
            let inner = Arc::clone(&self.inner);
            thread::spawn(move || pipe_reader(stderr, inner, "easytier"));
        }

        {
            let mut st = self.inner.lock().unwrap();
            st.child = Some(child);
            st.privileged_active = false;
            st.phase = "running".to_string();
        }

        if cfg.mode == Mode::SystemProxy {
            match sysproxy::apply_system_proxy(&self.state_dir, cfg.mihomo_port) {
                Ok(msg) => {
                    self.inner.lock().unwrap().sysproxy_active = true;
                    self.append_log(&msg);
                }
                Err(e) => {
                    self.append_log(&format!("WARN: {e}"));
                }
            }
        }
        Ok(())
    }

    fn start_tun_privileged(
        &self,
        cfg: &Config,
        secret: &str,
        args: &[String],
        core_bin: &Path,
        cli_bin: &Path,
        rpc_portal: &str,
    ) -> Result<(), String> {
        fs::create_dir_all(&self.state_dir).map_err(|e| format!("创建状态目录失败: {e}"))?;
        // Remove stale files first so leftover root-owned files never silently block writes.
        for fname in [
            "stop.flag",
            "dns_active.flag",
            "helper.pid",
            "helper.status",
            "helper.err.log",
            "easytier.log",
            "easytier.out.log",
            "easytier.err.log",
        ] {
            let _ = fs::remove_file(self.state_dir.join(fname));
        }
        for fname in ["easytier.log", "easytier.out.log", "easytier.err.log", "helper.err.log"] {
            let _ = fs::write(self.state_dir.join(fname), "");
        }
        let status_file = self.state_dir.join("helper.status");
        let _ = fs::write(&status_file, "starting");

        let args_file = self.state_dir.join("args.list");
        fs::write(&args_file, args.join("\n") + "\n")
            .map_err(|e| format!("写入启动参数失败: {e}"))?;

        let secret_file = self.state_dir.join("secret.env");
        write_private_file(&secret_file, secret)?;

        let parent_pid = std::process::id();

        #[cfg(target_os = "macos")]
        {
            let helper = self.helper_script_path("tun-helper.sh");
            if !helper.is_file() {
                let _ = fs::remove_file(&secret_file);
                return Err(format!("缺少 macOS 提权脚本: {}", helper.display()));
            }
            let shell_cmd = build_macos_launch_shell(
                &helper,
                &self.state_dir,
                parent_pid,
                &core_bin,
                &cli_bin,
                cfg.gateway_et_ip.trim(),
                rpc_portal,
            );
            let osa_script = format!(
                "do shell script \"{}\" with administrator privileges",
                osa_escape(&shell_cmd)
            );
            self.append_log("正在请求管理员授权以创建虚拟网卡并接管 DNS（停止/退出无需再次输入密码）...");
            let out = Command::new("osascript")
                .args(["-e", &osa_script])
                .output()
                .map_err(|e| {
                    let _ = fs::remove_file(&secret_file);
                    format!("调用 osascript 授权失败: {e}")
                })?;
            if !out.status.success() {
                let _ = fs::remove_file(&secret_file);
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                if err.contains("(-128)") || err.to_lowercase().contains("cancel") {
                    return Err("已取消管理员授权。你也可以切换为「仅本地代理」免授权使用。".to_string());
                }
                return Err(format!("管理员授权启动失败: {err}"));
            }
            self.append_log("管理员授权成功，TUN 助手已启动，正在等待 EasyTier 连接与 DNS 接管...");
            self.inner.lock().unwrap().privileged_active = true;
            return Ok(());
        }

        #[cfg(target_os = "windows")]
        {
            let helper = self.helper_script_path("tun-helper.ps1");
            if !helper.is_file() {
                let _ = fs::remove_file(&secret_file);
                return Err(format!("缺少 Windows 提权脚本: {}", helper.display()));
            }
            let ps_args = format!(
                "-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File \"{}\" -StateDir \"{}\" -ParentPid {} -CoreBin \"{}\" -CliBin \"{}\" -GatewayEtIp \"{}\" -TunName \"{}\" -RpcPortal \"{}\"",
                helper.display(),
                self.state_dir.display(),
                parent_pid,
                core_bin.display(),
                cli_bin.display(),
                cfg.gateway_et_ip.trim(),
                store::WINDOWS_TUN_NAME,
                rpc_portal
            );
            let launcher = format!(
                "Start-Process -FilePath 'powershell.exe' -Verb RunAs -WindowStyle Hidden -ArgumentList '{}'",
                ps_args.replace('\'', "''")
            );
            self.append_log("正在请求 Windows UAC 授权以创建 Wintun 网卡并配置防泄漏 NRPT DNS...");
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x08000000;
            let out = Command::new("powershell.exe")
                .creation_flags(CREATE_NO_WINDOW)
                .args(["-NoProfile", "-NonInteractive", "-Command", &launcher])
                .output()
                .map_err(|e| {
                    let _ = fs::remove_file(&secret_file);
                    format!("发起 UAC 提权失败: {e}")
                })?;
            if !out.status.success() {
                let _ = fs::remove_file(&secret_file);
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                return Err(format!("管理员授权已取消或失败: {err}"));
            }
            self.inner.lock().unwrap().privileged_active = true;
            return Ok(());
        }

        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            let _ = (cfg, secret, args, core_bin, cli_bin, parent_pid, secret_file);
            Err("当前操作系统暂不支持内置 TUN 提权助手".to_string())
        }
    }

    pub fn stop(&self) -> Result<(), String> {
        let (child_opt, was_priv, was_sysproxy) = {
            let mut st = self.inner.lock().unwrap();
            st.phase = "stopping".to_string();
            st.poller_gen += 1;
            (st.child.take(), st.privileged_active, st.sysproxy_active)
        };

        if let Some(mut child) = child_opt {
            self.append_log("正在停止 easytier-core...");
            let _ = child.kill();
            let _ = child.wait();
        }

        if was_priv {
            self.append_log("正在通知 TUN 助手停止并恢复系统 DNS...");
            let stop_file = self.state_dir.join("stop.flag");
            let _ = fs::write(&stop_file, "stop\n");
            let deadline = Instant::now() + Duration::from_secs(7);
            while Instant::now() < deadline {
                let status = fs::read_to_string(self.state_dir.join("helper.status"))
                    .unwrap_or_default();
                if status.trim() == "stopped" || status.trim().starts_with("error:") {
                    break;
                }
                let pid_path = self.state_dir.join("helper.pid");
                match read_pid_file(&pid_path) {
                    Some(pid) if !is_pid_alive(pid) => break,
                    None => break,
                    Some(_) => {}
                }
                thread::sleep(Duration::from_millis(200));
            }
            let _ = fs::remove_file(self.state_dir.join("secret.env"));
            let _ = fs::remove_file(&stop_file);
        }

        if was_sysproxy || sysproxy::has_stale_sysproxy_backup(&self.state_dir) {
            if let Err(e) = sysproxy::restore_system_proxy(&self.state_dir) {
                self.append_log(&format!("WARN: 恢复系统代理失败: {e}"));
            } else {
                self.append_log("已恢复原系统代理设置。");
            }
        }

        let stale = detect_stale_dns(&self.state_dir);
        let mut st = self.inner.lock().unwrap();
        st.phase = "stopped".to_string();
        st.privileged_active = false;
        st.dns_active = false;
        st.sysproxy_active = false;
        st.stale_dns_detected = stale;
        st.peers.clear();
        st.node = None;
        drop(st);
        self.append_log("回家网关已停止。");
        Ok(())
    }

    pub fn recover_dns(&self) -> Result<String, String> {
        #[cfg(target_os = "macos")]
        {
            let backup_file = self.state_dir.join("dns_backup.json");
            let py = r#"
import json, os, subprocess, sys
path = sys.argv[1]
if os.path.isfile(path):
    d = json.load(open(path, "r", encoding="utf-8"))
    svc = (d.get("service") or "").strip()
    servers = d.get("servers") or ["Empty"]
    if not servers:
        servers = ["Empty"]
    cmd = ["networksetup", "-setdnsservers", svc] + [str(s) for s in servers]
    subprocess.run(cmd, check=True)
else:
    dev = subprocess.check_output(["route", "-n", "get", "default"], text=True)
    iface = next((l.split(":",1)[1].strip() for l in dev.splitlines() if l.strip().startswith("interface:")), "")
    order = subprocess.check_output(["networksetup", "-listnetworkserviceorder"], text=True)
    cur = ""
    svc = ""
    for l in order.splitlines():
        t = l.strip()
        if t.startswith("(") and ") " in t:
            cur = t.split(") ",1)[1].strip()
        if f"Device: {iface})" in t and cur:
            svc = cur
            break
    if svc:
        subprocess.run(["networksetup", "-setdnsservers", svc, "Empty"], check=True)
subprocess.run(["dscacheutil", "-flushcache"], check=False)
subprocess.run(["killall", "-HUP", "mDNSResponder"], check=False)
"#;
            let cmd = format!(
                "/usr/bin/python3 -c {} {}",
                sh_quote(py),
                sh_quote(&backup_file.to_string_lossy())
            );
            let osa = format!(
                "do shell script \"{}\" with administrator privileges",
                osa_escape(&cmd)
            );
            let out = Command::new("osascript")
                .args(["-e", &osa])
                .output()
                .map_err(|e| format!("恢复 DNS 失败: {e}"))?;
            if !out.status.success() {
                return Err(format!(
                    "恢复 DNS 失败或已取消: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                ));
            }
            let _ = fs::remove_file(&backup_file);
            let _ = fs::remove_file(self.state_dir.join("dns_active.flag"));
            self.inner.lock().unwrap().stale_dns_detected = false;
            self.append_log("已成功恢复 macOS 系统 DNS。");
            return Ok("已恢复 macOS 系统 DNS".to_string());
        }

        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x08000000;
            let ps = r#"Get-DnsClientNrptRule -ErrorAction SilentlyContinue | Where-Object { $_.Comment -eq 'HomeAgentDNS' } | ForEach-Object { Remove-DnsClientNrptRule -Name $_.Name -Force -ErrorAction SilentlyContinue }; ipconfig /flushdns | Out-Null"#;
            let launcher = format!(
                "Start-Process -FilePath 'powershell.exe' -Verb RunAs -Wait -WindowStyle Hidden -ArgumentList '-NoProfile -NonInteractive -Command \"{}\"'",
                ps.replace('\'', "''")
            );
            let out = Command::new("powershell.exe")
                .creation_flags(CREATE_NO_WINDOW)
                .args(["-NoProfile", "-NonInteractive", "-Command", &launcher])
                .output()
                .map_err(|e| format!("清理 NRPT DNS 失败: {e}"))?;
            if !out.status.success() {
                return Err(format!(
                    "恢复 DNS 失败: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                ));
            }
            let _ = fs::remove_file(self.state_dir.join("dns_active.flag"));
            self.inner.lock().unwrap().stale_dns_detected = false;
            self.append_log("已清理 HomeAgentDNS NRPT 规则并刷新 DNS 缓存。");
            return Ok("已恢复 Windows DNS 设置".to_string());
        }

        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            Ok("无需恢复".to_string())
        }
    }

    fn spawn_poller(&self, gen: u64, cfg: Config, cli_bin: PathBuf, rpc_portal: String) {
        let inner = Arc::clone(&self.inner);
        let state_dir = self.state_dir.clone();
        thread::spawn(move || {
            let mut tick: u32 = 0;
            loop {
                {
                    let st = inner.lock().unwrap();
                    if st.poller_gen != gen || st.phase == "stopped" || st.phase == "stopping" {
                        break;
                    }
                }

                // Tail helper log + helper launch stderr + EasyTier stdout/stderr so errors always surface in UI Logs
                for fname in ["helper.err.log", "easytier.log", "easytier.out.log", "easytier.err.log"] {
                    let log_path = state_dir.join(fname);
                    if !log_path.is_file() {
                        continue;
                    }
                    let prev_offset = *inner.lock().unwrap().log_offsets.get(fname).unwrap_or(&0);
                    if let Ok(mut f) = File::open(&log_path) {
                        if let Ok(meta) = f.metadata() {
                            if meta.len() > prev_offset && f.seek(SeekFrom::Start(prev_offset)).is_ok() {
                                let mut buf = Vec::new();
                                if f.read_to_end(&mut buf).is_ok() && !buf.is_empty() {
                                    let text = String::from_utf8_lossy(&buf);
                                    let mut st = inner.lock().unwrap();
                                    st.log_offsets
                                        .insert(fname.to_string(), prev_offset + buf.len() as u64);
                                    let prefix = match fname {
                                        "easytier.err.log" => "[easytier] ",
                                        "helper.err.log" => "[helper] ",
                                        _ => "",
                                    };
                                    for ln in text.lines() {
                                        let tr = ln.trim();
                                        if !tr.is_empty() {
                                            push_log(&mut st.logs, &format!("{prefix}{tr}"));
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                // Check liveness of child or privileged helper
                let helper_status = fs::read_to_string(state_dir.join("helper.status"))
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                let dns_active = state_dir.join("dns_active.flag").is_file();
                let helper_pid = read_pid_file(&state_dir.join("helper.pid"));

                let mut exited_error: Option<String> = None;
                {
                    let mut st = inner.lock().unwrap();
                    if st.poller_gen != gen {
                        break;
                    }
                    if st.privileged_active {
                        if helper_status == "running" {
                            st.phase = "running".to_string();
                        } else if helper_status.starts_with("error:") {
                            exited_error = Some(format!("TUN 助手启动异常 ({helper_status})，请查看日志"));
                        } else if helper_status == "stopped" && tick > 2 {
                            exited_error = Some("TUN 助手已退出，DNS 已自动恢复".to_string());
                        } else if helper_status == "starting" || helper_status.is_empty() {
                            if let Some(pid) = helper_pid {
                                if tick >= 1 && !is_pid_alive(pid) {
                                    exited_error = Some(
                                        "TUN 助手启动后意外退出（未进入运行态），请查看日志排查。".to_string(),
                                    );
                                }
                            }
                            if exited_error.is_none() && tick >= 15 {
                                exited_error = Some(
                                    "TUN 助手启动超时（45 秒仍未就绪），请查看日志或切换「仅本地代理」验证。".to_string(),
                                );
                            }
                        }
                        st.dns_active = dns_active;
                    } else if let Some(child) = st.child.as_mut() {
                        if let Ok(Some(exit)) = child.try_wait() {
                            exited_error = Some(format!("easytier-core 已退出 ({exit})"));
                        }
                    }
                }

                if let Some(msg) = exited_error {
                    let _ = sysproxy::restore_system_proxy(&state_dir);
                    let mut st = inner.lock().unwrap();
                    if st.poller_gen == gen {
                        st.phase = "stopped".to_string();
                        st.privileged_active = false;
                        st.child = None;
                        st.dns_active = false;
                        st.sysproxy_active = false;
                        st.last_error = Some(msg.clone());
                        st.peers.clear();
                        st.node = None;
                        push_log(&mut st.logs, &msg);
                    }
                    break;
                }

                // Query EasyTier RPC peer & node tables
                let peer_out = run_cli(&cli_bin, &["-p", &rpc_portal, "peer"]);
                let node_out = run_cli(&cli_bin, &["-p", &rpc_portal, "node"]);

                {
                    let mut st = inner.lock().unwrap();
                    if st.poller_gen != gen {
                        break;
                    }
                    if let Some(raw) = peer_out {
                        let parsed = store::parse_easytier_peer_table(&raw);
                        if !parsed.is_empty() {
                            st.peers = parsed;
                        }
                    }
                    if let Some(raw) = node_out {
                        if let Some(node) = store::parse_easytier_node_table(&raw) {
                            st.node = Some(node);
                        }
                    }
                }

                // Refresh home LAN badge every ~15s
                if tick > 0 && tick % 5 == 0 {
                    let home = network::detect_home_lan(&cfg.gateway_lan_ip, cfg.mihomo_port);
                    let mut st = inner.lock().unwrap();
                    if st.poller_gen == gen {
                        st.home_lan = home;
                    }
                }

                tick = tick.wrapping_add(1);
                thread::sleep(Duration::from_secs(3));
            }
        });
    }

    fn core_binary_path(&self) -> PathBuf {
        let name = if cfg!(target_os = "windows") {
            "easytier-core.exe"
        } else {
            "easytier-core"
        };
        self.resources_dir.join("easytier").join(name)
    }

    fn cli_binary_path(&self) -> PathBuf {
        let name = if cfg!(target_os = "windows") {
            "easytier-cli.exe"
        } else {
            "easytier-cli"
        };
        self.resources_dir.join("easytier").join(name)
    }

    #[allow(dead_code)]
    fn helper_script_path(&self, filename: &str) -> PathBuf {
        self.resources_dir.join("scripts").join(filename)
    }

    fn set_error(&self, msg: String) {
        let mut st = self.inner.lock().unwrap();
        st.last_error = Some(msg.clone());
        push_log(&mut st.logs, &msg);
    }

    fn append_log(&self, msg: &str) {
        let mut st = self.inner.lock().unwrap();
        push_log(&mut st.logs, msg);
    }
}

fn secret_store_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "macOS 钥匙串"
    } else if cfg!(target_os = "windows") {
        "Windows 凭据管理器"
    } else {
        "系统凭据库"
    }
}

fn now_hms() -> String {
    Local::now().format("%H:%M:%S").to_string()
}

fn push_log(logs: &mut VecDeque<String>, raw: &str) {
    let clean = store::redact_secrets(raw);
    let line = if clean.starts_with('[') {
        clean
    } else {
        format!("[{}] {}", now_hms(), clean)
    };
    logs.push_back(line);
    while logs.len() > MAX_LOG_LINES {
        logs.pop_front();
    }
}

fn pipe_reader<R: Read>(reader: R, inner: Arc<Mutex<InnerState>>, tag: &str) {
    let br = BufReader::new(reader);
    for line in br.lines().flatten() {
        let tr = line.trim();
        if tr.is_empty() {
            continue;
        }
        let mut st = inner.lock().unwrap();
        push_log(&mut st.logs, &format!("[{tag}] {tr}"));
    }
}

fn run_cli(cli_bin: &Path, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new(cli_bin);
    cmd.args(args);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).to_string())
}

fn read_pid_file(path: &Path) -> Option<u32> {
    fs::read_to_string(path).ok()?.trim().parse::<u32>().ok()
}

fn is_pid_alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        return Command::new("ps")
            .args(["-p", &pid.to_string(), "-o", "pid="])
            .output()
            .map(|o| o.status.success() && !String::from_utf8_lossy(&o.stdout).trim().is_empty())
            .unwrap_or(false);
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        true
    }
}

fn detect_stale_dns(state_dir: &Path) -> bool {
    let has_flag = state_dir.join("dns_active.flag").is_file()
        || state_dir.join("dns_backup.json").is_file();
    if !has_flag {
        return false;
    }
    match read_pid_file(&state_dir.join("helper.pid")) {
        Some(pid) => !is_pid_alive(pid),
        None => true,
    }
}

fn write_private_file(path: &Path, content: &str) -> Result<(), String> {
    fs::write(path, content).map_err(|e| format!("写入临时密钥文件失败: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = fs::Permissions::from_mode(0o600);
        let _ = fs::set_permissions(path, perms);
    }
    Ok(())
}

fn aggregate_traffic(peers: &[MeshPeer]) -> (String, String) {
    let mut rx_bytes = 0f64;
    let mut tx_bytes = 0f64;
    for p in peers {
        if !p.is_local {
            rx_bytes += parse_size_bytes(&p.rx);
            tx_bytes += parse_size_bytes(&p.tx);
        }
    }
    (format_bytes(rx_bytes), format_bytes(tx_bytes))
}

fn parse_size_bytes(raw: &str) -> f64 {
    let t = raw.trim();
    if t.is_empty() || t == "-" {
        return 0.0;
    }
    let mut parts = t.split_whitespace();
    let num: f64 = match parts.next().and_then(|s| s.parse().ok()) {
        Some(n) => n,
        None => return 0.0,
    };
    let unit = parts.next().unwrap_or("B").to_uppercase();
    let mult = match unit.as_str() {
        "B" => 1.0,
        "KB" | "KIB" => 1024.0,
        "MB" | "MIB" => 1024.0 * 1024.0,
        "GB" | "GIB" => 1024.0 * 1024.0 * 1024.0,
        _ => 1.0,
    };
    num * mult
}

fn format_bytes(bytes: f64) -> String {
    if bytes >= 1024.0 * 1024.0 * 1024.0 {
        format!("{:.2}GB", bytes / (1024.0 * 1024.0 * 1024.0))
    } else if bytes >= 1024.0 * 1024.0 {
        format!("{:.1}MB", bytes / (1024.0 * 1024.0))
    } else if bytes >= 1024.0 {
        format!("{:.1}KB", bytes / 1024.0)
    } else {
        format!("{:.0}B", bytes)
    }
}

#[allow(dead_code)]
fn build_macos_launch_shell(
    helper: &Path,
    state_dir: &Path,
    parent_pid: u32,
    core_bin: &Path,
    cli_bin: &Path,
    gateway_et_ip: &str,
    rpc_portal: &str,
) -> String {
    let err_log = state_dir.join("helper.err.log");
    let pid_file = state_dir.join("helper.pid");
    let helper_q = sh_quote(&helper.to_string_lossy());
    let state_q = sh_quote(&state_dir.to_string_lossy());
    let core_q = sh_quote(&core_bin.to_string_lossy());
    let cli_q = sh_quote(&cli_bin.to_string_lossy());
    let gw_q = sh_quote(gateway_et_ip);
    let rpc_q = sh_quote(rpc_portal);
    let err_q = sh_quote(&err_log.to_string_lossy());
    let pid_q = sh_quote(&pid_file.to_string_lossy());
    format!(
        "/bin/mkdir -p {state_q}; : > {err_q}; /usr/bin/nohup /bin/bash {helper_q} {state_q} {parent_pid} {core_q} {cli_q} {gw_q} {rpc_q} </dev/null >>{err_q} 2>&1 & HPID=$!; echo \"$HPID\" > {pid_q}; /bin/sleep 0.5; if ! kill -0 \"$HPID\" 2>/dev/null; then echo 'TUN 助手启动后立即退出：' >&2; /usr/bin/tail -n 20 {err_q} >&2; exit 1; fi"
    )
}

#[allow(dead_code)]
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

#[allow(dead_code)]
fn osa_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macos_launch_shell_captures_stderr_and_verifies_pid() {
        let cmd = build_macos_launch_shell(
            Path::new("/Applications/Home Agent.app/Contents/Resources/scripts/tun-helper.sh"),
            Path::new("/Users/a b/Library/Application Support/top.lanagent.homeagent/state"),
            12345,
            Path::new("/Applications/Home Agent.app/Contents/Resources/easytier/easytier-core"),
            Path::new("/Applications/Home Agent.app/Contents/Resources/easytier/easytier-cli"),
            "10.100.0.2",
            "127.0.0.1:15889",
        );
        assert!(cmd.contains("</dev/null"));
        assert!(cmd.contains("helper.err.log"));
        assert!(cmd.contains("helper.pid"));
        assert!(cmd.contains("kill -0 \"$HPID\""));
        assert!(!cmd.contains(">/dev/null 2>&1"));
    }
}
