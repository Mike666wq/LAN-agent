# LAN-agent

**一台 Linux 网关主机，同时提供家庭局域网 IPv4 透明旁路由、按域名分流 DNS、桌面客户端显式代理（PAC / UU 远程）以及基于 EasyTier 的跨网零 DNS 污染回家透明网关。**

主路由继续负责 DHCP、宽带拨号与默认 NAT。局域网设备可按需把网关和 DNS 指向 mint，桌面客户端可走 PAC 或轻量 TUN，**在外出的 4G/5G 或外部 Wi-Fi 环境下，远程客户端还可通过 EasyTier + `home-agent` 加密接入内网网关，直接复用全部规则、无污染远程 DoH 与家庭内网服务。**

---

## 全局架构总览

图中按网络角色区分设备。`mint` 是网关示例名，地址和节点名均为配置示例。内网转发设备负责端口映射，远程客户端通过映射访问网关。

```mermaid
flowchart LR
    subgraph LAN["家庭局域网（192.168.31.0/24）"]
        LanClient["内网设备<br/>（静态网关 .60）"]
        Desktop["桌面客户端<br/>（PAC / 轻量 TUN）"]
    end

    subgraph Remote["外出网络（4G / 5G / 外部 Wi-Fi）"]
        AwayApp["Android 客户端<br/>home-agent（mapdns + --no-tun）"]
        RemoteDesktop["macOS / Windows 客户端<br/>Home Agent Desktop（TUN + Mint :53）"]
    end

    Relay["公网中转 VPS<br/>10.100.0.1/24<br/>TCP/UDP 11010"]

    LanClient -->|"wlo1 → 表 2022 → 守卫"| Meta["Linux Meta TUN"]
    LanClient -->|"DNS :53"| Local["dnsmasq :53 → :1053"]
    Desktop -->|"PAC :8080 / SOCKS5 :7897"| Port["混合端口 :7897"]

    AwayApp -->|"P2P 优先 / 中转"| ET["EasyTier et0<br/>10.100.0.2/24"]
    RemoteDesktop -->|"P2P 优先 / 中转"| ET
    AwayApp -. "信令 / 兜底" .-> Relay
    Relay -.-> ET
    ET -->|"port-forward :7897"| Port
    ET -->|"et0 ↔ Meta"| Meta
    ET -->|"mint_easytier_nat SNAT"| LanClient

    Meta --> Rules["mihomo 规则引擎<br/>533 条规则 · 20 策略组"]
    Port --> Rules
    Local --> DNS["539 条 DNS 策略<br/>按域名分组 DoH"]
    Rules -->|"nat/OUTPUT cgroup 绕过"| Docker["宿主机 Docker 端口"]
    Rules --> Direct["国内 / 内网 DIRECT"]
    Rules --> Pools["媒体 · AI · 镜像 · 日常"]
    DNS --> Pools
    DNS --> LocalDNS["国内或内网 DNS"]
```

| 接入场景 | 客户端入口 | 核心机制 | 文档 |
|---|---|---|---|
| **家庭透明旁路由** | 网关与 DNS 设为 `192.168.31.60` | 策略路由表 `2022` → `mint_gateway` 守卫 → `MGW_LAN` → `Meta` TUN | [架构](docs/architecture.md) · [运维](docs/operations.md) |
| **桌面客户端显式代理** | PAC `http://192.168.31.60:8080/proxy.pac` 或 `7897` | `pac-proxy` 分发规则，可选 `pac-guard` 每 60s 守护 | [运维](docs/operations.md) |
| **UU 远程接入（macOS）** | `macos/mint-UU-mac.yaml` | 经内网转发设备 将 `:7897` 与 DNS 映射回本机回环 | [UU 远程](docs/uu-remote.md) |
| **远程客户端接入内网** | `home-agent`（APK / DMG / EXE 见 Releases）或官方 EasyTier | Android `VpnService + mapdns`；桌面端原生 TUN + Mint `:53`（防泄漏 NRPT） | [EasyTier 手册](docs/easytier-home-gateway.md) · [桌面端](desktop/home-agent/README.md) |

---

## 核心工作原理解析

1. **局域网透明接管与故障阻断（Fail-Closed）**  
   内核 `ip_forward=1` 且关闭 `send_redirects`，利用 `ip rule`（表 `2022`）把外部流量送入 `Meta` TUN。`mint_gateway` nftables forward 链在进入 `DOCKER-USER → MGW_LAN` 前先校验：来源为 `192.168.31.0/24` 且出口不是 `Meta` 的普通转发包直接丢弃，确保 TUN 异常时不会静默裸连泄漏。详见 [架构分析与真实验收](docs/architecture.md)。
2. **规则与 DNS 严格同组对齐**  
   公开版基于 `server/policy.json` 生成 **533 条流量规则**与 **539 条 DNS 策略**：海外 AI / 媒体 / 镜像域名强制绑定各自策略组的远程 DoH，国内与内网域名走国内/主路由解析，避免 DNS 出口与流量出口错位。详见 [策略设计与现网对照](docs/policy.md)。
3. **EasyTier 跨网回家（防回环、SNAT 与 Docker 绕过）**  
   - **防回环**：`PROCESS-NAME,easytier-core,DIRECT` 与 `route-exclude-address: 10.100.0.0/24` 确保 EasyTier 的 STUN 打洞与虚拟网段不被 `Meta` 劫持；
   - **局域网互通**：`[[proxy_network]] 192.168.31.0/24` + `proxy_forward_by_system = true` + `mint_easytier_nat`（`et0 → wlo1 masquerade`），免改主路由静态路由；
   - **宿主机 Docker 端口修复**：因 Mihomo 绑定 `interface-name: wlo1`，直接访问宿主机 Docker 映射端口会被 Docker `nat/OUTPUT` DNAT 后错发 `wlo1` 导致 `502` / 超时；`mint-gateway` 在 `nat/OUTPUT` 顶部插入 `system.slice/mihomo.service` + `LOCAL RETURN` 绕过规则，直走 `docker-proxy` 彻底修复。
4. **Android 端零 DNS 污染（`home-agent`）**  
   Android 系统「私人 DNS（DoT `:853`）」在 5G 下经常绕过 VPN 探测失败。`home-agent` 采用 **Android `VpnService` + `hev-socks5-tunnel`（内置 `mapdns`）+ EasyTier 2.6.4 `--no-tun`**：域名查询在客户端本地映射为 `198.19.64.0/18` 假 IP，连结时还原为真实域名通过 SOCKS5 原样交给内网网关的 Mihomo 远程解析；同时自动用 Java `InetAddress` 预解析中转与 STUN（避开 Android 无 `/etc/resolv.conf`）、关闭 `SO_BINDTODEVICE` 兼容 Linux 4.4、持久化每设备唯一 `--machine-id` 防多设备互踢，并在保存配置时校验 `/24` 网段与自动重启。完整逐跳追踪见 [EasyTier 回家透明网关](docs/easytier-home-gateway.md)。

5. **订阅更新与失败恢复**

   公开版先暂存主订阅和配置，通过静态检查后重启 Mihomo，核对新进程、代理组和节点。网关模式还会检查 DNS 应答。通过后才发布客户端文件和成功快照。重启可能短暂中断连接。生产 mint 使用热重载，验收失败时整批回退。详见[更新与恢复](docs/operations.md#订阅更新与恢复)。

---

## 文档导航（从这里开始）

| 你要做的事 | 先读 |
|---|---|
| 跟踪 TCP、UDP、DNS 穿过 mint（含 TUN、Docker、守卫与 EasyTier 交汇点） | [架构分析与真实验收](docs/architecture.md) |
| 彻底搞懂 EasyTier 回家原理、网关、中转节点与客户端配置 | [EasyTier 回家透明网关](docs/easytier-home-gateway.md) · [`easytier/` 模板](easytier/) · [`home-agent` 源码](android/home-agent/README.md) |
| 看懂策略组、Google 例外、节点回退与 DNS 出口 | [策略设计与现网对照](docs/policy.md) |
| 在全新 Linux 主机安装、升级、管理面板或恢复备份 | [服务端部署](docs/deployment.md) |
| 启用透明网关、接入局域网终端、管理 macOS PAC 守护或排查断网 | [运行维护](docs/operations.md) |
| 通过 UU 远程接入内网网关 | [两条 TCP 映射与验收](docs/uu-remote.md) · [Clash Verge 配置](macos/mint-UU-mac.yaml) |
| 校园网认证页被拒绝或与 Docker 网桥冲突 | [按需启用认证通道](docs/campus-portal.md) |
| 检查信任边界与提交隐私 | [安全说明](SECURITY.md) |

---

## 仓库目录结构

```text
.
├── server/                     # Mihomo 服务端生成、策略、DNS、PAC 与 systemd 单元
│   ├── update.sh / gen-config.py # 暂存订阅、校验配置、验收运行状态和失败回滚
│   ├── gateway_profile.py      # 旁路由模式规则组、DNS 策略与 TUN（含 10.100.0.0/24 排除）
│   ├── policy.json             # 533 条公开分流规则（含 easytier-core DIRECT）
│   ├── client-dns.conf / .nft  # dnsmasq（wlo1 + et0）与入站限制
│   ├── pac-server.py / templates/
│   ├── test-rules.py / rule-tests.json / gateway-tests.json
│   └── systemd/                # mihomo / mihomo-update / mint-client-dns / pac-proxy
├── gateway/                    # mint 旁路由防火墙与故障阻断脚本
│   ├── mint-gateway            # 维护 MGW_LAN、mint_gateway、et0 ↔ Meta、Docker cgroup 绕过
│   └── mint-gateway.service
├── easytier/                   # 多机 EasyTier 脱敏配置模板与持久化 SNAT
│   ├── relay.docker-compose.yml.example
│   ├── easytier@.service.example
│   ├── default.conf.example    # Linux 网关配置
│   ├── desktop.conf.example    # Windows / macOS / Linux 客户端配置
│   ├── easytier-nat.nft
│   └── easytier-nat.service-dropin.conf
├── android/home-agent/         # 独立免 Root Android ARM64 客户端（APK 见 Releases）
├── desktop/home-agent/         # 跨平台桌面端（Tauri v2，macOS .dmg / Windows .exe 见 Releases）
├── .github/workflows/          # 多平台统一构建与发布 Release 工作流
├── macos/                      # macOS PAC 守护脚本、LaunchAgent 与 UU 远程配置
├── docs/                       # 7 篇架构、策略、部署、运维与排障手册
├── tests/check.py              # 规则、客户端配置、EasyTier 资产和订阅发布回归校验
├── SECURITY.md                 # 安全与隐私发布规范
└── LICENSE                     # MIT License
```

---

## 部署模式与示例参数全景表

- **默认精简模式**：先跑通可信 HTTPS 订阅、显式代理（`:7897`）与配置分发，默认不开启服务端 TUN。
- **旁路由 + EasyTier 完整模式**：配置 `LAN_PROFILE=gateway`、地理数据库与 `gateway/mint-gateway` 后启用局域网透明转发；再按 [EasyTier 回家透明网关](docs/easytier-home-gateway.md) 部署 `easytier/` 与 `home-agent` 获得跨网零 DNS 污染体验。

| 示例参数 | 所属网络 | 用途 |
|---|---|---|
| `192.168.31.1` | 家庭 LAN | 主路由、DHCP 与内网解析 |
| `192.168.31.60` | 家庭 LAN | 网关主机示例地址（局域网网关、DNS 与代理） |
| `wlo1` / `Meta` / `et0` | Mint 接口 | 物理网卡 / Mihomo TUN / EasyTier 虚拟网卡 |
| `7897` / `8080` / `53` | Mint 端口 | 混合代理 / PAC 与 YAML 分发 / 分流 DNS |
| `127.0.0.1:9090` | Mint 回环 | Mihomo 控制面板 API（建议经 SSH 隧道访问） |
| `10.100.0.0/24` | EasyTier 虚拟网 | 示例组网段（中转 `.1` / Mint `.2` / 桌面客户端 `.11` / 移动客户端 A `.14` / 移动客户端 B `.20`） |
| `11010` / `127.0.0.1:15888` | EasyTier 端口 | 节点信令与中转（TCP/UDP）/ 本机 `easytier-cli` RPC |
| `198.19.0.2/30` / `198.19.64.0/18` | `home-agent` 本地 | Android `tun0` 地址与 `mapdns` 假 IP 池（`MTU 1360`） |

公开版生成 [533 条规则](server/policy.json)与 539 条 DNS 策略。生产统计还包含私有例外与订阅规则，切勿把公开版直接覆盖生产机。IPv6、其他 VPN 与蜂窝网络不在 IPv4 转发守卫保护范围内。

---

## 本地验证

本地测试需要 Python 3.10+、PyYAML 和 OpenSSL。Android 单元测试另需 JDK 17 与 Android SDK API 34。发布测试使用临时目录、本地 HTTPS 和合成节点。可选的真实核心测试还需要 `dig`、空闲的 `127.0.0.1:1053` 及 Geo 数据目录。测试覆盖核心重启后加载的分组和 provider、本地 DNS 应答及故障回滚。运行测试时禁用 TUN，DNS 上游指向本地测试服务器。

```bash
python3 -B tests/check.py
bash -n server/update.sh
bash -n macos/pac-guard.sh
# 运行 Android home-agent 纯 Java 单元测试
(cd android/home-agent && ./build.sh --test)
# 可选：验证真实核心的语法、运行和回滚（Country.mmdb / geoip.dat / geosite.dat）
MIHOMO_BIN=/usr/local/bin/mihomo MIHOMO_DATA=/etc/mihomo python3 -B tests/check.py
```

---

## 安全与许可

发布前请务必阅读 [SECURITY.md](SECURITY.md)（不要提交订阅、真实公网 IP、个人域名、密钥、运行时配置或 `.so`/`.apk` 二进制）。

本仓库原创代码及文档采用 [MIT License](LICENSE)。[mihomo](https://github.com/MetaCubeX/mihomo)、[metacubexd](https://github.com/MetaCubeX/metacubexd)、[Clash Verge Rev](https://github.com/clash-verge-rev/clash-verge-rev)、[dnsmasq](https://thekelleys.org.uk/dnsmasq/doc.html)、[EasyTier](https://github.com/EasyTier/EasyTier)、[hev-socks5-tunnel](https://github.com/heiher/hev-socks5-tunnel)、[Wintun](https://www.wintun.net/)、[Tauri v2](https://v2.tauri.app/)、地理数据库和订阅数据按各自许可使用。Releases 中的 `home-agent` 安装包内置未修改的官方 EasyTier v2.6.4（Android 另含 `hev-socks5-tunnel`，Windows 另含 Wintun）组件。
