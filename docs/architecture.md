# 一次请求如何穿过 mint

[项目入口](../README.md) · [规则与 DNS](policy.md) · [部署](deployment.md) · [运维](operations.md)

本文记录 2026-12-23 核对的单臂 Linux Mint 部署。地址用于解释报文路径。公开模板另用 `10.100.0.2` 表示可选 EasyTier 地址，实际地址、私有节点与账户均不随仓库分发。

## 一台主机，四种入口

```mermaid
flowchart LR
  A[手机或电视] -->|IPv4 网关 .60| I[wlo1]
  I --> R[策略路由表 2022]
  R --> F[转发守卫与 MGW_LAN]
  F --> T[Meta TUN]
  T --> M[mihomo 规则引擎]
  E1[在外手机 / 平板<br/>home-agent · mapdns] -->|EasyTier P2P / 中转| ET[et0 10.100.0.2]
  E2[官方 EasyTier App<br/>出口节点 / PC] -->|EasyTier P2P / 中转| ET
  ET -->|port-forward :7897| X[混合端口 7897]
  ET -->|et0 ↔ Meta / 表 2022| T
  ET -->|mint_easytier_nat SNAT| LAN[局域网 192.168.31.0/24]
  B[支持系统代理的 Mac 应用] -->|下载 PAC 8080| P[PAC 服务]
  B -->|PAC 选择 PROXY| X
  C[Mac 本地 TUN] -->|SOCKS5| X
  X --> M
  M -->|nat/OUTPUT cgroup 绕过| DK[本机 Docker 端口]
  M -->|DIRECT| W[wlo1 经主路由]
  M --> G[策略组与节点]
  G --> W
  A -->|DNS 53| D[dnsmasq]
  C -->|DNS 53| D
  D -->|回环 1053| H[mihomo DNS]
  H -->|指定组的 DoH| G
  H -->|国内或引导解析| W
```

主路由 `.1` 继续提供 DHCP、互联网出口与 NAT。mint `.60` 用同一块 Wi-Fi 网卡收、发报文，既是客户端的下一跳，也是代理连接的发起者。无线链路会共同消耗空口容量。多设备同时下载时先测局域网吞吐、丢包与重传，再看节点延时。单个节点的延时测试不能代表整条链路的带宽。

| 入口 | 谁决定是否交给 mint | 到达方式 | 缺口 |
|---|---|---|---|
| 静态网关 | 客户端 IPv4 路由表 | 目标仍是外部 IP，二层下一跳为 mint | 同网段直连、原生 IPv6、蜂窝网络、独立 VPN 有其他路径 |
| PAC | 理解 PAC 的应用 | 本地执行 FindProxyForURL，选 DIRECT 或 HTTP 代理 | 忽略系统代理的应用、普通 UDP 不受 PAC 控制 |
| Mac TUN | 本机 Clash Verge | Fake-IP 映射、私网绕行、SOCKS5 交给 mint | 路由排除、SOCKS5 UDP 支持及备用网络可达性都需验证 |
| EasyTier 远程回家 | `home-agent`（`VpnService + mapdns`）或官方 App（出口节点 + `0.0.0.0/0`） | 加密 P2P / 中转连入 `et0`（`10.100.0.2`），转交 `:7897` 或 `Meta` TUN，访问 LAN 经 `mint_easytier_nat` SNAT | 需公网中转节点配合对称 NAT 打洞；客户端虚拟 IP 必须与 `et0` 同 `/24` 网段且唯一 |

## 跟踪手机访问 ChatGPT

1. 手机从同段地址向 `.60:53` 发起查询。Linux 的 `local` 表优先命中本机地址，报文进入 INPUT。dnsmasq 交给回环的 mihomo DNS。域名对应的海外 DoH 请求由 AI-GPT 组发出。客户端拿到真实地址。
2. 手机向目的 IP 的 443 端口建连。目标在本地 `/24` 之外，手机通过 ARP 找到 `.60`。进入 `wlo1` 的 IP 包仍带有手机源地址。授权靠接口与源网段，设备没有逐一认证。
3. Linux 完成路由查找后进入 FORWARD。现网的 `ip -4 rule` 在优先级 9000–9010 之间处理 TUN。9000 对 TUN 内部网段查表 2022，9001 对非 53 端口先查 main 并抑制默认路由，同时安排 Meta 入站绕行，9002 将符合条件的流量送入表 2022。该表用多个前缀覆盖目的地址，例子 `1.1.1.1 via 198.18.0.2 dev Meta`。重建 TUN 后应实时查询，切勿硬编码这些序号。
4. `ip mint_gateway` 的 nftables forward 链先运行。`wlo1` 来源为 `192.168.31.0/24` 且出口不是 `Meta` 时丢弃，已做 DNAT 的连接返回原防火墙处理。随后 `DOCKER-USER → MGW_LAN` 允许到 Meta 的 TCP/UDP NEW、ESTABLISHED。全局 FORWARD 默认 DROP，其他 Docker 规则仍然生效。
5. mihomo 从 TUN 读出 TCP 或 UDP，依据 DNS 映射、域名或 IP 匹配规则。若识别为 `chatgpt.com`，命中 AI-GPT。mihomo 通过绑定的 `wlo1` 发起新连接，经主路由到节点，避免自身出站再次被 TUN 收走。国内 DIRECT 同样由核心建立直连。此路径无需为整个局域网另加 MASQUERADE，也无需访问 7897。
6. 回包由核心写回 Meta，内核向手机所在的 `wlo1` 转发。MGW_LAN 仅允许目的为本段的 RELATED、ESTABLISHED 回程。客户端看到原连接，面板仍能按客户端源地址定位。公网看到的地址由实际出站路径决定。

域名恢复有边界。现网未启用全局 sniffer。客户端自带加密 DNS、共享 CDN 地址、缓存和直接访问 IP 都可能让核心只能按 IP 或 MATCH 决策。这里没有解密 HTTPS 内容。DNS 策略、流量规则、当前节点、网站给出的国家是四类证据。

## 跟踪外出手机经 EasyTier 访问外网与内网

完整参数表、各机配置模板与排障步骤见 [EasyTier 回家透明网关](easytier-home-gateway.md)，这里概括报文在 Mint 侧的关键交汇点：

1. **`home-agent`（推荐，`:7897` 代理路径）**：手机端 `VpnService` 捕获 `tun0` 流量后由内置 `mapdns` 将域名映射为假 IP（`198.19.64.0/18`），不走 5G 运营商 DNS 也不依赖系统私人 DNS；`hev-socks5-tunnel` 还原真实域名后经 SOCKS5 发往 `127.0.0.1:7897`，由 EasyTier `--no-tun` 加密转发至 Mint `10.100.0.2:7897`。Mihomo 直接按域名匹配策略组并用远程 DoH 解析，国内与内网 `DIRECT`。
2. **官方 App 出口节点（`et0 → Meta` 转发路径）**：原始 IP 包以 `10.100.0.20` 为源地址进入 `et0`；`ip rule 8000` 保证 `10.100.0.0/24` 内部互访留在 `main` 表，其余流量命中表 `2022` 进入 `Meta` TUN，并由 `MGW_LAN` 的三条 `et0 ↔ Meta` 规则放行。
3. **访问局域网与宿主机 Docker 端口**：访问其他 `192.168.31.x` 主机依赖 `[[proxy_network]] 192.168.31.0/24`、`proxy_forward_by_system = true` 与 `table ip mint_easytier_nat`（`et0 → wlo1` masquerade）；经 `:7897` 访问 Mint 宿主机 Docker 映射端口时，依赖 `mint-gateway` 在 `nat/OUTPUT` 顶部插入的 `-m cgroup --path system.slice/mihomo.service -m addrtype --dst-type LOCAL -j RETURN`，避免 Mihomo 的 `interface-name: wlo1` 绑定在 Docker DNAT 后错发 `wlo1` 导致 `502` / 超时。

## 透明接管与失效边界

| 核对点 | 现网观察 | 设计含义 |
|---|---|---|
| TUN | Linux amd64 mihomo v1.19.33，文件 `mips`，控制器 `/configs` 返回 `Mips` | 此值仅记录该构建行为。其他版本先用其支持的栈做配置检查和实测，不凭字符串推断实现 |
| 内核 | `ip_forward=1`，all 与 wlo1 的 `send_redirects=0` | 禁止同接口转发时建议手机绕过 mint。首次授权保留原 redirect 值 |
| 路由 | auto-route 开，strict-route 关，auto-detect-interface 开，DNS 劫持 `any:53` | 仅靠自动路由不能保证故障阻断。到本机 53 另有输入链 |
| TUN 排除 | `192.168.0.0/16`、`10.42.0.0/16`、`10.43.0.0/16`、`172.16.0.0/12`、`100.64.0.0/10`、`10.100.0.0/24` | 排除表示不进 TUN，经 mint 转发时仍可能被守卫丢弃。跨网段 NAS、容器、组网需单测 |
| 宿主机 Docker 回环 | `nat/OUTPUT` 顶部对 `system.slice/mihomo.service` 且 `--dst-type LOCAL` 执行 `RETURN` | 避免 Mihomo（`interface-name: wlo1`）访问本机 Docker 映射端口时被 DNAT 到桥接网段后错发 `wlo1` 超时 / `502` |
| DNAT | 守卫对已转换目的地址的连接提前返回 | 保留 Docker 端口映射。返回不等于无条件放行，也不受普通转发阻断承诺覆盖 |
| IPv6 | mihomo 与 DNS 配置关闭 IPv6，本次未修改网络 RA 或主路由 | 不能阻止设备通过其他 IPv6 默认路由出网。代理节点可用 IPv6 访问网站 |

可选的[校园网认证例外](campus-portal.md)仅对已授权客户端到指定认证主机的 TCP 80、801 生效，独立于 TUN。

TUN 消失而守卫仍在时，普通 LAN 流量即使重新选到主路由也会被拦。mint 断电时客户端没有可用下一跳。守卫被清空、启动竞争、DNAT、客户端自行换网或同段直连均有不同结果。守卫也不会阻止规则明确选择 DIRECT。故障验证要检查转发路径及丢包增量，不能仅看服务状态。

## 服务、监听和信任范围

| 服务 | 数据或控制入口 | 生命周期与风险 |
|---|---|---|
| `mihomo.service` | 7897 TCP/UDP、Meta、127.0.0.1:1053、9090 控制器 | 独立运行，Restart=always。面板 metacubexd 从本地 UI 目录加载，管理 API 能改运行状态 |
| `mint-client-dns.service` | wlo1 与可选 et0 地址的 53 TCP/UDP | dnsmasq bind-dynamic，受 nft 输入链限制，失败重启。独立于系统 resolver |
| `pac-proxy.service` | HTTP 8080 | GET/HEAD 分发 PAC 和轻量客户端 YAML。配置中不得嵌入订阅或控制器凭据 |
| `mint-gateway.service` | 无监听 | oneshot + RemainAfterExit，启动或 reload 执行 apply。跟随 Docker 的停止或重启，运行状态不能证明规则仍在 |
| `easytier@default.service` | `et0`（`10.100.0.2/24`）、`11010–11012`、`127.0.0.1:15888` | 独立运行，`ExecStartPost` 加载 `mint_easytier_nat` 表（`et0 → wlo1` masquerade）；Mihomo 通过 `PROCESS-NAME,easytier-core,DIRECT` 防止打洞流量误走代理 |
| `mihomo-update.timer` | 无监听 | 本地时间 04:17 加最多 300 秒随机延迟，Persistent 可补跑。检测服务退出码和最后一次成功发布 |
| Mac LaunchAgent | 本地 networksetup | 每 60 秒检查默认路由对应服务的 PAC。它无法证明代理核心健康，也无法识别改写 PAC 的进程 |

生产快照中 7897、8080、9090 使用通配监听。生产 PAC 程序以整个 `/opt/pac/` 为静态根目录，同目录备份可能被读取。应把备份移出服务目录并限制访问。公开程序仅允许两个指定路径。监听状态不说明公网是否可达。部署前将入口限于可信来源，控制器优先绑定回环并用 SSH 隧道。未使用的组网地址应同时从 DNS 监听、防火墙、客户端模板和路由排除中移除。网关守卫检查 FORWARD，无法保护本机 INPUT 上的管理端口。

## 控制与发布路径

`mihomo-update.timer → mihomo-update.service → update.sh → gen-config.py`。生成器读取本地 File provider 和规则源，组合各策略组、规则、DNS、PAC 与客户端模板，校验后写快照、替换正式文件并交由更新流程重载。运行中的 API、磁盘配置和客户端缓存必须分别核对。

- 生产有三个 File provider。主订阅由更新程序拉取并写入本地文件，避免核心直接拉取失败造成空组。生产 update.sh 会先刷新第二个池，检查 proxies 非空后再替换，失败沿用缓存。第三个池单独维护。第二个池可能已更新但后续配置生成失败。脚本在 reload 后输出的日志也不能替代实际健康检查。公开生成器只刷新主订阅。
- 生产生成器将配置、客户端 YAML、PAC、测试用例及 `manifest.json` 留在 `/opt/mihomo-migrate/releases/`，保留最近 5 版。`os.replace` 保证单个文件替换，多文件更新和重载之间仍有窗口。备份还需覆盖 provider 和生成器输入。不要发布版本目录。
- `store-selected` 已启用，重载后检查手动选择与当前候选。`/etc/mihomo/config.yaml` 是产物。直接编辑会被下次发布覆盖。旧 GUI、历史规则目录和新服务不能同时作为写入源。

## 真实验收及未覆盖场景

隔离网段 HTTP 探针访问 Google、腾讯、Cloudflare、ChatGPT、Claude、X 的测试端点均返回 200，STUN 收到匹配事务的回复。临时将实验源的一个目的地址指向 main 后，守卫丢弃 2 包。正式环境两台设备同时出现有下行字节的 Tun TCP 和 UDP 连接。EasyTier 回家路径已通过 `home-agent`（5G 蜂窝网络 + `mapdns`）与 Mint `et0` 验证可正常分流国内外站点、宿主机 Docker 服务及多设备同时在线（每设备唯一虚拟 IP 与 `--machine-id`）。以上证据支持基本转发和对应样本，不代表登录成功、流媒体解锁、所有游戏可用或匿名性保证。未做生产断电与整机重启。
