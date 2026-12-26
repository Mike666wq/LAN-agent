# EasyTier 回家透明网关（多机参数对照与完整部署指南）

在外出差、使用 4G/5G 或外部 Wi-Fi 时，可通过 **EasyTier 2.6.4 虚拟组网** 将外出手机、平板、笔记本安全接入家中的 Linux Mint 网关（示例 `192.168.31.60` / `10.100.0.2`），直接复用家中 Mihomo 的分流规则、节点池、无污染远程 DoH 以及家庭局域网服务。

> 本文与 `easytier/` 目录下所有模板均使用脱敏占位参数（`10.100.0.0/24`、`relay.example.com`、`my-home-mesh`）。部署前请替换为自己的私有值并妥善保管 `network_secret`。

---

## 1. 总体拓扑与接入方式对比

```mermaid
flowchart LR
    subgraph Remote["在外网络（4G / 5G / 外部 Wi-Fi）"]
        Phone["Android 手机 / 平板<br/>home-agent (v1.0.1)"] -->|"tun0 198.19.0.2/30<br/>mapdns 198.19.0.1:53"| Hev["hev-socks5-tunnel<br/>MTU 1360"]
        Hev -->|"SOCKS5 127.0.0.1:7897"| ETc["EasyTier 2.6.4<br/>--no-tun --machine-id UUID"]
        PC["外出笔记本 / PC<br/>10.100.0.11/24"] -->|"EasyTier et0"| Relay
    end
    Relay["公网中转 VPS<br/>10.100.0.1/24<br/>TCP/UDP 11010"]
    ETc -->|"P2P 优先（失败经中转）"| ETs["Linux Mint 网关<br/>et0 10.100.0.2/24"]
    ETc -. "信令 / 中转" .-> Relay
    Relay -.-> ETs
    ETs -->|":7897 / Meta TUN"| Mihomo["Mihomo 分流 + 远程 DoH"]
    ETs -->|"mint_easytier_nat SNAT"| LAN["家庭局域网<br/>192.168.31.0/24"]
    Mihomo --> Direct["国内 / 内网 / 宿主机 Docker 直连"]
    Mihomo --> Proxy["海外节点池"]
```

| 客户端方案 | 是否占 VPN 槽位 | 全 App 透明 | 5G 零 DNS 污染 | 适用场景 |
|---|---|---|---|---|
| **`home-agent` · 整机透明 VPN（推荐）** | 是（免 Root） | 是 | **是**（内置 `mapdns`） | 在外手机 / 平板主力使用 |
| **`home-agent` · 仅本地代理** | 否 | 否 | 经代理请求无污染 | 已占用系统 VPN 或仅让指定 App/终端走 `:7897` / `:8080` / `:10808` |
| **PC EasyTier（Windows / macOS / Linux）** | 创建虚拟网卡 `et0` | 配合系统代理/PAC | 经 Mint 代理无污染 | 笔记本在外访问家中内网、SSH 与代理 |
| **官方 EasyTier App · 显式代理** | 是 | 否（需手填代理） | 经代理请求无污染 | 仅浏览器或单 App 配置 `10.100.0.2:7897` / PAC |
| **官方 EasyTier App · 出口节点** | 是 | 是（需加 `0.0.0.0/0`） | 否（需另配浏览器 DoH） | 已有官方 App 且不想装独立客户端 |

**为何不使用 Android 系统「私人 DNS」？**  
Android 系统的「私人 DNS（DoT `853`）」在部分蜂窝网络下会绕过 VPN，直接用物理 5G 网卡探测 `dns.google:853` / `one.one.one.one:853`，在国内 5G 下会被阻断导致持续报错甚至断网。`home-agent` 通过 `hev-socks5-tunnel` 的 `mapdns` 把域名查询映射为虚拟 IP，再经 SOCKS5 **原样交给家中 Mint Mihomo 做远程解析**，无需开启系统私人 DNS 即可在 5G / Wi-Fi 下实现零 DNS 污染。

---

## 2. 全网各机器 EasyTier 参数总对照表

> **两条铁律**：① 所有节点 `network_name`、`network_secret` 完全一致，且 `ipv4` 必须落在同一个 `/24` 网段；② 每台设备的 `ipv4` 和 `machine_id` 必须唯一。

| 机器角色 | `hostname` | `ipv4` | `listeners` | `peers` | `proxy_network` | `enable_exit_node` | `proxy_forward_by_system` | `no_tun` | 机器 ID / 备注 | 防火墙需放行 |
|---|---|---|---|---|---|---|---|---|---|---|
| **公网中转 VPS** | `relay-node` | `10.100.0.1/24` | `tcp/udp :11010` | 无（自身为入口） | 无 | `false` | `false` | `false` | Docker 持久化容器 | 公网入站 **TCP/UDP `11010`** |
| **家中 Mint 网关** | `mint` | `10.100.0.2/24` | `tcp/udp :11010`, `wg/ws :11011`, `wss :11012` | `tcp/udp://relay.example.com:11010` | `192.168.31.0/24` | **`true`** | **`true`** | `false` (`et0`) | `systemd` 固定运行 | 内网/组网放行 `7897`、`8080`、`53` |
| **PC / 笔记本** | `my-pc` | `10.100.0.11/24` | `tcp/udp :11010`（可选） | `tcp/udp://relay.example.com:11010` | 无 | `false` | `false` | `false` (`et0`) | 系统原生 `machine-id` | 无需公网端口 |
| **外出 Android 平板** | `tablet` | `10.100.0.14/24` | 无（纯客户端） | 在家直连 `192.168.31.60:11010`；在外经 `relay.example.com:11010` | 无 | `false` | `false` | `true` (`--no-tun`) | App 自动持久化 UUID `--machine-id` | 无需公网端口 |
| **外出 Android 手机** | `phone` | `10.100.0.20/24` | 无（纯客户端） | 在家直连 `192.168.31.60:11010`；在外经 `relay.example.com:11010` | 无 | `false` | `false` | `true` (`--no-tun`) | App 自动持久化 UUID `--machine-id` | 无需公网端口 |

仓库 `easytier/` 目录模板清单：
- [`easytier/relay.docker-compose.yml.example`](../easytier/relay.docker-compose.yml.example)：公网中转 VPS Docker Compose 模板
- [`easytier/easytier@.service.example`](../easytier/easytier@.service.example)：Linux 节点 systemd 服务模板
- [`easytier/default.conf.example`](../easytier/default.conf.example)：家中 Linux Mint 网关配置模板
- [`easytier/easytier-nat.nft`](../easytier/easytier-nat.nft)：Mint `et0 → wlo1` 持久化 SNAT 规则
- [`easytier/easytier-nat.service-dropin.conf`](../easytier/easytier-nat.service-dropin.conf)：Mint EasyTier systemd drop-in（自动加载 SNAT）
- [`easytier/desktop.conf.example`](../easytier/desktop.conf.example)：Windows / macOS / Linux PC 客户端配置模板

---

## 3. 公网中转服务器（Relay）配置

若家中宽带无公网 IPv4 或双方为对称 NAT，在公网 VPS 上部署中转节点：

1. 云安全组与本机防火墙放行 **TCP/UDP `11010`**（`rpc_portal` 固定绑定 `127.0.0.1:15888`，不对公网开放）。
2. 复制 [`easytier/relay.docker-compose.yml.example`](../easytier/relay.docker-compose.yml.example) 为 `docker-compose.yml`，修改 `my-home-mesh` 与 `REPLACE_WITH_STRONG_SECRET`。
3. 启动并验收：
   ```bash
   docker compose up -d
   docker exec easytier easytier-cli -p 127.0.0.1:15888 peer
   ```

---

## 4. 家中 Linux Mint 网关完整配置（5 层拆解）

### 4.1 EasyTier 2.6.4 服务与配置

1. 从 [EasyTier v2.6.4 Releases](https://github.com/EasyTier/EasyTier/releases/tag/v2.6.4) 下载 `easytier-core` 与 `easytier-cli` 放入 `/opt/easytier/` 并赋予可执行权限。
2. 部署配置与 systemd 单元：
   ```bash
   mkdir -p /opt/easytier/config /etc/systemd/system/easytier@default.service.d
   install -m 0600 easytier/default.conf.example /opt/easytier/config/default.conf
   # 编辑 default.conf：替换 network_name、network_secret 与 [[peer]] 地址
   install -m 0644 easytier/easytier@.service.example /etc/systemd/system/easytier@.service
   install -m 0644 easytier/easytier-nat.nft /opt/easytier/easytier-nat.nft
   install -m 0644 easytier/easytier-nat.service-dropin.conf \
     /etc/systemd/system/easytier@default.service.d/nat.conf
   systemctl daemon-reload
   systemctl enable --now easytier@default
   ```
3. Mint `default.conf` 关键字段说明：
   - `ipv4 = "10.100.0.2/24"`：Mint 在组网中的固定虚拟 IP，所有外出客户端都把代理端口转发至此 IP。
   - `[[proxy_network]] cidr = "192.168.31.0/24"`：把家庭局域网网段通告给组网内其他机器。
   - `enable_exit_node = true`：允许可信组网节点经 Mint 出口访问网络。
   - `proxy_forward_by_system = true`：走 Linux 内核协议栈转发子网代理流量（配合 `mint_easytier_nat`）。
   - `dev_name = "et0"`：固定虚拟网卡名，供 `nftables` / `iptables` 引用。
   - `rpc_portal = "127.0.0.1:15888"`：仅限本机查询 `easytier-cli`。

### 4.2 Mihomo 防回环与监听配置

- **防回环规则**（[`server/policy.json`](../server/policy.json)）：确保包含 `PROCESS-NAME,easytier-core,DIRECT`，防止 EasyTier 的 STUN/P2P/中转流量误走海外代理导致公网 IP 污染与打洞失败。
- **排除虚拟网段**（[`server/gateway_profile.py`](../server/gateway_profile.py)）：`tun.route-exclude-address` 必须包含 `10.100.0.0/24`（若改用其他虚拟网段请同步修改）。
- **混合端口与局域网访问**：确认 Mihomo `mixed-port: 7897` 且 `allow-lan: true`；PAC 服务监听 `0.0.0.0:8080`。
- 若部署或修改了策略，按 [服务端部署](deployment.md) 重新生成并校验后重启 `mihomo`。

### 4.3 `dnsmasq` 监听说明

Mint 的 `mint-client-dns`（`dnsmasq`）应同时监听家庭局域网 IP `192.168.31.60:53` 与 EasyTier IP `10.100.0.2:53`（上游指向 Mihomo `127.0.0.1:1053`），以便组网设备在需要直连 DNS 时也能获得无污染分流解析。`home-agent` 默认使用内置 `mapdns`，无需手动配置 DNS。

### 4.4 `nftables` SNAT 与 `gateway/mint-gateway` 防火墙

1. **持久化局域网 SNAT**（已由 4.1 的 `nat.conf` 在 `easytier@default` 启动后自动加载）：
   `iifname "et0" oifname "wlo1" ip saddr 10.100.0.0/24 masquerade`——外出设备访问 `192.168.31.x` 时源 IP 转为 Mint，免改主路由静态路由。
2. **安装并应用新版 `mint-gateway`**：
   ```bash
   install -m 0755 gateway/mint-gateway /opt/mint-gateway/mint-gateway
   /opt/mint-gateway/mint-gateway apply
   ```
   `mint-gateway` 在放行局域网旁路由的同时，自动完成三件事：
   - 放行 `et0 ↔ Meta`（出口节点转发）与 `et0 ↔ wlo1`（访问家庭局域网）。
   - 若 Mint 存在 `pref 8001` 排除公网中转 IP 的策略路由，自动补齐对称转发与 masquerade。
   - **修复 Mihomo 访问本机 Docker 映射端口超时 / `502`**：因为 Mihomo 配置了 `interface-name: wlo1`（出站 socket 绑定 `wlo1`），访问 `192.168.31.60:3000` 等 Docker 端口时会被 Docker `nat/OUTPUT` DNAT 到桥接网段（如 `172.24.0.x`）后错发 `wlo1` 超时。`mint-gateway apply` 会在 `nat/OUTPUT` 顶部自动插入：
     ```bash
     -m cgroup --path system.slice/mihomo.service -m addrtype --dst-type LOCAL -j RETURN
     ```
     跳过 Docker DNAT，直走 `docker-proxy` 正常连通。

### 4.5 Mint 网关 6 项验收命令

```bash
# 1. 查看组网节点（应见 mint 与 relay-node）
/opt/easytier/easytier-cli -p 127.0.0.1:15888 peer

# 2. 查看子网广播（应包含 192.168.31.0/24）
/opt/easytier/easytier-cli -p 127.0.0.1:15888 node

# 3. 验证 et0 -> wlo1 SNAT 表存在
nft list table ip mint_easytier_nat

# 4. 验证 mihomo.service LOCAL RETURN 规则位于 nat/OUTPUT 的 DOCKER 跳转之前
iptables -t nat -S OUTPUT

# 5. 验证经 10.100.0.2:7897 代理访问国内外网站正常
curl -sS -m 5 -x http://10.100.0.2:7897 -o /dev/null -w "baidu=%{http_code}\n" https://www.baidu.com/
curl -sS -m 5 -x http://10.100.0.2:7897 -o /dev/null -w "google=%{http_code}\n" https://www.google.com/

# 6. 验证经 :7897 访问 Mint 宿主机 Docker 服务（示例 :3000）不报 502 / 超时
curl -sS -m 5 -x http://10.100.0.2:7897 -o /dev/null -w "docker=%{http_code}\n" http://192.168.31.60:3000/
```

---

## 5. 家中 / 外出 PC（Windows / macOS / Linux）配置

1. 复制 [`easytier/desktop.conf.example`](../easytier/desktop.conf.example) 并按需修改 `hostname`、`ipv4`（如 `10.100.0.11/24`）、`network_name`、`network_secret`、`[[peer]]`。
2. Linux 节点可直接复用 [`easytier/easytier@.service.example`](../easytier/easytier@.service.example)（`systemctl enable --now easytier@desktop`）；Windows / macOS 可使用 EasyTier 官方 GUI 导入相同参数。
3. 接入家中代理：
   - **显式代理**：HTTP / SOCKS5 填写 `10.100.0.2:7897`。
   - **PAC 自动分流**：`http://10.100.0.2:8080/proxy.pac`。
   - **直接访问家庭内网**：如 `ssh root@192.168.31.60` 或浏览器打开内网服务（得益于 `[[proxy_network]]` 与 `mint_easytier_nat`）。

---

## 6. 外出 Android 手机配置（`home-agent v1.0.1`）

从 [GitHub Releases](https://github.com/Mike666wq/LAN-agent/releases) 下载 `home-agent-v1.0.1-arm64.apk` 及 `SHA256SUMS.txt`：

```bash
sha256sum -c SHA256SUMS.txt
```

安装后打开 App → 点击 **配置**，按以下字段填写（展开 **高级网络参数 ▸** 填写节点与 IP）：

| 配置字段 | 手机示例值 | 注意事项 |
|---|---|---|
| **运行模式** | `整机透明 VPN` | 推荐默认；不占 VPN 槽位时改选 `仅本地代理` |
| **EasyTier 网络名** | `my-home-mesh` | 与 Mint / 中转完全一致 |
| **EasyTier 网络密钥** | （首次必填） | `grep network_secret /opt/easytier/config/default.conf` 获取；硬件加密保存 |
| **初始节点 (peers)** | `tcp://relay.example.com:11010,udp://relay.example.com:11010` | 替换为你的中转域名或 IPv4 |
| **本机虚拟 IPv4** | `10.100.0.20/24` | **必须与 Mint 同一 `/24` 网段**且不与其他设备冲突 |
| **设备主机名** | `phone` | 在组网节点列表中显示（如 `k70pro`） |
| **Mint 局域网 IP** | `192.168.31.60` | 在家 Wi-Fi 时用于探测并优先直连 |
| **Mint EasyTier IP** | `10.100.0.2` | 必须与 Mint `default.conf` 的 `ipv4` 一致 |
| **端口（Mihomo / PAC / SOCKS5）** | `7897` / `8080` / `10808` | 保持默认即可 |

保存后点击 **一键启动**，首次授予系统 VPN 权限即可；切记**关闭 Android 系统「私人 DNS」**（`home-agent` 内置 `mapdns` 远程解析）。

---

## 7. 外出 Android 平板配置（U39 平板 / `home-agent`）

- **与手机同时在线的两项关键点**：
  1. 给平板分配**不同于手机的虚拟 IPv4**（例如手机用 `10.100.0.20/24`，平板用 `10.100.0.14/24`），主机名设为 `tablet` / `u39-tablet`。
  2. 使用 `home-agent v1.0.1+`（或内嵌 `U39 v11.2.1+`）：两者都会自动持久化每设备唯一 `--machine-id <UUID>`，避免 Android 缺少 `/etc/machine-id` 导致两台设备互踢。
- **切勿在平板上同时运行两套回家网关**：如果平板已使用 `u39-changeOS` 内置回家网关，请卸载或停止独立版 `home-agent`，防止占用同一 VPN 槽位与本地端口。
- **旧内核（Linux 4.4）兼容与生态联动**：内置 `--bind-device false`、`0.0.0.0` 端口转发与启动前 Java `InetAddress` 预解析（解决 Android 无 `/etc/resolv.conf`）；若使用 `u39-changeOS`，在外模式下内置 AI 助手（小 A）、远端 SSH 会话与 UML 终端代理命令会自动联动本地 `:7897` / `:10808`。

---

## 8. 官方 EasyTier App（Android / iOS）兼容配置

1. **显式代理（最稳妥）**：不填写出口节点，仅正常加入组网；在 Wi-Fi 或支持代理的 App 填入 `10.100.0.2:7897`，或 PAC `http://10.100.0.2:8080/proxy.pac`。
2. **出口节点模式**：
   - 填写 **出口节点 = `10.100.0.2`**。
   - **必须**在 **自定义/手动路由** 中加入 `0.0.0.0/0`（仅填出口节点不会接管全网流量）。
   - 关闭 Android 系统「私人 DNS」，改在 **Chrome/Edge 开启「安全 DNS（DoH）」**；如需系统级全 App 零 DNS 污染，改用 `home-agent`。

---

## 9. 常见故障排查手册

| 现象 | 常见原因 | 解决方法 |
|---|---|---|
| **显示「运行中」，但完全上不了网** | `localVirtualIp` 与 `gatewayEtIp` 不在同一 `/24` 网段（误留占位值） | 升级 `home-agent v1.0.1+`（内置警告），将虚拟 IP 改到与 Mint 一致的 `/24` 网段 |
| **平板与手机同时开启时，只会在线一台** | 两台设备 `ipv4` 重复或缺少唯一 `--machine-id` | 分配唯一 IP（如 `.14` / `.20`），升级到 `home-agent v1.0.1+` / `U39 v11.2.1+` |
| **5G 下卡在「正在发现节点…」或中转超时** | 中转 `11010` 未放行，或 Mint Mihomo 未排除 `easytier-core` | 核对云安全组 TCP/UDP `11010`、Mint `PROCESS-NAME,easytier-core,DIRECT`，并查看 App 日志中的预解析 IP |
| **经 `:7897` 访问 Mint 宿主机 Docker 端口超时 / `502`** | Mihomo `interface-name: wlo1` + Docker `nat/OUTPUT` DNAT 冲突 | 更新至最新 `gateway/mint-gateway` 并执行 `mint-gateway apply`；若直接访问 `10.100.0.2` 上的 Docker 端口超时，改用 `192.168.31.60` 或 SOCKS5 `:10808` |
| **手机持续提示「无法连接私人 DNS 服务器」** | 开启了 Android 系统私人 DNS（DoT `853`），在 5G 绕过 VPN 探测失败 | 关闭系统私人 DNS，改用 `home-agent`「整机透明 VPN」 |
| **在家 Wi-Fi 下仍显示「在外模式」或走中转** | 处于访客 Wi-Fi 或 Mint `:7897` 未对局域网开放 | 连接与 Mint 同网段的主 Wi-Fi，确认 Mihomo `allow-lan: true` |
| **Linux 4.4 旧内核启动即退出并报 `EPERM`** | 非 Root 进程 `SO_BINDTODEVICE("lo")` 被内核拒绝 | 使用 `home-agent`（默认 `--bind-device false` + `--rpc-portal-whitelist 127.0.0.1,::1`） |
| **Mint 日志每 5 秒出现 `:11010` 握手错误** | 旧版 `home-agent v1.0.0` 在家探测直接连 `:11010` | 升级至 `home-agent v1.0.1+`（探测端口改为 Mihomo `:7897` 且仅同网段执行） |

---

## 10. 安全与隐私边界

- 所有公开配置、文档与 APK 默认值均为占位参数（`10.100.0.0/24`、`10.100.0.2`、`relay.example.com`），不含任何真实公网 IP、个人域名或密钥。
- `enable_exit_node = true` 与 `[[proxy_network]]` 仅可在强随机 `network_secret` 的私有组网中启用，严禁接入公共共享网络。
- Git 仓库不提交 `.so` / `.apk` 二进制产物；Release 中的 APK 内置未修改的官方 `EasyTier v2.6.4` 与 `hev-socks5-tunnel (sockstun v9.0)` ARM64 组件。
