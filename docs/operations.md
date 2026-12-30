# 网关上线、客户端接入和恢复

[服务端部署](deployment.md) · [架构](architecture.md) · [规则](policy.md)

## 先确认网络条件

示例机器只有一块 LAN 网卡 `wlo1`，主路由 `.1`、mint `.60` 使用 `192.168.31.0/24`。为服务器保留地址，确认 Wi-Fi 无客户端隔离。换网段时同步修改 `gateway/mint-gateway` 的 LAN 常量、单机保护地址、状态示例、测试 DNS、接口名与 sysctl 键，并检查 `server/` 全部地址和反查后缀及 macOS 的 PAC_URL。脚本单设备模式保留末段 0、1、60、203、204、255，网段模式按整段放行。

本项目依赖现有 Docker 的 iptables 后端和 DOCKER-USER 跳转。不要为通过检查手工添加空链。原生 nftables Docker 后端、无 Docker 主机、多出口和不同接口名需要重新设计挂接。示例基于 iptables-nft，保持默认 FORWARD DROP。先备份防火墙和当前网络配置，保留控制台或独立管理网络。

## 在服务端启用透明转发

先完成 [服务端网关模式](deployment.md)，确认 Meta 已存在且出口绑定正确。以下命令在 Linux 仓库根目录的 root Bash 逐组执行。第一段只核对条件，任一失败都先停下。

```bash
set -euo pipefail
systemctl is-active mihomo mint-client-dns docker
ip -4 addr show dev wlo1
ip link show Meta
ip -4 rule
ip -4 route get 1.1.1.1 from 192.168.31.177 iif wlo1
test "$(sysctl -n net.ipv4.ip_forward)" = 1
iptables -C FORWARD -j DOCKER-USER
iptables -S FORWARD | grep -Fx -- '-P FORWARD DROP'
command -v nft iptables-restore dig curl
```

缺工具时安装 `iptables nftables iproute2 dnsutils curl python3`。若未启用 IPv4 转发，先审查所有接口的转发策略，再由管理员在 `/etc/sysctl.d/` 持久配置 `net.ipv4.ip_forward=1`。开启该项会改变系统路由行为，之后复核 redirects 和防火墙。安装前确认没有同名管理程序或 MGW_LAN、mint_gateway 表冲突。

```bash
install -d -m 0700 /opt/mint-gateway
install -m 0755 gateway/mint-gateway /opt/mint-gateway/mint-gateway
ln -s /opt/mint-gateway/mint-gateway /usr/local/sbin/mint-gateway
install -m 0644 gateway/mint-gateway.service /etc/systemd/system/
systemctl daemon-reload
systemctl enable --now mint-gateway.service
mint-gateway add 192.168.31.177
mint-gateway check
```

`ln -s` 只用于首次安装。首次 apply 可能没有客户端，`add` 会加载规则并保存 `/opt/mint-gateway/client`。CLI 用文件锁串行化变更，先写临时状态再替换。添加前保存 redirect 值。网关升级前额外备份 `/opt/mint-gateway`、`/etc/systemd/system/mint-gateway.service` 和 `/usr/local/sbin/mint-gateway` 链接，服务端归档不覆盖它们。

先让试点设备产生流量并验证。需要整个可信网段按需接入时再执行下面一组。访客和不可信设备应放在隔离网络。

```bash
mint-gateway add 192.168.31.0/24
systemctl reload mint-gateway
mint-gateway check
iptables -nvL MGW_LAN
nft list table ip mint_gateway
```

`check` 输出路由、链和一次 DNS 结果，不会替你判断策略是否正确。`reload` 重建专属规则和计数，主路由和 DHCP 都不动。状态是 active (exited) 符合 oneshot 的设计。系统或 Docker 重启后重新核验跳转及计数。不要通过清空全机防火墙排障。

## 内网设备接入

记下原 IP、DNS 与代理设置。在 Wi-Fi 详情将 DHCP 改为静态，iOS 在配置 IP 中选手动，网关字段名可能为路由器。每台设备使用不同且已保留的地址。不要把示例地址复制给第二台设备。

| 字段 | 值 |
|---|---|
| IP | 自己的同段空闲地址，先排除 DHCP 冲突 |
| 前缀或掩码 | 24 或 255.255.255.0 |
| 网关、首选 DNS | 都填 192.168.31.60 |
| 备用 DNS | 留空，系统必须填写时可重复首选值 |
| Wi-Fi HTTP 代理 | 无 |

首次验收暂时关闭客户端 VPN、自动切换移动数据、浏览器安全 DNS 和私人 DNS。分别访问国内、海外、AI 网站，查看 metacubexd 中该源 IP 的 Tun 类型和上下行字节。WebRTC 另看 UDP 3478 的实际策略。恢复客户端原有隐私功能后重测。只改 DNS 不会改变出口。无法设网关的设备可按应用能力选用显式代理或 PAC。

## macOS 客户端的三种接入方式

1. 日常使用系统自动代理，地址为 `http://192.168.31.60:8080/proxy.pac`。检查活动服务 `networksetup -getautoproxyurl "Ethernet"`。PAC 只对支持它的应用有效。终端可用 `curl --proxy http://192.168.31.60:7897 https://example.org/ -I` 单独检验混合端口。
2. 需要更多应用和 UDP 时，将 `http://192.168.31.60:8080/client-upstream.yaml` 导入 Clash Verge，允许 TUN，关闭会替换模板 DNS 的覆写。Fake-IP 留在 Mac，LAN 和可选 EasyTier 两个 SOCKS5 地址从隧道路由排除。DNS 列表中的两个地址不保证严格主备顺序。SOCKS5 fallback 的探测与 DNS 查询是两件事。未验证组网路径时不要依赖它离家使用。
3. macOS 客户端也可以只改网关与 DNS，关闭本地 TUN、PAC 和守护后再验证。多个入口并用时，应用可能先连 7897，不能据此判断透明链路。

### 确认 PAC 在哪一步直连

生产 PAC 对 17 个国内域名后缀及其子域返回 `DIRECT`，保留 STUN 例外。匹配仅在域名边界生效。管理入口单独精确匹配。公开 [PAC 模板](../server/templates/proxy.pac) 只包含基础本地例外，部署时按实际 DNS 与流量规则选择要增加的后缀。

`DIRECT` 让应用跳过显式 HTTP 代理。默认路由仍指向网关时，连接仍可能进入透明代理。先实际执行 `FindProxyForURL`，再查看新连接的入口类型与出口。`curl --noproxy '*'` 和 `curl --proxy` 可用来比较两条路径，但这两个命令都不能证明应用已加载新版 PAC。

### 外网使用 UU 远程

外出时可通过内网转发设备将 mint 的混合代理和 DNS 映射到远程客户端的回环端口。选择 [UU 专用 TCP 配置](../macos/mint-UU-mac.yaml)，按 [接入与恢复指南](uu-remote.md) 先验证映射再启动 TUN。

### 可选的 PAC 守护

仅建议在常驻可信 LAN 的 macOS 客户端上启用。该脚本根据默认路由选择网络服务，检查地址与启用状态，尝试 GET 成功后写回并复读。它不能验证 HTTP 服务器身份或 PAC 内容。漫游到另一个同地址网络有风险。已有同类守护时不要再安装第二份。以下操作从仓库根目录执行，`--check` 仅报告状态，LaunchAgent 会修改代理设置。

```bash
bash macos/pac-guard.sh --check
mkdir -p "$HOME/.config/lan-agent/scripts" "$HOME/.config/lan-agent/logs" "$HOME/Library/LaunchAgents"
install -m 0755 macos/pac-guard.sh "$HOME/.config/lan-agent/scripts/"
agent="$HOME/Library/LaunchAgents/local.lan-agent.pac-guard.plist"
install -m 0644 macos/local.lan-agent.pac-guard.plist "$agent"
plutil -replace ProgramArguments.1 -string "$HOME/.config/lan-agent/scripts/pac-guard.sh" "$agent"
plutil -replace StandardOutPath -string "$HOME/.config/lan-agent/logs/pac-guard.out" "$agent"
plutil -replace StandardErrorPath -string "$HOME/.config/lan-agent/logs/pac-guard.err" "$agent"
plutil -lint "$agent"
launchctl bootstrap "gui/$(id -u)" "$agent"
```

停用时先 `launchctl bootout "gui/$(id -u)/local.lan-agent.pac-guard"`，将该 plist 移出 LaunchAgents，恢复原网络设置。仅关闭面板开关可能在 60 秒后被恢复。日志 `~/.config/lan-agent/logs/pac-guard.log`，查 RESTORED、SKIP、FAILED。PAC 被关闭与某应用启动时间接近，只说明时序相关。

## 校园网认证

认证页与 Docker 地址冲突或被守卫拦截时，参考[专用路由、端口与回退](campus-portal.md)。认证例外默认关闭。

## 订阅更新与恢复

先确认部署版本。公开版的恢复目录以 `.rollback-` 开头，生产 mint 使用 `.pending` 和 `manifest.json`。以下检查在服务端执行，日志和快照可能含私有信息。

```bash
systemctl list-timers mihomo-update.timer
systemctl show mihomo-update.service -p ActiveState -p Result -p ExecMainStatus
journalctl -u mihomo-update.service -n 50 --no-pager
ls -A /opt/mihomo-migrate/releases
```

- **公开版**　手动更新用 `systemctl start mihomo-update.service`。主订阅和配置通过静态检查后，服务启动或重启。网关模式会检查本机核心 DNS。出现 `Previous publication restored` 表示本轮更新失败，旧文件及运行状态已恢复。若出现 `Unresolved publication` 或 `Rollback incomplete`，按[部署与恢复](deployment.md#5-备份升级和恢复)核对整组文件和服务，确认恢复后再移走遗留目录。
- **生产 mint**　两份远程订阅与主配置一起校验。热重载后核对两份 provider 的加载时间和节点名单、规则目标及媒体备用节点。核心、LAN、组网三个 DNS 入口各查三个国内域名，每个入口至少两项成功，连续两轮达标才确认。该检查在服务器本机执行。若恢复未通过，保留 `.pending` 供重试。
- **生产恢复命令**　暂停定时器并确认更新服务已退出后，使用 `python3 /opt/mihomo-migrate/gen-config.py --recover` 恢复未完成事务。需要撤销一次已发布的更新时，执行 `python3 /opt/mihomo-migrate/gen-config.py --rollback "$version"`，其中 `version` 为要撤销的发布目录名。命令读取该版本的 `previous/`，恢复它发布前的六个文件。两条命令均限生产版。恢复成功并完成客户端复测后再启动定时器。

从实际接入的 LAN 客户端分别查询 `dig @192.168.31.60 example.org A` 和 `dig +tcp @192.168.31.60 example.org A`，确认都有 A 记录。再发起新连接，核对国内直连、日常、媒体和 Gemini 的实际出口。启用了校园认证例外时，按[门户验收](campus-portal.md)检查 TCP 80 和 801。订阅恢复与撤销客户端转发授权是两个独立操作。

## 故障定位与回退

| 现象 | 按顺序核对 |
|---|---|
| 全部断网 | 客户端先恢复 DHCP 和原 DNS。核对 mint 供电、无线连接、地址冲突、Meta、`mint-gateway status` |
| 显式代理可用，透明无流量 | 看客户端网关、`ip neigh`、来源是否授权、表 2022、DOCKER-USER 跳转。比较请求前后 MGW_LAN 收发计数 |
| 只有域名失败 | 分别 `dig @192.168.31.60 example.org` 与服务端 `dig @127.0.0.1 -p 1053 example.org`。前者失败查 INPUT 与 dnsmasq，后者失败查节点引导、DNS 分组和上游 |
| 个别站点异常 | 对照首条规则、实际候选、DNS 键、已有长连接与账号限制。看见服务器出口 IPv6 不能推断本机走 IPv6 |
| 视频能播放，评论或主页打不开 | 在同一客户端分别触发三项操作，按时间核对接口与 CDN 的协议、命中策略和收发字节。匿名接口可能返回 HTTP 200 和空数据，最终以登录后的实际内容为准 |
| 媒体出口地区存疑 | 对照 API、图片、视频的新连接和媒体组当前节点。独立核对 STUN 与 WebRTC。排除已知上游停网时段，再比较恢复后的节点探测时间和实际出口 |
| IP 转发被丢弃 | 先查目的网段是否被排除，再查 TUN 是否消失。守卫累计值包含正常排除流量，无法单独证明故障 |
| 更新后没生效 | 查 `journalctl -u mihomo-update -u mihomo -n 50`，比较发布时间和实际 API，必要时按部署文档恢复上一整组文件 |

实验命令 `mint-gateway test` 会临时创建网络命名空间、接口、测试链和策略路由并访问外部目标。仅在确认无命名冲突的维护窗口执行，结束检查 `mgw-lab`、`mgwlab0`、`MGW_TEST`、`mint_gateway_test`、优先级 8001 无残留。查看每项 HTTP 状态、STUN OK 和丢包增量，单看退出码不足以验收。

**回退先恢复客户端**。从全段退回单台用 `mint-gateway add 192.168.31.177`。完全撤销授权用 `mint-gateway rollback`，随后执行 `mint-gateway status`，确认专属链、跳转与守卫已移除，redirect 值已恢复。仅停止 systemd 单元不会移除规则。脚本不会关闭系统 IPv4 转发或停止其他代理服务。若曾手动改变系统转发值，按备份和 Docker 需求单独处理。

> 远程客户端通过 EasyTier 接入本网关时的参数规划、客户端配置与常见故障排查（如 Docker `nat/OUTPUT` 绕过、私人 DNS 报错、多设备互踢），请见 [EasyTier 回家透明网关](easytier-home-gateway.md)。
