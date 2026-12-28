# EasyTier 回家透明网关（原理、多机参数与完整配置手册）

[项目入口](../README.md) · [系统架构](architecture.md) · [策略与 DNS](policy.md) · [服务端部署](deployment.md) · [运行维护](operations.md)

在外出差、使用 4G/5G 或外部 Wi-Fi 时，可通过 **EasyTier 2.6.4** 将外出手机、平板、笔记本安全接入家中的 Linux Mint 网关（示例 `192.168.31.60` / `10.100.0.2`），完整复用家中 Mihomo 的 533 条分流规则、节点池、无污染远程 DoH 以及家庭局域网服务。

> 本文档与 `easytier/` 目录下全部模板均采用脱敏占位参数（`10.100.0.0/24`、`10.100.0.1`、`10.100.0.2`、`relay.example.com`、`my-home-mesh`）。部署前请替换为自己的私有值并妥善保管 `network_secret`。

---

## 1. 为什么需要 EasyTier 回家网关 & 总体拓扑

传统家庭透明旁路由（将局域网设备网关设为 `192.168.31.60`）只在家庭 Wi-Fi 内有效。离开家庭局域网后，手机和笔记本面临三个问题：
1. **无公网 IPv4 / 对称 NAT**：普通家用宽带无法从外网直接连回家中 `192.168.31.60`。
2. **DNS 污染与系统「私人 DNS」冲突**：在 4G/5G 蜂窝网络下，直接发往公网的明文 DNS 会被污染；若开启 Android 系统「私人 DNS（DoT `:853`）」，系统往往会绕过 VPN 隧道直接走物理 5G 网卡探测 `dns.google:853` / `one.one.one.one:853`，导致持续报错甚至断网。
3. **内外网服务割裂**：家中 NAS、SSH 服务器和本地 Docker 服务（如 `:3000` WebUI）无法直接访问。

```mermaid
flowchart LR
    subgraph Remote["在外网络（4G / 5G / 外部 Wi-Fi）"]
        subgraph Phone["路径 A：home-agent（推荐，免 Root）"]
            App["手机 / 平板全部 App"] -->|"tun0 198.19.0.2/30<br/>DNS 198.19.0.1:53"| Hev["hev-socks5-tunnel<br/>mapdns 198.19.64.0/18"]
            Hev -->|"SOCKS5 域名模式<br/>127.0.0.1:7897"| ETc["EasyTier 2.6.4<br/>--no-tun · --machine-id UUID"]
        end
        Official["路径 B：官方 EasyTier App<br/>et0 10.100.0.20/24<br/>出口节点 = 10.100.0.2<br/>自定义路由 = 0.0.0.0/0"]
        PC["外出笔记本 / PC<br/>et0 10.100.0.11/24"]
    end

    Relay["公网中转 VPS<br/>10.100.0.1/24<br/>TCP/UDP 11010（信令 / 兜底中转）"]

    ETc -->|"加密 P2P 优先<br/>（失败经中转）"| ETs["Linux Mint 网关<br/>et0 10.100.0.2/24"]
    Official -->|"加密 P2P / 中转"| ETs
    PC -->|"加密 P2P / 中转"| ETs
    ETc -. "STUN / 握手" .-> Relay
    Relay -.-> ETs

    subgraph Mint["家中 Linux Mint（192.168.31.60）"]
        ETs -->|"port-forward :7897"| Mix["Mihomo 混合端口 :7897"]
        ETs -->|"ip rule 9002 → 表 2022<br/>MGW_LAN 放行 et0 ↔ Meta"| Meta["Meta TUN"]
        Mix --> Core["Mihomo 规则引擎<br/>533 规则 + 远程 DoH"]
        Meta --> Core
        Core -->|"nat/OUTPUT cgroup<br/>LOCAL RETURN"| Docker["宿主机 Docker 端口<br/>（如 :3000）"]
        ETs -->|"mint_easytier_nat<br/>SNAT masquerade"| LAN["家庭局域网<br/>192.168.31.0/24"]
    end

    Core -->|"DIRECT（wlo1）"| CN["国内站点 / 内网"]
    Core -->|"策略组节点池"| Global["海外站点"]
```

| 接入方案 | 是否占 VPN 槽位 | 全 App 透明 | 5G 零 DNS 污染 | 适用场景 |
|---|---|---|---|---|
| **`home-agent` · 整机透明 VPN（推荐）** | 是（免 Root） | 是 | **是**（内置 `mapdns`） | 在外手机 / 平板主力使用，无需开启系统私人 DNS |
| **`home-agent` · 仅本地代理** | 否 | 否 | 经代理请求无污染 | 已占用系统 VPN 或仅让指定 App/终端走 `:7897` / `:8080` / `:10808` |
| **PC EasyTier（Windows / macOS / Linux）** | 创建虚拟网卡 `et0` | 配合系统代理/PAC | 经 Mint 代理无污染 | 笔记本在外访问家中内网、SSH 与代理 |
| **官方 EasyTier App · 显式代理** | 是 | 否（需手填代理） | 经代理请求无污染 | 仅浏览器或单 App 配置 `10.100.0.2:7897` / PAC |
| **官方 EasyTier App · 出口节点** | 是 | 是（需加 `0.0.0.0/0`） | 否（需另配浏览器 DoH） | 已有官方 App 且不想装独立客户端 |

---

## 2. EasyTier 回家核心工作原理（逐跳报文追踪）

### 2.1 组网、STUN 打洞与 P2P/中转切换原理

1. **虚拟二/三层加密网络**：所有拥有相同 `network_name` 与 `network_secret` 的节点会组成一个端到端加密（WireGuard/AEAD）的虚拟网段（本文示例 `10.100.0.0/24`）。
2. **中转节点（Relay）的角色**：公网 VPS（`10.100.0.1/24`）**不负责解密或代理你的上网流量**，只做两件事：
   - 节点注册与路由信令交换（让外出手机知道 Mint `10.100.0.2` 在线以及它的公网地址）；
   - 当两端都处于严格对称 NAT 导致 UDP/TCP 打洞失败时，作为加密密文的转发跳板（`cost = relay`）。
3. **自动 P2P 优先**：手机、Mint 各自向 STUN 服务器探测 NAT 类型并尝试打洞；一旦打洞成功，流量直接从手机 5G/外部 Wi-Fi 加密点对点飞向家中 Mint（`cost = p2p`），不再经过 VPS 带宽。
4. **防回环关键**：在 Mint 上，`easytier-core` 发起的 STUN 探测、打洞包和中转握手包**绝不能被 Mint 的 Mihomo 送进海外代理节点**，否则 Mint 在中转节点眼里会变成「海外 IP」，打洞必败且延迟飙升。这就是 [`server/policy.json`](../server/policy.json) 第一批规则必须写 `PROCESS-NAME,easytier-core,DIRECT` 的原因。

### 2.2 路径 A（推荐）：`home-agent` 整机透明 VPN 逐跳跟踪

假设你在外面用 5G 打开手机 App 访问 `https://api.x.com`：

1. **DNS 拦截（`tun0` → `mapdns`）**：  
   Android `VpnService` 建立虚拟网卡 `tun0`（IP `198.19.0.2/30`，`MTU 1360`），把默认路由 `0.0.0.0/0` 与 DNS `198.19.0.1` 全部指向 `tun0`。App 发起 `api.x.com` 的 DNS 查询，被 `libhev-socks5-tunnel.so` 内置的 `mapdns` 拦截。
2. **假 IP 映射（避免 5G DNS 污染与 `:853` 探测）**：  
   `mapdns` **不向外网发任何 UDP 53 查询**，而是立即从 `198.19.64.0/18` 分配一个本地假 IP（例如 `198.19.64.12`）返回给 App，并在内存记录 `198.19.64.12 ↔ api.x.com`。
3. **域名还原与防回环绕行**：  
   App 向 `198.19.64.12:443` 发起 TCP 连接 → `hev-socks5-tunnel` 从内存映射表中查回真实域名 `api.x.com` → 以 **SOCKS5 域名模式（`ATYP=DOMAINNAME`）** 发往手机回环地址 `127.0.0.1:7897`。  
   同时，`HomeAgentVpnService` 调用了 `builder.addDisallowedApplication(getPackageName())`，因此 `home-agent` 及其拉起的子进程 `libeasytier.so` 发出的物理 5G 流量**完全绕过 `tun0`**，绝不会发生「隧道包再次被 `tun0` 捕获」的死循环。
4. **EasyTier 端口转发（`--no-tun`）**：  
   `libeasytier.so` 运行在 `--no-tun` 模式（不申请第二张 TUN 网卡，因为 Android 同一时间只允许一个 App 占用 `VpnService`），并开启：
   ```text
   --port-forward tcp://0.0.0.0:7897/10.100.0.2:7897
   --port-forward tcp://0.0.0.0:8080/10.100.0.2:8080
   --socks5 10808
   ```
   本地 `127.0.0.1:7897` 收到的 SOCKS5 请求被加密送进 EasyTier 隧道，在 Mint 侧的 `10.100.0.2:7897`（Mihomo `mixed-port`）出口解开。
5. **Mint 远程分流与远程 DoH 解析**：  
   Mint 上的 Mihomo 收到的是**包含真实域名 `api.x.com` 的 SOCKS5 请求**，直接匹配 `server/policy.json` 规则（命中 `媒体流` 组）并通过该组指定的海外 DoH 在远端完成 DNS 解析，随后从 Mint `wlo1` 发出节点连接。回包原路加密返回手机 App。国内网站（如 `www.baidu.com`）与家庭内网地址则在 Mint 上命中 `DIRECT`。

> 这就是为什么路径 A 无需修改任何 App 设置、无需开启系统「私人 DNS」，也无需在 Mint 侧对 `home-agent` 做复杂的策略路由或 DNS 劫持——**域名从头到尾都没经过 5G 运营商 DNS**。

### 2.3 路径 B：官方 EasyTier App 出口节点模式逐跳跟踪（`et0 → Meta → wlo1`）

当外出设备使用官方 EasyTier App 并填写 **出口节点 = `10.100.0.2`** + **自定义路由 = `0.0.0.0/0`** 时，走的是另一条三层 IP 转发链路：

1. **手机发出原始 IP 包**：源 IP 为手机虚拟 IP（如 `10.100.0.20`），目的 IP 为外网目标 IP（如 `1.1.1.1:443`），通过 EasyTier 隧道到达 Mint 的虚拟网卡 `et0`。
2. **Mint 策略路由选路**：数据包进入 Mint 内核 `FORWARD` 阶段：
   - 目的地址在 `10.100.0.0/24` 之内的包，被 `ip rule 8000: from all to 10.100.0.0/24 lookup main` 截留在 `main` 表直接走 `et0`（避免虚拟网内部互访掉进 `Meta`）。
   - 目的地址在外网的包，命中 Mihomo 的 `ip rule 9002 → table 2022`，下一跳指向 `Meta` TUN 网卡。
3. **`MGW_LAN` 防火墙放行**：`gateway/mint-gateway` 在 `MGW_LAN` 链中专门添加了三条规则放行 `et0 ↔ Meta`：
   ```text
   -A MGW_LAN -i et0 -o Meta -s 10.100.0.0/24 -p tcp -m conntrack --ctstate NEW,ESTABLISHED -j ACCEPT
   -A MGW_LAN -i et0 -o Meta -s 10.100.0.0/24 -p udp -m conntrack --ctstate NEW,ESTABLISHED -j ACCEPT
   -A MGW_LAN -i Meta -o et0 -d 10.100.0.0/24 -m conntrack --ctstate RELATED,ESTABLISHED -j ACCEPT
   ```
   缺了这三条规则，Docker 默认 `FORWARD DROP` 会直接丢弃从 `et0` 去往 `Meta` 的转发包。
4. **Mihomo 接管与回程**：Mihomo 从 `Meta` 读出包按规则分流发出；回包写回 `Meta` 后，内核根据目的 IP `10.100.0.20` 查路由表返回 `et0`。

**路径 B 的三个固有坑点**：
- **必须处于同一个 `/24` 网段**：如果手机填了 `10.200.0.20/24` 而 Mint `et0` 是 `10.100.0.2/24`，回包找不到 `et0` 路由而被错送进 `Meta` 黑洞，表现为「显示已连接但完全无网」。
- **必须手工添加自定义路由 `0.0.0.0/0`**：仅填出口节点地址时，官方 EasyTier App 默认不会下发全网默认路由。
- **容易受 5G DNS 污染与 `:853` 探测影响**：官方 App 不带 `mapdns` 远程域名还原，仍需客户端自行使用浏览器 DoH 并关闭系统「私人 DNS」。

### 2.4 路径 C：访问家庭局域网（`192.168.31.x`）与 Mint 宿主机 Docker 端口

外出设备访问内网有两种目标，底层机制完全不同：

1. **访问家庭局域网其他设备（如 NAS、路由器、内网 SSH 主机）**：
   - Mint 在 `default.conf` 中配置 `[[proxy_network]] cidr = "192.168.31.0/24"` 与 `proxy_forward_by_system = true`，将局域网段广播给组网节点，并交由 Linux 内核转发。
   - `MGW_LAN` 放行 `et0 ↔ wlo1` 双向转发。
   - `table ip mint_easytier_nat` 在 `POSTROUTING` 对 `iifname "et0" oifname "wlo1" ip saddr 10.100.0.0/24` 执行 **`masquerade`（SNAT）**：把源 IP 从 `10.100.0.20` 改成 `192.168.31.60`。这样局域网里的 NAS 或路由器收到的包像是 Mint 发来的，回包自然发回 Mint，**无需改动主路由任何静态路由**。
2. **通过 Mihomo `:7897` 访问 Mint 宿主机上的 Docker 映射端口（如 `:3000` WebUI）**：
   - **故障根因**：Mint 的 Mihomo 配置了 `interface-name: wlo1`（出站 socket 绑定 `SO_BINDTODEVICE("wlo1")`）。当 Mihomo 向 `192.168.31.60:3000` 发起直连时，Docker 默认的 `nat/OUTPUT` 规则：
     ```text
     -A OUTPUT ! -d 127.0.0.0/8 -m addrtype --dst-type LOCAL -j DOCKER
     ```
     会把目的地址 DNAT 成容器网桥 IP（如 `172.24.0.3:8080`）。但因为 socket 绑定了 `wlo1`，内核被迫把发往 `172.24.0.3` 的包从 `wlo1` 发给主路由，直接 `i/o timeout` → 客户端收到 **`HTTP 502 Bad Gateway`**！
   - **零副作用修复**：新版 `gateway/mint-gateway apply` 在 `nat/OUTPUT` 最顶部插入一条精确按 systemd cgroup 匹配的绕过规则：
     ```text
     -A OUTPUT -m cgroup --path "system.slice/mihomo.service" -m addrtype --dst-type LOCAL -j RETURN
     ```
     只让 `mihomo.service` 发起的访问本机地址的连接跳过 Docker `nat/OUTPUT` DNAT，直接进入宿主机上 `docker-proxy` 监听的 `0.0.0.0:3000`（`docker-proxy` 不绑定 `wlo1`，能正常把流量送进容器网桥）。其它容器与宿主机进程完全不受影响。
   - **附带边界**：直接经 `:7897` 代理访问 `10.100.0.2:<Docker端口>` 仍会因 `10.100.0.2` 属于 `et0` 而被 `wlo1` 绑定送错网卡；访问 Mint 宿主机服务请优先填 `192.168.31.60:<端口>` 或 `mint:<端口>`（或经 EasyTier SOCKS5 `:10808` 直连 `10.100.0.2`）。

### 2.5 Android 非 Root 运行 EasyTier 的 4 个系统底层适配

| Android 系统限制 | 不适配的后果 | `home-agent` / 集成端的处理原理 |
|---|---|---|
| **没有 `/etc/resolv.conf`** | 静态链接 musl 的 `libeasytier.so` 无法解析 `relay.example.com` 和 STUN 域名，一直卡在超时 | 启动前用 Android Java 层 `InetAddress.getAllByName()` 预解析中转节点与 STUN 服务器（`stun.miwifi.com`、`stun.hitv.com`）的 IPv4，直接把 IP 传给 `easytier-core` |
| **旧内核（如 Linux 4.4）禁止非 Root `SO_BINDTODEVICE("lo")`** | 绑定 `127.0.0.1` 的端口转发和 RPC 立即报 `EPERM` 退出 | 默认传入 `--bind-device false`，监听地址用 `0.0.0.0` 并配合 `--rpc-portal-whitelist 127.0.0.1,::1` 确保仅本机可访问 RPC |
| **没有 `/etc/machine-id`** | 多台 Android 设备默认生成的身份可能冲突或每次重启变化，导致设备互踢、仅在线一台 | 首次启动生成随机 UUID 持久化到 `SharedPreferences`，每次启动显式传入 `--machine-id <UUID>` |
| **在家 Wi-Fi 下仍绕公网中转** | 延迟从 `<10ms` 涨到 `100ms+` | 仅当设备 IPv4 与 `gatewayLanIp` 处于同一 `/24` 网段时，探测 Mint Mihomo `:7897`（不再每 5 秒触碰 `:11010` 刷日志）；确认在家后自动把 `192.168.31.60:11010` 放在 peer 首位直连 |

---

## 3. 全网各机器 EasyTier 参数总对照表

| 机器角色 | `hostname` | `ipv4` | `listeners` | `peers` | `proxy_network` | `enable_exit_node` | `proxy_forward_by_system` | `no_tun` | `machine_id` | 防火墙入站要求 |
|---|---|---|---|---|---|---|---|---|---|---|
| **公网中转 VPS** | `relay-node` | `10.100.0.1/24` | `tcp/udp :11010` | 无（入口节点） | 无 | `false` | `false` | `false` | 容器持久化 | 公网 **TCP/UDP `11010`** |
| **家中 Mint 网关** | `mint` | `10.100.0.2/24` | `tcp/udp :11010`, `wg/ws :11011`, `wss :11012` | `tcp/udp://relay.example.com:11010` | `192.168.31.0/24` | **`true`** | **`true`** | `false` (`et0`) | 系统固有 | 内网/组网 `7897`、`8080`、`53` |
| **PC / 笔记本** | `my-pc` | `10.100.0.11/24` | `tcp/udp :11010`（可选） | `tcp/udp://relay.example.com:11010` | 无 | `false` | `false` | `false` (`et0`) | 系统固有 | 无需公网端口 |
| **外出 Android 平板** | `tablet` | `10.100.0.14/24` | 无（纯客户端） | 在家 `192.168.31.60:11010`；在外 `relay.example.com:11010` | 无 | `false` | `false` | `true` (`--no-tun`) | App 持久化 UUID | 无需公网端口 |
| **外出 Android 手机** | `phone` | `10.100.0.20/24` | 无（纯客户端） | 在家 `192.168.31.60:11010`；在外 `relay.example.com:11010` | 无 | `false` | `false` | `true` (`--no-tun`) | App 持久化 UUID | 无需公网端口 |

仓库 `easytier/` 目录下配套模板：
- [`easytier/relay.docker-compose.yml.example`](../easytier/relay.docker-compose.yml.example)：公网中转 VPS Docker Compose
- [`easytier/easytier@.service.example`](../easytier/easytier@.service.example)：Linux 节点 systemd 服务
- [`easytier/default.conf.example`](../easytier/default.conf.example)：Linux Mint 网关配置文件
- [`easytier/easytier-nat.nft`](../easytier/easytier-nat.nft)：Mint `et0 → wlo1` 持久化 SNAT 规则
- [`easytier/easytier-nat.service-dropin.conf`](../easytier/easytier-nat.service-dropin.conf)：Mint EasyTier systemd drop-in
- [`easytier/desktop.conf.example`](../easytier/desktop.conf.example)：PC / 笔记本客户端配置文件

---

## 4. 公网中转服务器（Relay）配置详解

1. 在云安全组与 VPS 防火墙放行 **TCP/UDP `11010`**。`rpc_portal` 固定绑定 `127.0.0.1:15888`，绝不对公网暴露。
2. 复制 [`easytier/relay.docker-compose.yml.example`](../easytier/relay.docker-compose.yml.example) 为 `docker-compose.yml`，修改两处私有参数：
   - `--network-name`：自定义私有组网名（示例 `my-home-mesh`）。
   - `--network-secret`：强随机密钥（可用 `openssl rand -hex 16` 生成）。
3. 启动并验收：
   ```bash
   docker compose up -d
   docker exec easytier easytier-cli -p 127.0.0.1:15888 peer
   ```
   确保 `relay-node` 自身状态为 `Local` 且 `11010` 正在监听（`ss -tulnp | grep 11010`）。

---

## 5. 家中 Linux Mint 网关完整配置详解

Mint 是整套回家体系的核心枢纽，一共由 **5 层配置**协同工作：

### 5.1 第 1 层：EasyTier 2.6.4 服务与 `default.conf`

从 [EasyTier v2.6.4 Releases](https://github.com/EasyTier/EasyTier/releases/tag/v2.6.4) 下载 `easytier-core`、`easytier-cli` 放入 `/opt/easytier/` 并 `chmod +x`，然后部署配置与 systemd 单元：

```bash
mkdir -p /opt/easytier/config /etc/systemd/system/easytier@default.service.d
install -m 0600 easytier/default.conf.example /opt/easytier/config/default.conf
# 编辑 /opt/easytier/config/default.conf，填入真实 network_name、network_secret 与 [[peer]]
install -m 0644 easytier/easytier@.service.example /etc/systemd/system/easytier@.service
install -m 0644 easytier/easytier-nat.nft /opt/easytier/easytier-nat.nft
install -m 0644 easytier/easytier-nat.service-dropin.conf \
  /etc/systemd/system/easytier@default.service.d/nat.conf
systemctl daemon-reload
systemctl enable --now easytier@default
```

逐项解释 Mint `default.conf` 中每个不可配错的参数：

| 参数 | 值 | 为什么必须这样配 |
|---|---|---|
| `dhcp = false` | `false` | 网关 IP 必须固定为 `10.100.0.2/24`，否则外出客户端的端口转发目标会失效 |
| `ipv4 = "10.100.0.2/24"` | `10.100.0.2/24` | 与全网其他设备处于同一 `/24` 网段且不冲突 |
| `[[peer]]` | `tcp://...` 和 `udp://...` | 同时配置 TCP 与 UDP，防止外部网络屏蔽 UDP 时无法连上中转 |
| `[[proxy_network]] cidr` | `"192.168.31.0/24"` | 向组网广播家庭局域网路由，使外出设备可直接访问家中其他主机 |
| `enable_exit_node = true` | `true` | 允许路径 B（官方 App 出口节点）经 Mint 转发公网流量 |
| `proxy_forward_by_system = true` | `true` | 让子网代理流量进入 Linux 内核网络栈（从而能命中 `nftables` SNAT 与 `MGW_LAN`） |
| `dev_name = "et0"` | `"et0"` | 固定接口名，避免升级重启后网卡名变化导致防火墙失配 |
| `rpc_portal = "127.0.0.1:15888"` | 回环地址 | 仅本机执行 `easytier-cli`，防止组网外泄管理接口 |

### 5.2 第 2 层：Mihomo 防回环与网段排除

1. **防回环**（[`server/policy.json`](../server/policy.json)）：
   ```text
   PROCESS-NAME,easytier-core,DIRECT
   ```
   确保 `easytier-core` 永远直连物理网卡 `wlo1`。
2. **排除虚拟网段**（[`server/gateway_profile.py`](../server/gateway_profile.py)）：
   `tun.route-exclude-address` 中必须包含 `"10.100.0.0/24"`，防止发往 `et0` 组网设备的包被 `Meta` TUN 截走。
3. **混合代理与局域网许可**：确认 Mihomo 配置 `mixed-port: 7897` 且 `allow-lan: true`，确保 `10.100.0.2:7897` 可接受组网客户端请求。
4. 按 [服务端部署](deployment.md) 完成校验与重启：`systemctl start mihomo-update.service && systemctl restart mihomo`。

### 5.3 第 3 层：`dnsmasq` 与 `client-dns.nft`

[`server/client-dns.conf`](../server/client-dns.conf) 让 `dnsmasq` 同时监听 `192.168.31.60:53` 与 `10.100.0.2:53`（上游指向 `127.0.0.1:1053`）；[`server/client-dns.nft`](../server/client-dns.nft) 仅放行来自 `wlo1`（`192.168.31.0/24`）和 `et0`（`10.100.0.0/24`）的 DNS 查询，阻止外部接口滥用。

### 5.4 第 4 层：`nftables` 持久化 SNAT

`easytier/easytier-nat.nft` 仅包含一条精准规则：
```text
iifname "et0" oifname "wlo1" ip saddr 10.100.0.0/24 masquerade
```
配合 `nat.conf` drop-in 的 `ExecStartPost`，每次 `easytier@default` 启动或重启都会幂等删旧建新，保证 Mint 整机重启后外出设备依然能访问家庭局域网。

### 5.5 第 5 层：`gateway/mint-gateway` 防火墙联动

```bash
install -m 0755 gateway/mint-gateway /opt/mint-gateway/mint-gateway
/opt/mint-gateway/mint-gateway apply
```

脚本会在已有局域网旁路由规则基础上自动维护三组 EasyTier 规则：
1. **`et0 ↔ wlo1`**：允许组网客户端与已授权局域网设备双向互通。
2. **`et0 ↔ Meta`**：允许出口节点模式（路径 B）的 TCP/UDP 流量进入 `Meta` TUN 并允许回包返回 `et0`。
3. **`pref 8001` 中转排除 + `nat/OUTPUT` cgroup 绕过**：
   - 自动读取 `ip -4 rule show` 中 `8001:` 排除的公网中转 IP，为局域网客户端放行对称转发并做 masquerade（避免在家用 Wi-Fi 上连公网中转时被旁路由守卫误丢）；
   - 在 `nat/OUTPUT` 顶部插入 `-m cgroup --path system.slice/mihomo.service -m addrtype --dst-type LOCAL -j RETURN`，修复 Mihomo `interface-name: wlo1` 访问宿主机 Docker 端口超时 / `502` 的问题（原理见 §2.4）。

### 5.6 Mint 网关 6 项完整验收命令

```bash
# 1. 节点在线（应见 mint 与 relay-node）
/opt/easytier/easytier-cli -p 127.0.0.1:15888 peer

# 2. 子网广播（Proxy CIDRs 应包含 192.168.31.0/24）
/opt/easytier/easytier-cli -p 127.0.0.1:15888 node

# 3. 确认 et0 -> wlo1 持久化 SNAT 表存在
nft list table ip mint_easytier_nat

# 4. 确认 mihomo.service LOCAL RETURN 位于 nat/OUTPUT 的 DOCKER 跳转之前
iptables -t nat -S OUTPUT

# 5. 验证经 10.100.0.2:7897 代理国内外分流正常（均应返回 200）
curl -sS -m 5 -x http://10.100.0.2:7897 -o /dev/null -w "baidu=%{http_code}\n" https://www.baidu.com/
curl -sS -m 5 -x http://10.100.0.2:7897 -o /dev/null -w "google=%{http_code}\n" https://www.google.com/

# 6. 验证经 :7897 访问宿主机 Docker 服务（示例 :3000）返回正常状态码而非超时/502
curl -sS -m 5 -x http://10.100.0.2:7897 -o /dev/null -w "docker=%{http_code}\n" http://192.168.31.60:3000/
```

---

## 6. 外出 Android 手机配置详解

### 6.1 方案 A（推荐）：独立客户端 `home-agent v1.0.2`

从 [GitHub Releases](https://github.com/Mike666wq/LAN-agent/releases) 下载 `home-agent-v1.0.2-arm64.apk` 及 `SHA256SUMS.txt` 并校验安装：

```bash
sha256sum -c SHA256SUMS.txt
adb install -r home-agent-v1.0.2-arm64.apk
```

打开 App → 点击 **配置** → 展开 **高级网络参数 ▸**，对照 Mint `/opt/easytier/config/default.conf` 逐项填写：

| 配置字段 | 手机填入值（示例） | 对应服务端位置 | 填错的后果 |
|---|---|---|---|
| **运行模式** | `整机透明 VPN` | — | 若误选「仅本地代理」，其他 App 不会自动走代理 |
| **EasyTier 网络名** | `my-home-mesh` | `default.conf` → `network_name` | 无法发现任何组网节点 |
| **EasyTier 网络密钥** | （首次必填） | `default.conf` → `network_secret` | 节点列表为空，认证失败 |
| **初始节点 (peers)** | `tcp://relay.example.com:11010,udp://relay.example.com:11010` | 中转服务器公网域名/IP | 在外无法建立信令与中转连接 |
| **本机虚拟 IPv4** | `10.100.0.20/24` | 需与 Mint `ipv4` 同 `/24` 且唯一 | 不同网段导致「运行中但无网」；重复导致多设备互踢 |
| **设备主机名** | `phone` | 节点列表展示名 | 仅影响显示（建议写清机型如 `k70pro`） |
| **Mint 局域网 IP** | `192.168.31.60` | Mint `wlo1` 固定地址 | 在家 Wi-Fi 无法识别「在家局域网」优先直连 |
| **Mint EasyTier IP** | `10.100.0.2` | `default.conf` → `ipv4` | 端口转发目标错位，代理连不通 |
| **端口（Mihomo / PAC / SOCKS5）** | `7897` / `8080` / `10808` | Mihomo `mixed-port` / PAC | 与 Mint 监听端口不匹配导致代理失败 |

**启动与验收**：
1. 确认 Android **设置 → 网络和互联网 → 私人 DNS** 设为 **关闭**（`home-agent` 内置 `mapdns` 远程解析，无需系统私人 DNS）。
2. 点 **保存配置**（若网关运行中会自动重启）→ 点 **一键启动** → 授权系统 VPN 弹窗。
3. 观察主界面：
   - 右上角徽标在 5G 下显示 `在外模式`，在家主 Wi-Fi 下显示 `在家局域网`；
   - `实时组网节点` 应能看到 `phone`（`本机`）、`relay-node` 与 `mint`（显示 `P2P xxms` 或 `中转 xxms`）；
   - `隧道与流量` 上下行字节随上网实时递增；
   - 用 5G 分别打开国内与海外网站验证正常，并在 Mint `journalctl -u mihomo` 中确认看到来源为 `10.100.0.20` 的分流日志。

### 6.2 方案 B：官方 EasyTier Android App 手动配置

若使用官方 EasyTier Android App，按以下步骤配置：

- **共性必填项**：
  - `网络名称` = 与 Mint 一致的 `network_name`
  - `网络密钥` = 与 Mint 一致的 `network_secret`
  - `网络方式` = **手动**，IPv4 填 `10.100.0.20`（掩码 `/24`），关闭 DHCP
  - `服务器 / 初始节点` = `tcp://relay.example.com:11010`（可再加一条 `udp://relay.example.com:11010`）
- **显式代理模式（推荐）**：不填出口节点，连接成功后在支持代理的 App 填 HTTP/SOCKS5 `10.100.0.2:7897` 或 PAC `http://10.100.0.2:8080/proxy.pac`。
- **出口节点模式**：
  1. `出口节点` 填 `10.100.0.2`；
  2. 在 **高级设置 → 自定义路由 / 手动路由** 中必须添加 **`0.0.0.0/0`**；
  3. 关闭 Android 系统「私人 DNS」，在 **Chrome/Edge 开启「安全 DNS（DoH）」** 缓解 DNS 污染。

---

## 7. 外出 Android 平板（多设备共存）与 PC 配置

### 7.1 外出 Android 平板（含与手机同时在线）

- **IP 与身份隔离**：手机用 `10.100.0.20/24`（`phone`），平板用 **`10.100.0.14/24`**（`tablet`）。`home-agent v1.0.1+` 与 `u39-changeOS v11.2.1+` 均会自动持久化唯一 `--machine-id <UUID>`，两台设备可在 5G / 不同外网下同时稳定在线并共同出现在 Mint 的 `easytier-cli peer` 列表中。
- **避免同机双开**：若平板使用 `u39-changeOS` 内嵌回家网关，请勿同时安装运行独立版 `home-agent`，以免抢占 Android 唯一 `VpnService` 槽位与 `:7897` / `:8080` / `:10808` 端口。
- **与 `u39-changeOS` 生态联动**：平板在外模式启动回家网关后，内置运维助手「小 A」自动经 `127.0.0.1:7897`（EasyTier 虚拟 IP 端点直走 SOCKS5 `:10808`）访问家中 AI 服务或公网模型 API；远端 SSH 会话优先尝试 EasyTier SOCKS5 接入家中内网主机。

### 7.2 外出 PC / Mac（Home Agent Desktop `.dmg` / `.exe`，推荐）

从 [GitHub Releases](https://github.com/Mike666wq/LAN-agent/releases) 下载对应桌面安装包（详细原理与构建说明见 [`desktop/home-agent/README.md`](../desktop/home-agent/README.md)）：

- **macOS (Apple Silicon / Intel)**：`home-agent-v1.1.0-macos-arm64.dmg` / `home-agent-v1.1.0-macos-x64.dmg`
- **Windows (x64 安装版 / 绿色版)**：`home-agent-v1.1.0-windows-x64-setup.exe` / `home-agent-v1.1.0-windows-x64-portable.zip`

打开应用 → 点击 **配置**，填入与 Mint 一致的 `network_name`、`network_secret`（存入 macOS 钥匙串 / Windows 凭据管理器）、初始节点与独立虚拟 IP（例如 `10.100.0.11/24`）：

- **整机透明网关 (TUN，推荐)**：启用原生 EasyTier 虚拟网卡（macOS 自动分配 `utunN`，Windows 使用 `HomeAgentTUN` + `wintun.dll`），自动下发 `0.0.0.0/0` 并把 DNS 指向 Mint `10.100.0.2:53`（Windows 额外写入防 SMHNR 泄漏的全局 NRPT 规则）；**仅启动时授权 1 次，停止或退出自动恢复原系统 DNS**。
- **系统代理（免 TUN）**：Windows 用户级注册表零 UAC 切换；macOS 自动备份与还原 HTTP/HTTPS/SOCKS 代理。
- **仅本地代理（零权限）**：仅在 `127.0.0.1:7897` / `:8080` / `:10808` 暴露代理端口。

### 7.3 手动使用官方 EasyTier CLI / GUI（Linux 或无桌面环境）

1. 复制 [`easytier/desktop.conf.example`](../easytier/desktop.conf.example)，修改 `hostname`、`ipv4`（如 `10.100.0.11/24`）、`network_name`、`network_secret`、`[[peer]]`。
2. Linux 可复用 [`easytier/easytier@.service.example`](../easytier/easytier@.service.example)（`systemctl enable --now easytier@desktop`）；Windows / macOS 可在 EasyTier GUI 导入相同参数。
3. 代理接入：显式 HTTP/SOCKS5 填写 `10.100.0.2:7897`，或自动代理 PAC `http://10.100.0.2:8080/proxy.pac`；同时可直接 `ssh root@192.168.31.60` 或访问其他内网主机。

---

## 8. 实战故障排查手册（症状 → 根因 → 排查命令 → 修复）

| 症状 | 根因原理 | 排查命令 | 修复方法 |
|---|---|---|---|
| **运行中但完全上不了网** | 客户端 `localVirtualIp` 与 Mint `gatewayEtIp` 不在同一 `/24` 网段，Mint 回包路由失败 | 在 App 查看虚拟 IP；Mint 跑 `easytier-cli -p 127.0.0.1:15888 peer` | 改成与 Mint 同一 `/24` 网段（`home-agent v1.0.1+` 保存时会自动弹窗警告） |
| **手机和平板只能在线一台** | 两台设备 `ipv4` 重复，或缺少唯一 `--machine-id` 导致互踢 | Mint 跑 `easytier-cli -p 127.0.0.1:15888 peer` 观察条目是否闪烁替换 | 分配不同虚拟 IP（如 `.14` / `.20`），升级 `home-agent v1.0.1+` / `U39 v11.2.1+` |
| **5G 下一直「正在发现节点…」** | 中转 `11010` 未放行、无 `/etc/resolv.conf` 导致域名未解析，或 Mint `easytier-core` 误走代理 | 在 App「日志」查看预解析 IP；VPS 跑 `ss -tulnp \| grep 11010`；Mint 查 `journalctl -u mihomo \| grep easytier` | 放行 TCP/UDP `11010`；确认 Mint 策略含 `PROCESS-NAME,easytier-core,DIRECT` |
| **经 `:7897` 访问 Mint 本机 Docker 端口超时 / `502`** | Mihomo `interface-name: wlo1` + Docker `nat/OUTPUT` DNAT 导致包错发 `wlo1` | Mint 跑 `iptables -t nat -S OUTPUT` 看 `mihomo.service` 是否在 `DOCKER` 前 | 执行最新版 `/opt/mint-gateway/mint-gateway apply`；且用 `192.168.31.60` 或 `:10808` 访问宿主机 Docker 服务 |
| **手机提示「无法连接私人 DNS 服务器」** | 系统私人 DNS（DoT `:853`）绕过 VPN 在 5G 裸网卡探测被阻断 | 检查 Android 系统设置 → 私人 DNS | 关闭系统私人 DNS，改用 `home-agent`「整机透明 VPN」 |
| **在家 Wi-Fi 仍显示「在外模式」走中转** | 连在访客 Wi-Fi/异网段，或 Mint `:7897` 拒绝局域网访问 | 确认手机 IP 为 `192.168.31.x`；测 `curl -I http://192.168.31.60:7897` | 切回主 Wi-Fi，确认 Mihomo `allow-lan: true` 与防火墙放行 LAN `:7897` |
| **Linux 4.4 旧内核启动即退报 `EPERM`** | 非 Root 进程调用 `SO_BINDTODEVICE("lo")` 被旧内核拒绝 | 查看 App「日志」最后一行错误 | 使用 `home-agent`（默认 `--bind-device false` + `--rpc-portal-whitelist 127.0.0.1,::1`） |
| **Mint 日志每 5 秒出现 `:11010` 握手错误** | 旧版客户端（`v1.0.0`）在家探测直接 TCP connect `:11010` | Mint 查 `journalctl -u easytier@default -n 30` | 升级至 `home-agent v1.0.1+` / `U39 v11.2.1+`（已改为仅同网段探测 `:7897`） |

---

## 9. 安全与隐私边界

- 本仓库公开配置、文档与 `home-agent` 默认值均使用占位参数（`10.100.0.0/24`、`10.100.0.2`、`relay.example.com`），不包含任何个人域名、真实公网 IP 或密钥。
- `enable_exit_node = true` 与 `[[proxy_network]]` 仅可在强随机 `network_secret` 的私有组网内启用，严禁加入公共共享网络。
- Git 仓库不提交 `.so` / `.apk` 二进制产物；Release 中的 APK 内置未修改的官方 `EasyTier v2.6.4` 与 `hev-socks5-tunnel (sockstun v9.0)` ARM64 组件。
