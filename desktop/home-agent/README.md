# Home Agent Desktop (macOS / Windows)

基于 **Tauri v2 + EasyTier v2.6.4** 的跨平台回家透明网关桌面客户端，与 [Android `home-agent`](../../android/home-agent/README.md) 共享一致的暗色控制台体验与参数规范。完整服务端与多机部署见 [EasyTier 回家透明网关](../../docs/easytier-home-gateway.md)。

## 三种运行模式

| 模式 | 权限要求 | 整机透明 | DNS 策略 | 适用场景 |
|---|---|---|---|---|
| **整机透明网关 (TUN，推荐)** | 启动时授权 1 次（停止/退出免弹窗） | 是 | macOS 切换当前网络 DNS → Mint `:53`；Windows 写入全局 NRPT 规则防止 SMHNR 泄漏 | 在外使用笔记本，全系统 App 与终端零污染分流 |
| **系统代理** | Windows 零 UAC / macOS 按系统策略 | 浏览器与支持系统代理的 App | 不改系统 DNS（域名经 `:7897` 远端解析） | 不想创建虚拟网卡时 |
| **仅本地代理** | 零权限 | 否 | 不改系统网络 | 仅给特定浏览器 / 终端配置 `127.0.0.1:7897` 或 PAC `:8080` |

## 安全与可靠性设计

- **`network_secret` 不落明文**：通过系统凭据库（macOS 钥匙串 / Windows 凭据管理器）保存；启动 EasyTier 时仅经环境变量 `ET_NETWORK_SECRET` 传入（TUN 提权助手通过短暂的 `0600` `secret.env` 读取后立即删除），绝不出现在进程参数、配置文件或日志中。
- **单次提权，自动回滚 DNS**：`tun-helper.sh`（macOS）/ `tun-helper.ps1`（Windows）常驻监控 `stop.flag`、父进程 PID 与 EasyTier PID，无论点击「停止」、从托盘退出还是主进程意外终止，都会自动停止内核并恢复原系统 DNS。
- **崩溃残留恢复**：若强杀导致残留 `dns_backup.json` / `HomeAgentDNS` NRPT 规则，下次启动首页顶部会弹出「一键恢复 DNS」横幅（配置弹窗 → 高级参数中也保留手动入口）。
- **防回环 & 预解析**：启动前预解析中转域名与国内 STUN IPv4；macOS 由内核自动分配 `utunN`（不硬编码 `--dev-name et0`），Windows 固定使用 `HomeAgentTUN` + 官方 `wintun.dll`。
- **多设备共存**：每台桌面端自动生成并持久化唯一 `--machine-id` UUID，与手机、平板同时在线互不冲突。

## 首次运行说明

- **macOS**：安装包为本地/CI 自签名构建，未经过 Apple Notarization 公证。首次打开如提示「已损坏」或「无法验证开发者」，在终端执行：
  ```bash
  xattr -cr "/Applications/Home Agent.app"
  ```
  或在「系统设置 → 隐私与安全性」点击「仍要打开」。
- **Windows**：如 SmartScreen 提示未知发布者，点击「更多信息 → 仍要运行」。`setup.exe` 默认以当前用户安装（无需管理员）；绿色版 `.zip` 解压即可运行。

## 本地构建

依赖：Node.js 20+、Rust stable（`rustc` / `cargo`）。

```bash
cd desktop/home-agent
npm install
npm run fetch:easytier   # 自动下载当前平台的 EasyTier v2.6.4 并（macOS）ad-hoc 签名
npm test                 # 运行 Rust 单元测试
npm run build            # 构建 .app/.dmg (macOS) 或 NSIS .exe (Windows)
```

> 发布资产（`.dmg` / `.exe` / `.zip` / `.apk`）由 GitHub Actions [`.github/workflows/release-home-agent.yml`](../../.github/workflows/release-home-agent.yml) 在推送 `home-agent-v*` 标签时统一构建并发布到 Releases。

## 上游组件许可

- [EasyTier](https://github.com/EasyTier/EasyTier) v2.6.4：Apache-2.0
- [Wintun](https://www.wintun.net/)（Windows 发行包内置）：MIT / WireGuard LLC
- [Tauri v2](https://v2.tauri.app/)：MIT / Apache-2.0
