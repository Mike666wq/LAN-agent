use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

const BACKUP_FILE: &str = "sysproxy_backup.json";

#[cfg(target_os = "macos")]
#[derive(Debug, Clone, Serialize, Deserialize)]
struct MacProxyBackup {
    service: String,
    web_enabled: bool,
    web_host: String,
    web_port: String,
    secure_enabled: bool,
    secure_host: String,
    secure_port: String,
    socks_enabled: bool,
    socks_host: String,
    socks_port: String,
}

#[cfg(target_os = "windows")]
#[derive(Debug, Clone, Serialize, Deserialize)]
struct WinProxyBackup {
    proxy_enable: u32,
    proxy_server: String,
    proxy_override: String,
}

#[cfg(target_os = "macos")]
pub fn apply_system_proxy(state_dir: &Path, port: u16) -> Result<String, String> {
    use std::process::Command;

    let svc = mac_active_service().ok_or_else(|| "未检测到当前默认网络服务".to_string())?;
    let (web_en, web_h, web_p) = mac_get_proxy(&svc, "-getwebproxy");
    let (sec_en, sec_h, sec_p) = mac_get_proxy(&svc, "-getsecurewebproxy");
    let (sock_en, sock_h, sock_p) = mac_get_proxy(&svc, "-getsocksfirewallproxy");

    let backup = MacProxyBackup {
        service: svc.clone(),
        web_enabled: web_en,
        web_host: web_h,
        web_port: web_p,
        secure_enabled: sec_en,
        secure_host: sec_h,
        secure_port: sec_p,
        socks_enabled: sock_en,
        socks_host: sock_h,
        socks_port: sock_p,
    };
    fs::create_dir_all(state_dir).map_err(|e| format!("创建状态目录失败: {e}"))?;
    let bjson = serde_json::to_string_pretty(&backup).map_err(|e| e.to_string())?;
    fs::write(state_dir.join(BACKUP_FILE), bjson).map_err(|e| e.to_string())?;

    let p = port.to_string();
    let cmds: &[&[&str]] = &[
        &["-setwebproxy", &svc, "127.0.0.1", &p],
        &["-setwebproxystate", &svc, "on"],
        &["-setsecurewebproxy", &svc, "127.0.0.1", &p],
        &["-setsecurewebproxystate", &svc, "on"],
        &["-setsocksfirewallproxy", &svc, "127.0.0.1", &p],
        &["-setsocksfirewallproxystate", &svc, "on"],
    ];
    for args in cmds {
        let out = Command::new("networksetup")
            .args(*args)
            .output()
            .map_err(|e| format!("执行 networksetup 失败: {e}"))?;
        if !out.status.success() {
            let _ = restore_system_proxy(state_dir);
            return Err(format!(
                "设置 macOS 系统代理失败（可能需要管理员授权，建议改用「仅本地代理」或「整机透明网关」）: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
    }
    Ok(format!("已将 macOS 系统代理 ({svc}) 指向 127.0.0.1:{port}"))
}

#[cfg(target_os = "macos")]
pub fn restore_system_proxy(state_dir: &Path) -> Result<(), String> {
    use std::process::Command;

    let path = state_dir.join(BACKUP_FILE);
    if !path.is_file() {
        return Ok(());
    }
    let raw = fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let b: MacProxyBackup = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    let svc = &b.service;

    if b.web_enabled && !b.web_host.is_empty() && !b.web_port.is_empty() {
        let _ = Command::new("networksetup")
            .args(["-setwebproxy", svc, &b.web_host, &b.web_port])
            .output();
    }
    let _ = Command::new("networksetup")
        .args(["-setwebproxystate", svc, if b.web_enabled { "on" } else { "off" }])
        .output();

    if b.secure_enabled && !b.secure_host.is_empty() && !b.secure_port.is_empty() {
        let _ = Command::new("networksetup")
            .args(["-setsecurewebproxy", svc, &b.secure_host, &b.secure_port])
            .output();
    }
    let _ = Command::new("networksetup")
        .args([
            "-setsecurewebproxystate",
            svc,
            if b.secure_enabled { "on" } else { "off" },
        ])
        .output();

    if b.socks_enabled && !b.socks_host.is_empty() && !b.socks_port.is_empty() {
        let _ = Command::new("networksetup")
            .args(["-setsocksfirewallproxy", svc, &b.socks_host, &b.socks_port])
            .output();
    }
    let _ = Command::new("networksetup")
        .args([
            "-setsocksfirewallproxystate",
            svc,
            if b.socks_enabled { "on" } else { "off" },
        ])
        .output();

    let _ = fs::remove_file(&path);
    Ok(())
}

#[cfg(target_os = "macos")]
fn mac_active_service() -> Option<String> {
    use std::process::Command;
    let route_out = Command::new("route").args(["-n", "get", "default"]).output().ok()?;
    let route_str = String::from_utf8_lossy(&route_out.stdout);
    let dev = route_str
        .lines()
        .find_map(|ln| ln.trim().strip_prefix("interface:"))
        .map(str::trim)?;
    if dev.is_empty() {
        return None;
    }
    let order_out = Command::new("networksetup")
        .arg("-listnetworkserviceorder")
        .output()
        .ok()?;
    let order_str = String::from_utf8_lossy(&order_out.stdout);
    let mut current_name = String::new();
    let needle = format!("Device: {dev})");
    for line in order_str.lines() {
        let t = line.trim();
        if t.starts_with('(') {
            if let Some(idx) = t.find(") ") {
                current_name = t[idx + 2..].trim().to_string();
            }
        }
        if t.contains(&needle) && !current_name.is_empty() {
            return Some(current_name);
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn mac_get_proxy(svc: &str, flag: &str) -> (bool, String, String) {
    use std::process::Command;
    let out = match Command::new("networksetup").args([flag, svc]).output() {
        Ok(o) => String::from_utf8_lossy(&o.stdout).to_string(),
        Err(_) => return (false, String::new(), String::new()),
    };
    let mut enabled = false;
    let mut host = String::new();
    let mut port = String::new();
    for line in out.lines() {
        let t = line.trim();
        if let Some(v) = t.strip_prefix("Enabled:") {
            enabled = v.trim().eq_ignore_ascii_case("yes");
        } else if let Some(v) = t.strip_prefix("Server:") {
            host = v.trim().to_string();
        } else if let Some(v) = t.strip_prefix("Port:") {
            port = v.trim().to_string();
        }
    }
    (enabled, host, port)
}

#[cfg(target_os = "windows")]
pub fn apply_system_proxy(state_dir: &Path, port: u16) -> Result<String, String> {
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE};
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key = hkcu
        .open_subkey_with_flags(
            r"Software\Microsoft\Windows\CurrentVersion\Internet Settings",
            KEY_READ | KEY_WRITE,
        )
        .map_err(|e| format!("打开注册表 Internet Settings 失败: {e}"))?;

    let backup = WinProxyBackup {
        proxy_enable: key.get_value("ProxyEnable").unwrap_or(0),
        proxy_server: key.get_value("ProxyServer").unwrap_or_default(),
        proxy_override: key.get_value("ProxyOverride").unwrap_or_default(),
    };
    fs::create_dir_all(state_dir).map_err(|e| format!("创建状态目录失败: {e}"))?;
    let bjson = serde_json::to_string_pretty(&backup).map_err(|e| e.to_string())?;
    fs::write(state_dir.join(BACKUP_FILE), bjson).map_err(|e| e.to_string())?;

    let server = format!("127.0.0.1:{port}");
    key.set_value("ProxyEnable", &1u32)
        .map_err(|e| format!("设置 ProxyEnable 失败: {e}"))?;
    key.set_value("ProxyServer", &server)
        .map_err(|e| format!("设置 ProxyServer 失败: {e}"))?;
    key.set_value("ProxyOverride", &"localhost;127.*;10.*;192.168.*;<local>")
        .map_err(|e| format!("设置 ProxyOverride 失败: {e}"))?;

    notify_windows_proxy_changed();
    Ok(format!("已将 Windows 用户系统代理指向 {server}（免管理员）"))
}

#[cfg(target_os = "windows")]
pub fn restore_system_proxy(state_dir: &Path) -> Result<(), String> {
    use winreg::enums::{HKEY_CURRENT_USER, KEY_WRITE};
    use winreg::RegKey;

    let path = state_dir.join(BACKUP_FILE);
    if !path.is_file() {
        return Ok(());
    }
    let raw = fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let b: WinProxyBackup = serde_json::from_str(&raw).map_err(|e| e.to_string())?;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if let Ok(key) = hkcu.open_subkey_with_flags(
        r"Software\Microsoft\Windows\CurrentVersion\Internet Settings",
        KEY_WRITE,
    ) {
        let _ = key.set_value("ProxyEnable", &b.proxy_enable);
        if b.proxy_server.is_empty() {
            let _ = key.delete_value("ProxyServer");
        } else {
            let _ = key.set_value("ProxyServer", &b.proxy_server);
        }
        if b.proxy_override.is_empty() {
            let _ = key.delete_value("ProxyOverride");
        } else {
            let _ = key.set_value("ProxyOverride", &b.proxy_override);
        }
        notify_windows_proxy_changed();
    }
    let _ = fs::remove_file(&path);
    Ok(())
}

#[cfg(target_os = "windows")]
fn notify_windows_proxy_changed() {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    const CREATE_NO_WINDOW: u32 = 0x08000000;
    let ps = r#"
Add-Type -TypeDefinition '
using System;
using System.Runtime.InteropServices;
public static class WinInet {
    [DllImport("wininet.dll", SetLastError = true)]
    public static extern bool InternetSetOption(IntPtr hInternet, int dwOption, IntPtr lpBuffer, int dwBufferLength);
}';
[WinInet]::InternetSetOption([IntPtr]::Zero, 39, [IntPtr]::Zero, 0) | Out-Null;
[WinInet]::InternetSetOption([IntPtr]::Zero, 37, [IntPtr]::Zero, 0) | Out-Null;
"#;
    let _ = Command::new("powershell.exe")
        .creation_flags(CREATE_NO_WINDOW)
        .args(["-NoProfile", "-NonInteractive", "-Command", ps])
        .output();
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn apply_system_proxy(_state_dir: &Path, _port: u16) -> Result<String, String> {
    Err("当前平台暂不支持自动系统代理".to_string())
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn restore_system_proxy(_state_dir: &Path) -> Result<(), String> {
    Ok(())
}

pub fn has_stale_sysproxy_backup(state_dir: &Path) -> bool {
    state_dir.join(BACKUP_FILE).is_file()
}
