# LAN-agent

**一台 Linux Mint 主机，为局域网提供可按设备选用的 IPv4 透明网关、DNS 分流和显式代理。**

主路由继续发放 DHCP 地址。手机或电视可单独改网关与 DNS，Mac 也能使用 PAC 或轻量 TUN。Linux 上的 mihomo 统一处理规则和节点选择。

```mermaid
flowchart LR
    Phone[局域网手机 · 电视] -->|网关| Meta[Linux Meta TUN]
    Away[在外手机 · 平板<br/>home-agent] -->|EasyTier P2P / 中转| ET[et0 10.100.0.2]
    ET -->|":7897 / Meta"| Meta
    Mac[Mac] -->|PAC 或 SOCKS5| Port[7897]
    Phone -->|DNS| Local[53 → 1053]
    Meta --> Rules[mihomo]
    Port --> Rules
    Local --> DNS[按域名选上游]
    Rules --> Direct[直连]
    Rules --> Pools[媒体 · AI · 镜像 · 日常]
    DNS --> Pools
    DNS --> LocalDNS[国内或内网 DNS]
```

## 从这里开始

| 你要做的事 | 先读 |
|---|---|
| 跟踪一个 TCP、UDP 或 DNS 请求，理解 TUN、Docker 和故障阻断 | [架构分析与真实验收](docs/architecture.md) |
| 看懂 18 个组、Google 例外、节点回退和 DNS 出口 | [策略设计与现网对照](docs/policy.md) |
| 在全新 Linux 主机安装、升级、管理面板或恢复备份 | [服务端部署](docs/deployment.md) |
| 启用网关、接入终端、管理 Mac PAC 守护或排查断网 | [运行维护](docs/operations.md) |
| 在外用 Mac 经 UU 远程接入家里的 mint | [两条 TCP 映射与验收](docs/uu-remote.md) · [Clash Verge 配置](macos/mint-UU-mac.yaml) |
| 校园网登录页被拒绝、Docker 网桥与认证地址冲突 | [按需启用认证通道](docs/campus-portal.md) |
| 在外用手机/平板经 EasyTier 复用家中 Mihomo（含零 DNS 污染方案与全机参数表） | [EasyTier 回家透明网关](docs/easytier-home-gateway.md) · [`easytier/` 多机配置模板](easytier/) · [`home-agent` Android 源码](android/home-agent/README.md)（APK 见 Releases） |
| 检查信任边界和提交隐私 | [安全说明](SECURITY.md) |

## 选择部署方式

**默认精简模式**适合先跑通可信 HTTPS 订阅、显式代理和配置分发。默认不启用服务端 TUN。

**旁路由模式**需要按部署文档配置 `LAN_PROFILE=gateway`，准备地理数据库并确认 Meta 路由，再按运行维护文档安装 `gateway/`。示例依赖 systemd、iptables-nft、现有 Docker `DOCKER-USER` 挂接和 IPv4 转发。先试一台设备，验证后再授权整个可信网段。

| 示例参数 | 用途 |
|---|---|
| `192.168.31.1` | 主路由和内网解析 |
| `192.168.31.60` | mint 的固定地址，接入设备的 IPv4 网关与 DNS |
| `wlo1` / `Meta` | 物理网卡与 TUN |
| `7897` / `8080` | HTTP、SOCKS5 混合端口与客户端文件服务 |
| `127.0.0.1:9090` | 公开配置的控制器，建议经 SSH 隧道管理 |
| `10.100.0.0/24` / `10.100.0.2` / `11010` | EasyTier 回家组网示例网段、mint 虚拟 IP 与监听端口 |

公开版提供 [529 条规则](server/policy.json)，生成 535 条 DNS 策略。生产统计还包含私有例外与订阅规则，不能把公开版直接覆盖到生产机。规则组名称不承诺出口国家。IPv6、其他 VPN 及蜂窝网络不在本项目的 IPv4 转发保护范围内。

## 本地验证

需要 Python 3.10+ 和 PyYAML。以下命令使用合成节点，不访问实际订阅，不修改网络服务。可选的内核校验需要自行提供本地数据文件。

```bash
python3 -B tests/check.py
bash -n server/update.sh
bash -n macos/pac-guard.sh
# 运行 Android home-agent 纯 Java 单元测试（需 JDK 17 与 Android SDK API 34）
(cd android/home-agent && ./build.sh --test)
# 使用本机核心及只读数据目录，包含 Country.mmdb、geoip.dat、geosite.dat
MIHOMO_BIN=/usr/local/bin/mihomo MIHOMO_DATA=/etc/mihomo python3 -B tests/check.py
```

修改策略请同时更新 `server/gateway-tests.json`，说明域名例外及回退结果。检查 staged diff，避免提交运行时配置和订阅数据。静态验证通过后仍需在目标主机测试 DNS、双向流量、节点可用性与重启行为。

## 许可与上游

本仓库原创代码及文档采用 [MIT License](LICENSE)。[mihomo](https://github.com/MetaCubeX/mihomo)、[metacubexd](https://github.com/MetaCubeX/metacubexd)、[Clash Verge Rev](https://github.com/clash-verge-rev/clash-verge-rev)、[dnsmasq](https://thekelleys.org.uk/dnsmasq/doc.html)、[EasyTier](https://github.com/EasyTier/EasyTier)、[hev-socks5-tunnel](https://github.com/heiher/hev-socks5-tunnel)、地理数据库和订阅数据按各自许可使用。Git 仓库不提交这些软件的二进制、私人节点或订阅授权；Release 中的 `home-agent` APK 内置未修改的官方 EasyTier 与 `hev-socks5-tunnel` ARM64 组件。
