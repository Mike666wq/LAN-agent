# Linux 服务端部署

示例使用 wlo1 上的 192.168.31.60/24 和 et0 上的 10.100.0.2/24。线上服务端的 stack: mips 并非通用值，公开版统一用 stack: system。服务端默认关闭 TUN，客户端模板启用 TUN。

本文以全新的 Debian 12 或 Ubuntu 24.04 主机为例。在仓库根目录使用 root 的 Bash 分段执行，升级已有安装请先看文末备份。EasyTier 和网关转发由管理员另行配置。示例提供显式 HTTP/SOCKS 代理、私网 DNS 和客户端文件下载。它仅从可信的 Clash YAML 订阅读取非空 proxies 列表，要求每个节点的 `name`、`type`、`server` 均为非空字符串，名称在同一订阅内唯一。默认选择第一项，私网及本地域名直连，其余交给 PROXY。上述为默认精简模式。可选网关模式见下文与 [策略说明](policy.md)。

## 1. 准备依赖和网络

~~~bash
set -euo pipefail
apt-get update
apt-get install -y python3 python3-yaml ca-certificates openssl curl dnsmasq-base dnsutils nftables util-linux iproute2
uname -m
ip -br addr
ss -lntup
~~~

从 [Mihomo 官方发布页](https://github.com/MetaCubeX/mihomo/releases) 选择匹配 Linux 架构、支持 lan-allowed-ips 的版本。对照可信发布摘要核验压缩包，再解压到 /root/mihomo，以下命令使用解压后的可执行文件。不要把二进制或订阅放进仓库。

~~~bash
install -m 0755 /root/mihomo /usr/local/bin/mihomo
/usr/local/bin/mihomo -v
~~~

检查地址与端口冲突，特别是通配绑定 53 的其他 DNS 服务。按实际情况同步编辑 server 下的 gen-config.py、client-dns.conf、client-dns.nft、pac-server.py 和 templates 两个文件。EasyTier 接口名示例为 et0，网络是 10.100.0.0/24。仅用 LAN 时删除第二组 DNS、上游、路由排除和防火墙条目，保留 fallback 中的 LAN-Upstream。

**首次启动前**在主机防火墙配置持久入站限制。7897 是无认证混合代理，监听所有接口，内核配置另有限制来源的白名单。仅允许 wlo1 的 192.168.31.0/24 和 et0 的 10.100.0.0/24 访问对应地址的 TCP/UDP 7897 和 53，仅允许上述 LAN 访问 TCP 8080。拒绝其他来源及公网 IPv6，保留回环和管理 SSH。不要做公网端口映射。DNS 单元附带的 nft 表只保护两处 DNS 地址，其他端口需要主机防火墙。仅在可信网络分发，HTTP 下载没有完整性保护。DNS 上游默认使用公共明文解析器，可按需替换，避免指回本机形成循环。

## 2. 安装代码和服务

~~~bash
install -d -m 0700 /etc/mihomo /etc/mihomo/providers /opt/mihomo-migrate /opt/mihomo-migrate/templates
install -d -m 0755 /opt/pac
install -m 0644 server/{gen-config.py,test-rules.py,rule-tests.json,client-dns.conf,client-dns.nft} /opt/mihomo-migrate/
install -m 0755 server/update.sh /opt/mihomo-migrate/
install -m 0644 server/templates/{proxy.pac,client-upstream.yaml} /opt/mihomo-migrate/templates/
install -m 0644 server/pac-server.py /opt/pac/
install -m 0644 server/systemd/* /etc/systemd/system/
systemctl daemon-reload
dnsmasq --test --conf-file=/opt/mihomo-migrate/client-dns.conf
nft -c -f /opt/mihomo-migrate/client-dns.nft
~~~

## 3. 首次生成和启动

只在首次执行下段。用隐藏输入粘贴自己的 HTTPS 订阅 URL，单引号需先做 URL 编码。不要开启 shell 跟踪。密钥由本机生成，保存在仅 root 可读的 EnvironmentFile，格式见 server/update.env.example。

~~~bash
set +x
umask 077
test ! -e /etc/mihomo/update.env
read -rsp 'HTTPS subscription URL: ' sub
printf '\n'
[[ $sub == https://* && $sub != *"'"* ]]
printf "SUB_URL='%s'\nCTL_SECRET='%s'\n" "$sub" "$(openssl rand -hex 32)" > /etc/mihomo/update.env
unset sub
chmod 0600 /etc/mihomo/update.env
systemctl start mihomo-update.service
python3 /opt/mihomo-migrate/test-rules.py
systemctl enable --now mihomo.service mint-client-dns.service pac-proxy.service mihomo-update.timer
systemctl is-active mihomo mint-client-dns pac-proxy mihomo-update.timer
systemctl list-timers mihomo-update.timer
~~~

更新持有 `/etc/mihomo/.subscription-update.lock`，从下载到验收全程拒绝并发。HTTPS 下载失败时尝试 `/etc/mihomo/providers/subscription.yaml`，首次无缓存会退出。下载成功但内容无效、主节点列表为空或含重复名称时，本轮发布失败。候选文件先通过 `mihomo -t`、PAC 基本标记和域名首条匹配用例。规则测试覆盖 `DOMAIN`、`DOMAIN-SUFFIX`、`DOMAIN-KEYWORD` 和 `MATCH`。

通过静态检查后，更新器保存上一组文件，逐个原子替换主订阅和内核配置，然后启动或重启 `mihomo.service`。重启会短暂中断连接，网关模式的 TUN 和 DNS 也会重新初始化。更新器要求 systemd 报告新的活动 InvocationID，使用本地控制器核对已加载的代理组及节点，网关模式另需从 `127.0.0.1:1053` 实际解析出 `example.org` 的 A 记录。通过后才替换对客户端公开的 PAC 和 YAML，并发布成功快照。启动、运行验收或文件发布失败时，更新器恢复上一组文件和原先的运行状态。两个客户端文件分别原子替换，发布期间的请求可能读取到不同批次的文件。

每日主机时间 04:17 起随机延迟最多五分钟，错过会补跑。手动刷新执行 `systemctl start mihomo-update.service`。更换提供方时先将旧缓存移至私有备份目录，以免下载失败时沿用旧订阅。

~~~bash
dig +short @127.0.0.1 -p 1053 example.org
dig +short @192.168.31.60 example.org
curl -fsS --proxy http://192.168.31.60:7897 https://example.org/ -o /dev/null
curl -fsSI http://192.168.31.60:8080/proxy.pac
curl -fsSI http://192.168.31.60:8080/client-upstream.yaml
nft list table inet mint_client_dns
~~~

从可信 LAN 客户端重复检查，另从 EasyTier 客户端验证 10.100.0.2 的 53 和 7897。检查非授权来源无法访问。系统自动代理使用上面的 proxy.pac URL，仅指向 LAN。Mihomo 客户端可在 LAN 内导入第二个 URL，离开 LAN 前保存本地副本，或通过可信渠道传输 /opt/pac/client-upstream.yaml。导入后 TUN 会接管客户端路由和 DNS，需要相应权限。两个 SOCKS5 上游按 LAN、EasyTier 顺序探测。DNS 单元重启时会删除并重建专用表，重载全局防火墙后检查该表是否还在。

## 切换为网关模式

先阅读 [策略说明](policy.md)，准备独立的管理通道并完成网关网络配置。网关模式通过 gateway_profile.configure 覆盖分组、规则、DNS 和 TUN，主节点来自相对路径 ./providers/subscription.yaml。仅当对应模块、策略和用例都已安装时才启用。升级时也需同步安装这三个文件。

~~~bash
install -m 0644 server/{gateway_profile.py,policy.json,gateway-tests.json} /opt/mihomo-migrate/
~~~

按策略所需在 `/etc/mihomo/` 放入已核验的 GeoSite、GeoIP 数据，大小写应符合内核要求，例如 `geosite.dat`、`geoip.dat`、`Country.mmdb`。可选节点池由管理员维护，分别放在 `/etc/mihomo/providers/regional.yaml` 和 `/etc/mihomo/providers/priority.yaml`，属主 root，权限 0600。缺失或显式写为 `proxies: []` 的池按现有分组策略回退到主池。空文件、无效 YAML 或非法节点会中止发布。更新器只刷新主订阅。请在更新结束后再手动替换可选池。已有精简模式安装可执行下面的命令，首次直接启用则在首次写入 `update.env` 后、启动更新前添加同一行，并将第 3 节规则测试改用下方命令。

~~~bash
grep -qxF 'LAN_PROFILE=gateway' /etc/mihomo/update.env || printf '%s\n' 'LAN_PROFILE=gateway' >> /etc/mihomo/update.env
systemctl start mihomo-update.service
python3 /opt/mihomo-migrate/test-rules.py --cases /opt/mihomo-migrate/gateway-tests.json
~~~

校验使用 `/etc/mihomo/validate-随机串/` 作为 `mihomo -t -d` 的工作目录，其中包含候选主订阅、参与分组的可选池副本和已有地理数据的链接。检查 TUN、路由和 DNS 后再接入客户端。切回精简模式时先撤销依赖 TUN 的网关转发，再从 `update.env` 删除 `LAN_PROFILE` 行并重跑更新。版本回退时确保模式、可选池与策略匹配，跨模式推荐完整备份恢复。

## 4. 可选面板

从可信发布源获取并校验静态面板构建产物，例如 [MetaCubeXD](https://github.com/MetaCubeX/metacubexd/releases)。把含 index.html 的目录准备为 /root/dashboard，避免嵌套多一层目录。

~~~bash
test -f /root/dashboard/index.html
install -d -m 0700 /etc/mihomo/ui
cp -a /root/dashboard/. /etc/mihomo/ui/
systemctl start mihomo-update.service
curl -fsS http://127.0.0.1:9090/ui/ -o /dev/null
~~~

客户端执行下面的命令，将 admin 换成有 SSH 权限的账号。使用浏览器打开 http://127.0.0.1:9090/ui/，后端填 http://127.0.0.1:9090，从服务器受保护的 update.env 安全取得 CTL_SECRET 填入面板。不要把密钥附在 URL 或截图中。控制器只绑定回环。

~~~bash
ssh -N -L 9090:127.0.0.1:9090 admin@192.168.31.60
~~~

## 5. 备份、升级和恢复

先停定时器并确认没有更新在执行。以下归档包含订阅和密钥，保存在 root 私有位置，异机备份需加密。

~~~bash
umask 077
systemctl stop mihomo-update.timer
if systemctl is-active --quiet mihomo-update.service; then exit 1; fi
backup=/root/mihomo-$(date +%Y%m%d-%H%M%S).tar.gz
tar -C / -czf "$backup" etc/mihomo opt/mihomo-migrate opt/pac usr/local/bin/mihomo \
  etc/systemd/system/{mihomo.service,mihomo-update.service,mihomo-update.timer,mint-client-dns.service,pac-proxy.service}
tar -tzf "$backup" >/dev/null
~~~

升级源码时先合并本地网络和规则改动，重做第 2 节。升级内核时先按第 1 节核验新文件，再安装。跳过首次密钥生成，执行下段并重复第 3 节连通性验证。

~~~bash
systemctl start mihomo-update.service
systemctl restart mint-client-dns pac-proxy
systemctl start mihomo-update.timer
~~~

单次发布异常时暂停定时器，确认更新已结束。生成器在 `/opt/mihomo-migrate/releases` 保留最近五个带 `complete` 标记的版本。新版快照经过运行验收，升级前留下的同名标记仅表明文件已写完。恢复前选择已验证的快照，确认密钥仍与 `update.env` 一致。

若日志报告 `Unresolved publication` 或 `Rollback incomplete`，后续更新会因发现 `.rollback-*` 目录而拒绝发布。强制终止、断电或回滚失败都可能触发此保护。目录根部保存原文件，首次发布前不存在的文件没有备份，`release/` 子目录可能存有候选快照。需先从已验证快照或完整备份恢复整组文件与服务，并重复第 3 节的连通性检查。确认恢复后，将 `.rollback-*` 目录移到 root 私有备份位置，再启动定时器。

~~~bash
systemctl stop mihomo-update.timer
if systemctl is-active --quiet mihomo-update.service; then exit 1; fi
ls -1 /opt/mihomo-migrate/releases
read -rp 'Known good release name: ' version
[[ $version =~ ^[0-9]{8}-[0-9]{6}-[0-9]{6}$ ]]
r=/opt/mihomo-migrate/releases/$version
test -f "$r/complete"
install -m 0600 "$r/config.yaml" /etc/mihomo/config.yaml
install -m 0600 "$r/subscription.yaml" /etc/mihomo/providers/subscription.yaml
install -m 0644 "$r/proxy.pac" "$r/client-upstream.yaml" /opt/pac/
systemctl restart mihomo
~~~

需要恢复代码、密钥、面板或内核时使用完整备份。以下命令保留故障目录供私下排查。若开启了新 shell，先将 backup 设为上面生成的可信归档绝对路径。

~~~bash
tar -tzf "$backup" >/dev/null
systemctl stop mihomo-update.timer mihomo-update.service mint-client-dns pac-proxy mihomo
failed=$(mktemp -d /root/mihomo-failed.XXXXXX)
mv /etc/mihomo /opt/mihomo-migrate /opt/pac "$failed/"
tar -C / -xzf "$backup"
systemctl daemon-reload
systemctl start mihomo mint-client-dns pac-proxy
~~~

恢复后重复连通性检查，修正失败原因再运行 systemctl start mihomo-update.timer。排障时在本机查看 journalctl -u mihomo-update -u mihomo -n 50，避免公开原始日志、配置、缓存、备份和 releases。

> 如需在局域网外（4G/5G 或外部 Wi-Fi）通过 EasyTier 复用本网关及无污染远程 DNS，请继续阅读 [EasyTier 回家透明网关（多机参数对照与完整部署指南）](easytier-home-gateway.md)。
