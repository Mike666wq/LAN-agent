# EasyTier 回家透明网关（在外复用家中 Mihomo）

在外出差、使用 4G/5G 或外部 Wi-Fi 时，可通过 **EasyTier 组网** 将手机/平板流量安全送回家里的 Linux Mint（示例 `192.168.31.60` / `10.100.0.2`），直接复用家中 Mihomo 的规则、节点池与无污染 DNS。

```mermaid
flowchart LR
    Phone["Android 手机 / 平板<br/>home-agent (VpnService + mapdns)"] -->|"EasyTier P2P<br/>(失败则经中转)"| Mint["Linux Mint<br/>et0 10.100.0.2/24"]
    Mint -->|":7897 / Meta TUN"| Mihomo["Mihomo 分流与远程 DoH"]
    Mint -->|"mint_easytier_nat SNAT"| LAN["家庭局域网<br/>192.168.31.0/24"]
    Mihomo --> Direct["国内 / 内网直连"]
    Mihomo --> Proxy["海外节点池"]
```

## 1. 服务端（Linux Mint）配置

1. **Mihomo 防回环规则**（已纳入公开策略）：
   - `server/policy.json` 增加 `PROCESS-NAME,easytier-core,DIRECT`，防止 EasyTier 的 STUN/P2P/中转探测流量走海外代理污染公网 IP。
   - `server/gateway_profile.py` 的 `tun.route-exclude-address` 已排除 `10.100.0.0/24`。
2. **EasyTier 子网代理与出口节点**：
   - 参考 [`easytier/default.conf.example`](../easytier/default.conf.example) 配置 `/opt/easytier/config/default.conf`（`[[proxy_network]] cidr = "192.168.31.0/24"`、`enable_exit_node = true`、`proxy_forward_by_system = true`），替换自己的 `network_name`、`network_secret` 与中转 `[[peer]]`。
3. **持久化局域网 SNAT**：
   - 将 [`easytier/easytier-nat.nft`](../easytier/easytier-nat.nft) 放到 `/opt/easytier/easytier-nat.nft`。
   - 将 [`easytier/easytier-nat.service-dropin.conf`](../easytier/easytier-nat.service-dropin.conf) 放到 `/etc/systemd/system/easytier@default.service.d/nat.conf`，然后执行：
     ```bash
     systemctl daemon-reload && systemctl restart easytier@default
     ```
4. **网关防火墙放行 `et0 ↔ Meta` 与 `et0 ↔ wlo1`，并修复 Mihomo 访问本机 Docker 端口**：
   - 更新 `/opt/mint-gateway/mint-gateway` 为仓库最新版 [`gateway/mint-gateway`](../gateway/mint-gateway) 并执行：
     ```bash
     /opt/mint-gateway/mint-gateway apply
     ```
   - 若 `mint` 上存在 `8001:` 策略路由排除中转服务器 IP，`mint-gateway` 会自动为局域网客户端补充对称转发与 masquerade 规则。
   - 同时会在 `nat/OUTPUT` 顶部插入 `-m cgroup --path system.slice/mihomo.service -m addrtype --dst-type LOCAL -j RETURN`，避免 Mihomo（`interface-name: wlo1`）访问本机 Docker 映射端口时被 Docker DNAT 到桥接网段后错发 `wlo1` 导致 `502`/超时。

> 服务端验证：从另一台 EasyTier 节点测试 `10.100.0.2:7897` 与 `192.168.31.60:7897` 应可达，并能通过 `curl -x http://10.100.0.2:7897 https://www.baidu.com` 返回 `200 OK`。

## 2. 推荐客户端：`home-agent`（Android ARM64）

本仓库提供独立精简版 Android 客户端 [`android/home-agent/`](../android/home-agent/)（约 8.1 MB，无 Root），可从 GitHub **Releases** 下载 `home-agent-v1.0.1-arm64.apk`（附 `SHA256SUMS.txt`）。

**为什么推荐 `home-agent` 而不是只填官方 EasyTier App 的出口节点？**
- 官方 Android EasyTier App 目前没有自定义上游 DoH/DNS 选项，且系统「私人 DNS」会绕过 VPN 在 5G 裸网卡探测 `dns.google:853` / `one.one.one.one:853`，在国内蜂窝网络下会持续报错或发生 DNS 污染。
- `home-agent` 内部采用 **Android `VpnService` + `hev-socks5-tunnel`（内置 `mapdns`）+ EasyTier 2.6.4 `--no-tun`**：
  - 域名查询直接由 `mapdns` 映射后通过 SOCKS5 **原样交给家中 Mint Mihomo 做远程解析**，5G/Wi-Fi 全 App **零 DNS 污染**。
  - 启动前自动用 Android `InetAddress` 预解析中转域名与 STUN IPv4（避开 Android 缺少 `/etc/resolv.conf` 导致静态 musl 二进制解析超时的问题），并禁用 `SO_BINDTODEVICE("lo")` 兼容旧内核（如 Linux 4.4）。
  - 在家局域网自动优先直连 `192.168.31.60:11010`（延迟 <10ms），并在局域网内探测 Mihomo `:7897` 避免频繁触碰 EasyTier `:11010` 监听日志；在外自动走预解析的中转地址。
  - 每台设备首次启动自动生成并持久化唯一 `--machine-id <UUID>`，避免 Android 缺少 `/etc/machine-id` 导致多设备身份抖动。
  - 配置弹窗内建 `/24` 网段一致性警告（防止虚拟 IP 与网关 IP 不同网段导致回包无法路由），且运行中保存配置会自动重启回家网关。
  - `network_secret` 使用 `AndroidKeyStore` AES-256-GCM 硬件加密保存，不写入明文文件。

**首次使用步骤**：
1. 安装 `home-agent-v1.0.1-arm64.apk` 并打开。
2. 点击 **配置**，填写：
   - **EasyTier 网络名**：与服务端 `network_name` 一致。
   - **EasyTier 网络密钥**：与服务端 `network_secret` 一致（可在服务端执行 `grep network_secret /opt/easytier/config/default.conf` 查看）。
   - 展开 **高级网络参数 ▸**，修改 **初始节点 (peers)** 为你的中转地址（如 `tcp://your-relay.example:11010,udp://your-relay.example:11010`），确认 **平板/手机虚拟 IPv4** 不与现有设备冲突、**Mint 局域网 IP / EasyTier IP** 与服务端一致。
3. 保存后点击 **一键启动**，首次会弹出系统 VPN 授权对话框，点击确定即可。

## 3. 如果继续使用官方 EasyTier Android App

1. **最省心（显式系统代理）**：保持 EasyTier 组网连接，不填出口节点；在 Wi-Fi/App 代理中填写 `10.100.0.2:7897`（HTTP/SOCKS5 通用）或 PAC `http://10.100.0.2:8080/proxy.pac`。
2. **整机透明（出口节点）**：除填写 **出口节点 = `10.100.0.2`** 外，必须在 **自定义/手动路由** 中加入 `0.0.0.0/0`；由于 Android 系统「私人 DNS」在 5G 下会绕开 VPN 探测被拦截的 `853` 端口，请保持系统私人 DNS 为关闭，改在 **Chrome/Edge 开启「安全 DNS（DoH）」** 或直接使用上方的 **`home-agent`** 客户端。

## 4. 安全与隐私说明

- 本仓库所有公开配置和 APK 默认值均使用占位地址（`10.100.0.0/24`、`10.100.0.2`、`relay.example.com`），不包含任何个人域名、真实公网 IP 或密钥。
- 请务必妥善保管 `network_secret`，并仅在可信的私有组网中启用 `enable_exit_node = true`。
