# EasyTier 回家透明网关（在外复用家中 Mihomo）

在外出差、使用 4G/5G 或外部 Wi-Fi 时，可通过 **EasyTier 组网** 将手机/平板流量安全送回家里的 Linux Mint（示例 `192.168.31.60` / `10.100.0.2`），直接复用家中 Mihomo 的分流规则、节点池与无污染远程 DNS。

> 所有配置示例均采用占位地址（`10.100.0.0/24`、`relay.example.com`、`my-home-mesh`）。部署前请替换为自己的真实参数并妥善保管 `network_secret`。

---

## 1. 方案概览与接入方式对比

```mermaid
flowchart LR
    subgraph Remote["在外网络（4G / 5G / 外部 Wi-Fi）"]
        App["Android 手机 / 平板<br/>home-agent"] -->|"tun0 198.19.0.2/30<br/>mapdns 198.19.0.1:53"| Hev["hev-socks5-tunnel<br/>MTU 1360"]
        Hev -->|"SOCKS5 127.0.0.1:7897"| ETc["EasyTier 2.6.4<br/>--no-tun"]
    end
    ETc -->|"P2P 优先<br/>(失败经中转)"| ETs["Linux Mint<br/>et0 10.100.0.2/24"]
    ETs -->|":7897 / Meta TUN"| Mihomo["Mihomo 分流与远程 DoH"]
    ETs -->|"mint_easytier_nat SNAT"| LAN["家庭局域网<br/>192.168.31.0/24"]
    Mihomo --> Direct["国内 / 内网 / 宿主机 Docker 直连"]
    Mihomo --> Proxy["海外节点池"]
```

| 接入方式 | 是否占 VPN 槽位 | 全 App 透明 | 5G 零 DNS 污染 | 适用场景 |
|---|---|---|---|---|
| **`home-agent` · 整机透明 VPN（推荐）** | 是（免 Root） | 是 | **是**（内置 `mapdns`） | 手机/平板在外日常主力使用 |
| **`home-agent` · 仅本地代理** | 否 | 否 | 经代理请求无污染 | 已占用系统 VPN 或仅需给指定 App/终端走 `:7897` / `:8080` / `:10808` |
| **官方 EasyTier App · 显式代理** | 是 | 否（需手填代理） | 经代理请求无污染 | 仅浏览器/单个 App 手填 `10.100.0.2:7897` 或 PAC |
| **官方 EasyTier App · 出口节点** | 是 | 是（需加 `0.0.0.0/0`） | 否（需另配浏览器 DoH） | 已有官方 App 且不想安装独立客户端 |

**为什么不直接开启 Android 系统「私人 DNS」？**  
Android 系统的「私人 DNS（DoT `853`）」在部分蜂窝网络下会绕开 VPN 隧道，直接经物理 5G 网卡探测 `dns.google:853` 或 `one.one.one.one:853`。在国内 5G 环境下会被阻断，导致系统持续提示「无法连接私人 DNS 服务器」甚至断网。`home-agent` 通过 `hev-socks5-tunnel` 的 `mapdns` 将域名映射为虚拟 IP 并经 SOCKS5 **原样交给家中 Mihomo 做远程 DoH 解析**，既无需开启系统私人 DNS，也能在 5G 与 Wi-Fi 下保持零 DNS 污染。

---

## 2. 虚拟网段与多设备 IP 规划

所有加入同一 `network_name` 的设备**必须处于同一个 `/24` 虚拟网段**，且**每台设备的虚拟 IPv4 与 `--machine-id` 必须唯一**。否则 Mint 网关无法把回包正确路由到对应 `et0` 客户端，表现为「显示运行中但无网」或「多设备互踢」。

| 节点角色 | 示例主机名 | 虚拟 IPv4 | 说明 |
|---|---|---|---|
| 公网中转服务器（可选） | `relay-node` | `10.100.0.1/24` | 仅负责信令、打洞辅助与 P2P 失败时的流量中转 |
| 家中 Linux Mint 网关 | `mint` | `10.100.0.2/24` | 导出 `192.168.31.0/24` 子网并启用 `enable_exit_node = true` |
| 家中/办公 PC | `desktop` | `10.100.0.11/24` | 可互访家庭局域网与其它组网节点 |
| Android 平板 | `tablet` | `10.100.0.14/24` | 安装 `home-agent` 或内嵌控制台 |
| Android 手机 | `phone` | `10.100.0.20/24` | 安装 `home-agent` |

> 若更换了自定义网段（例如 `10.200.0.0/24`），请同步修改服务端 `default.conf`、`easytier-nat.nft`、`gateway/mint-gateway`、`server/gateway_profile.py` 的 `route-exclude-address` 以及客户端 `localVirtualIp` / `gatewayEtIp`。

---

## 3. 服务端部署步骤

### 3.1 部署公网中转服务器（可选）

如果家中宽带没有公网 IPv4 或双方均为对称 NAT，建议在公网 VPS 上部署 EasyTier 中转节点。先在云安全组与本机防火墙放行 **TCP/UDP `11010`**，然后使用 Docker 启动：

```bash
docker run -d \
  --name easytier \
  --restart unless-stopped \
  --network host \
  --cap-add NET_ADMIN \
  --device /dev/net/tun \
  easytier/easytier:v2.6.4 \
  --hostname relay-node \
  --ipv4 10.100.0.1/24 \
  --network-name my-home-mesh \
  --network-secret REPLACE_WITH_STRONG_SECRET \
  -l tcp://0.0.0.0:11010 \
  -l udp://0.0.0.0:11010
```

### 3.2 Linux Mint 安装 EasyTier 2.6.4 与配置文件

从 [EasyTier v2.6.4 Releases](https://github.com/EasyTier/EasyTier/releases/tag/v2.6.4) 下载对应架构的 `easytier-core` 与 `easytier-cli`（建议放到 `/opt/easytier/`）。

参考仓库示例 [`easytier/default.conf.example`](../easytier/default.conf.example) 创建 `/opt/easytier/config/default.conf`，关键字段说明如下：

| 配置项 | 示例值 | 作用 |
|---|---|---|
| `ipv4` | `"10.100.0.2/24"` | Mint 在虚拟组网中的固定 IP |
| `[[peer]]` | `"tcp://relay.example.com:11010"` / `udp://` | 指向公网中转节点，建议同时保留 TCP 与 UDP |
| `[network_identity]` | `network_name` / `network_secret` | 组网身份与加密密钥，所有节点必须完全一致 |
| `[[proxy_network]]` | `cidr = "192.168.31.0/24"` | 将家中局域网网段广播给组网内其它设备 |
| `enable_exit_node` | `true` | 允许可信客户端将 Mint 设为流量出口节点 |
| `proxy_forward_by_system` | `true` | 通过 Linux 系统网络栈转发子网代理流量（配合 `nftables` SNAT） |
| `dev_name` | `"et0"` | 固定虚拟网卡名，便于防火墙与路由规则引用 |

### 3.3 Mihomo 防回环配置

1. **防 EasyTier 流量走代理**：[`server/policy.json`](../server/policy.json) 已包含：
   ```text
   PROCESS-NAME,easytier-core,DIRECT
   ```
   防止 `easytier-core` 的 STUN/P2P 探测与中转握手被送入海外节点池，导致公网出口识别错误或无法打洞。
2. **排除虚拟网段**：[`server/gateway_profile.py`](../server/gateway_profile.py) 的 `tun.route-exclude-address` 已排除 `10.100.0.0/24`，避免 EasyTier 虚拟网段流量被 `Meta` TUN 劫持。

修改策略或重新生成配置后，请按 [服务端部署](deployment.md) 校验并重启 `mihomo`。

### 3.4 持久化局域网 SNAT 与网关防火墙

1. **安装持久化 `et0 → wlo1` SNAT**（确保组网设备访问 `192.168.31.x` 时源地址转换为 Mint 局域网 IP，无需修改路由器静态路由）：
   ```bash
   install -m 0644 easytier/easytier-nat.nft /opt/easytier/easytier-nat.nft
   mkdir -p /etc/systemd/system/easytier@default.service.d
   install -m 0644 easytier/easytier-nat.service-dropin.conf \
     /etc/systemd/system/easytier@default.service.d/nat.conf
   systemctl daemon-reload
   systemctl restart easytier@default
   ```
2. **更新并应用网关防火墙**（放行 `et0 ↔ Meta`、`et0 ↔ wlo1` 以及中转 IP `8001:` 排除规则）：
   ```bash
   install -m 0755 gateway/mint-gateway /opt/mint-gateway/mint-gateway
   /opt/mint-gateway/mint-gateway apply
   ```
3. **关于 `nat/OUTPUT` 的 `mihomo.service` cgroup 绕过规则**：  
   由于 Mihomo 网关配置了 `interface-name: wlo1`（出站 socket 绑定 `SO_BINDTODEVICE("wlo1")`），当客户端通过 `mint:7897` 访问 Mint 宿主机上的 Docker 映射端口（如 `:3000` WebUI 或其他自托管服务）时，Docker 默认的 `nat/OUTPUT` 规则会将目标 DNAT 到容器桥接网段（如 `172.24.0.x`），随后内核受 `wlo1` 绑定影响把包错发往路由器导致超时或 **`502 Bad Gateway`**。  
   新版 `gateway/mint-gateway apply` 会自动在 `nat/OUTPUT` 顶部插入：
   ```bash
   -m cgroup --path system.slice/mihomo.service -m addrtype --dst-type LOCAL -j RETURN
   ```
   使 Mihomo 访问本机监听地址时跳过 Docker DNAT，直接走 `docker-proxy` 正常连通。

> 如需排查或验证回滚行为，可执行 `/opt/mint-gateway/mint-gateway status` 查看当前状态。

### 3.5 服务端 5 项验收命令

在 Mint 或另一台组网 Linux 节点上依次执行：

```bash
# 1. 查看组网节点是否在线（应看到 mint 与 relay-node）
/opt/easytier/easytier-cli -p 127.0.0.1:15888 peer

# 2. 确认 et0 -> wlo1 持久化 SNAT 已生效
nft list table ip mint_easytier_nat

# 3. 确认 Mihomo 本机 Docker 绕过规则位于 nat/OUTPUT 的 DOCKER 跳转之前
iptables -t nat -S OUTPUT

# 4. 验证经 EasyTier 虚拟 IP 访问 Mihomo 代理正常
curl -sS -m 5 -x http://10.100.0.2:7897 -o /dev/null -w "baidu=%{http_code}\n" https://www.baidu.com/
curl -sS -m 5 -x http://10.100.0.2:7897 -o /dev/null -w "google=%{http_code}\n" https://www.google.com/

# 5. 若宿主机跑有 Docker Web 服务（示例 :3000），验证经 :7897 访问不超时/不报 502
curl -sS -m 5 -x http://10.100.0.2:7897 -o /dev/null -w "lan_docker=%{http_code}\n" http://192.168.31.60:3000/
```

---

## 4. Android 客户端 `home-agent`（v1.0.1）配置指南

`home-agent` 是本仓库自带的独立精简免 Root Android 客户端（约 8.1 MB，源码见 [`android/home-agent/README.md`](../android/home-agent/README.md)），可在 GitHub **Releases** 页面下载 `home-agent-v1.0.1-arm64.apk` 及 `SHA256SUMS.txt`：

```bash
sha256sum -c SHA256SUMS.txt
```

### 4.1 配置字段逐项说明

首次打开 App 点击 **配置**，按以下说明填写（展开 **高级网络参数 ▸** 可修改节点、IP 与端口）：

| 字段 | 示例 / 默认值 | 说明 |
|---|---|---|
| **运行模式** | `整机透明 VPN` | 推荐默认；若不想占 VPN 槽位则选 `仅本地代理` |
| **EasyTier 网络名** | `my-home-mesh` | 必须与服务端 `network_name` 完全一致 |
| **EasyTier 网络密钥** | （留空保留原值） | 必须与服务端 `network_secret` 一致；通过 `AndroidKeyStore` AES-256-GCM 硬件加密保存 |
| **初始节点 (peers)** | `tcp://relay.example.com:11010,udp://relay.example.com:11010` | 逗号分隔的中转节点 URI，支持域名或 IPv4 |
| **本机虚拟 IPv4** | `10.100.0.14/24` | 必须与服务端同一 `/24` 网段且每台设备唯一（如平板 `.14`、手机 `.20`） |
| **设备主机名** | `home-agent` | 在 `实时组网节点` 列表中显示的名称，建议改成如 `k70pro`、`tablet` |
| **Mint 局域网 IP** | `192.168.31.60` | 在家 Wi-Fi 时用于探测并优先直连家中网关 |
| **Mint EasyTier IP** | `10.100.0.2` | 流量转发目标（家中 Mint 的虚拟 IP） |
| **端口（Mihomo / PAC / SOCKS5）** | `7897` / `8080` / `10808` | 本地暴露的代理入口端口，通常保持默认即可 |

> 在服务端查看密钥命令：`grep network_secret /opt/easytier/config/default.conf`。

### 4.2 内建自动化与安全机制

- **唯一 `--machine-id` 持久化**：首次启动自动生成并保存每设备 UUID 传给 EasyTier，避免 Android 缺少 `/etc/machine-id` 导致多设备身份抖动。
- **`/24` 网段一致性警告**：保存配置时自动核验本机虚拟 IP 与 Mint EasyTier IP 是否在同一 `/24` 网段，防止因默认值未改导致无网。
- **保存配置自动重启**：网关运行中修改配置并保存后，会自动停止并以新配置重启隧道。
- **在家/在外智能探测**：仅当手机位于 `gatewayLanIp` 同局域网段时探测 Mihomo `:7897`（不再触碰服务端 EasyTier `:11010` 监听端口）；在家自动优先直连 `192.168.31.60:11010`，在外自动预解析中转域名与 STUN IPv4。
- **无损覆盖升级**：新版本使用相同签名覆盖安装时，`AndroidKeyStore` 加密密钥与配置均完整保留。

---

## 5. 官方 EasyTier Android App 兼容接入

如果暂时不方便安装 `home-agent`，也可以使用官方 EasyTier Android App：

1. **显式代理模式（推荐）**：不填写出口节点，仅正常组网；在 Wi-Fi 或支持的 App 中配置 HTTP/SOCKS5 代理 `10.100.0.2:7897`，或使用 PAC `http://10.100.0.2:8080/proxy.pac`。
2. **出口节点模式**：
   - 填写 **出口节点 = `10.100.0.2`**。
   - 在 **自定义/手动路由** 中添加 `0.0.0.0/0`（仅填出口节点不会自动接管全网路由）。
   - 关闭 Android 系统「私人 DNS」，改在 **Chrome/Edge 开启「安全 DNS（DoH）」**；如需系统级全 App 零 DNS 污染，建议切换回 `home-agent`。

---

## 6. 常见故障排查手册

| 现象 | 常见原因 | 解决方法 |
|---|---|---|
| **显示「运行中」，但手机/平板完全上不了网** | `localVirtualIp` 与 `gatewayEtIp` 不在同一 `/24` 网段（例如误留占位 `10.100.0.20` 而服务端是另一网段） | 升级到 `home-agent v1.0.1`（内置警告），将虚拟 IP 改到与服务端一致的 `/24` 网段 |
| **平板与手机同时开启时，只会在线一台** | 两台设备使用了相同的 `localVirtualIp` 或缺少唯一 `machine-id` | 给每台设备分配唯一虚拟 IP（如 `.14` / `.20`），并使用 `home-agent v1.0.1+`（持久化唯一 `--machine-id`） |
| **5G 下一直停在「正在发现节点…」或中转超时** | Android 无 `/etc/resolv.conf`，或 `easytier-core` 流量被代理/防火墙拦截 | 确认中转服务器 TCP/UDP `11010` 放行、服务端 Mihomo 含 `PROCESS-NAME,easytier-core,DIRECT`，并查看 `home-agent` 日志中的预解析 IP |
| **经 `:7897` 访问 Mint 本机 Docker 端口超时 / `502`** | Mihomo `interface-name: wlo1` 导致访问宿主机 IP 时被 Docker `nat/OUTPUT` DNAT 后错发 `wlo1` | 更新至仓库最新 `gateway/mint-gateway` 并执行 `mint-gateway apply`；另避免直接通过 `:7897` 代理请求 `10.100.0.2` 上的 Docker 端口（改用 `192.168.31.60` 或 SOCKS5 `:10808`） |
| **手机提示「无法连接私人 DNS 服务器」** | Android 系统开启了私人 DNS（DoT `853`），在 5G 下绕过 VPN 探测失败 | 关闭系统「私人 DNS」，直接使用 `home-agent`「整机透明 VPN」（内置 `mapdns` 远程无污染解析） |
| **在家 Wi-Fi 下仍显示「在外模式」或走中转** | Mint `:7897` 不可达或手机未处于同一 `192.168.31.x` 网段（如访客 Wi-Fi） | 确认手机连接主 Wi-Fi 且 Mint `mihomo` 监听 `*:7897` 放行局域网 |
| **旧内核 Android（如 Linux 4.4）启动即退出并报 `EPERM`** | 非 Root 进程执行 `SO_BINDTODEVICE("lo")` 被内核拒绝 | 使用 `home-agent`（已默认传入 `--bind-device false`、`0.0.0.0` 端口转发与 `--rpc-portal-whitelist 127.0.0.1,::1`） |
| **服务端日志每 5 秒出现 `:11010` 握手错误** | 旧版客户端（`v1.0.0`）在家探测逻辑直接 TCP connect `:11010` | 升级至 `home-agent v1.0.1+`（探测端口已改为 Mihomo `:7897` 且仅同网段执行） |

---

## 7. 安全与隐私边界

- 本仓库所有公开配置、文档与 `home-agent` 默认值均使用占位地址（`10.100.0.0/24`、`10.100.0.2`、`relay.example.com`），不包含真实公网 IP、个人域名或密钥。
- `enable_exit_node = true` 与 `[[proxy_network]]` 仅应在受信任的私有 `network_name` + 强随机 `network_secret` 组网内开启，切勿加入公共共享网络。
- 公开 Git 仓库不提交 `.so` / `.apk` 二进制产物；Release 中的 APK 内置未修改的官方 `EasyTier v2.6.4` 与 `hev-socks5-tunnel (sockstun v9.0)` ARM64 组件。
