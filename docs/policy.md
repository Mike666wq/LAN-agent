# 策略组、规则合并和 DNS 的对应关系

[返回架构](architecture.md) · [公开规则](../server/policy.json) · [策略生成逻辑](../server/gateway_profile.py) · [回归样本](../server/gateway-tests.json)

## 同一设计的两个版本

生产数据取自 2026 年 12 月 30 日更新后的网关配置，探测行为于次日复核。公开列对应仓库的 `LAN_PROFILE=gateway`，使用示例节点池。下文分别说明两者的选路和更新行为。

| 对比项 | mint 生产快照 | 公开 `LAN_PROFILE=gateway` |
|---|---|---|
| 输入 | 本机自定义规则、私有例外、清洗后的订阅规则 | 取自自定义规则的公开部分，补 localhost、lan 和末尾兜底。订阅只提供节点 |
| 规模 | 1,020 条流量规则、977 条 DNS 策略 | 533 条流量规则、539 条 DNS 策略 |
| 分组 | 25 组，三份 File provider 及节点名称过滤 | 20 组，单源可启动，另两份文件可选，不预设供应商命名 |
| 入口 | 控制器与 PAC 使用通配监听 | 控制器仅回环，PAC 绑定 LAN 地址，混合端口设置来源白名单 |
| 栈 | 服务端 Mips，桌面客户端 gVisor | 两端均用 system。实际内核兼容性须单测 |
| 发布 | 生产生成器、manifest、私有检查和回退信息 | 便携生成器、complete 标记、五版缓存。不要混用回退命令 |

精简模式没有服务端 TUN，只有一个 PROXY 选择器，适合先检查显式代理。仅安装 `mint-gateway` 无法将精简模式变成透明网关。

## 从第一条规则读起

生产按本地、精确例外、媒体、镜像、AI、国内直连、国内站点、工作服务、订阅依次合并。处理订阅中的目标组映射、宽关键词、重复与 IP 规则，再做首条优先的去重和遮蔽检查。`GEOIP,CN,DIRECT` 位于显式规则后，最后 `MATCH,日常上网`。显式域名比 IP 所在国家更早给出决定。

- `grok.x.com` 先到 AI-Global。生产配置将 X 的接口、图片、视频和短链域名交给媒体流。判断实际出口时，分别核对 `api.x.com`、`pbs.twimg.com`、`video.twimg.com` 的连接链。单独一条无域名的 UDP 3478 记录无法归属到某个应用。
- 国内应用的接口、静态资源和媒体 CDN 可能属于不同域名。生产配置分别指定直连和国内 DNS，覆盖评论及主页接口、图片、静态资源和视频分发。海外服务的独立后缀仍交给对应策略组。
- `safebrowsing.googleapis.com` 精确直连，`cloudcode-pa.googleapis.com` 归 Antigravity，宽泛的 `googleapis.com` 才走 AI-Gemini。
- `services.googleapis.cn` 明确交给日常上网。不能根据末尾 `.cn` 判断所有请求。
- IP 规则的 `no-resolve` 避免为匹配该条主动查 DNS。公开域名测试器只模拟 DOMAIN、DOMAIN-SUFFIX、DOMAIN-KEYWORD、MATCH。它跳过 GeoSite、GeoIP 和 CIDR。例如未明确列出的国内站点，测试器可能返回兜底，运行时却按中国 IP 直连。

## 公开网关的 Gemini 会话分流

所有接入来源按目标域名分流。`gemini.google.com` 及其子域、精确主机 `robinfrontend-pa.googleapis.com` 和 `signaler-pa.clients6.google.com` 的流量与 DoH 都走 `Gemini-Session`。该组优先 `AI-Gemini-AWS`，故障时依次回退到 `AI-Google-Seoul`、`AI-Gemini-JP`。单订阅时 AWS 组复用主订阅，无法保证独立出口。Gemini API 仍走 `AI-Gemini`，Antigravity 顺序不变。

## WebRTC 与 STUN

网关保留内网例外，随后按 UDP 3478、19302 或已识别的 STUN 主机名匹配，并排除解析为中国大陆 IP 的目标，避免国内 RTC/STUN 被带往海外节点。第二条同条件 REJECT 在内核跳过不支持 UDP 的代理时阻止继续匹配直连。普通 UDP 443 不按端口拦截。自定义端口、裸 IP 或无法识别的域名可能不匹配，IPv6 不在本次范围内。

公开模板优先 regional，其次 priority，缺少 regional 时使用 primary。请为这些池选择支持 UDP 且通过实际 STUN 验证的节点。HTTPS 健康检查只能验证基础连通性。可分别用国内 STUN、Google 19302 和 Nextcloud 443 核对浏览器返回的公网候选与内核匹配记录。无响应不能用来证明隐私保护生效。

## 生产快照的 25 组分别负责什么

| 分组 | 生产选路 |
|---|---|
| 手动选择、自动选择 | 手动组可指定主订阅候选，自动组按延迟选点。只影响引用这些组的连接 |
| 日常上网及其主池 | GitHub、日常访问和一般系统镜像走主订阅的日本 BGP 或新加坡节点，首尔备用 |
| 媒体流 | 按订阅顺序优先使用媒体订阅的香港、日本合格节点，再尝试主订阅的港日节点。媒体订阅耗尽时，主订阅承担流量 |
| 首尔拉取、镜像拉取-兜底、镜像拉取 | Docker 等容器镜像优先走主订阅的日本 BGP 或新加坡专线。虽然主池名称带“兜底”，实际顺序是该池在前、首尔在后 |
| AI-Gemini-JP、AI-Google-Seoul | 日本池按订阅顺序使用 BGP 01、04、05，首尔池使用自建节点 |
| Gemini-Session、AI-Gemini、Antigravity | 三组均按日本池 → 首尔池回退。会话组覆盖桌面端、浏览器和移动端的同一组目标域名，流量与 DoH 共用策略 |
| WebRTC | 海外 STUN 使用已验证 UDP 的首尔节点。网站可能同时看到日本 HTTPS 出口和首尔 STUN 出口 |
| AI-Claude | 美国节点池内测速切换 |
| AI-GPT、AI-Global、AI-Coding、AI-Media、AI-Research 及各自的主池 | 五个入口各有一个主订阅测速子组，首尔备用。GPT 和通用 AI 使用日本 BGP，编程、生成媒体和研究按用途选择日本或新加坡线路 |

生产配置中，日常和镜像组的 `interval` 为 180 秒，媒体和 Gemini 会话及其两个底层池为 60 秒，Gemini API、Antigravity 和其他 AI 入口为 300 秒。`fallback` 按顺序选择健康候选，`url-test` 按探测延迟选择，测速容差为 50 毫秒。

**节点的实际探测间隔要看历史记录。** 生产环境的 File provider 设为 300 秒。使用 Mihomo 1.19.33 复测时，媒体组通过 `use` 引入的节点按 provider 的周期刷新。即使组内写了 60 秒，也可能相隔 5 分钟才有两次常规探测。失败触发的复查、手动组测速会增加记录。一次探测成功只证明目标可达，登录、地区限制和长连接恢复需单独验证。

公开版 `primary` 指向 `subscription.yaml`，`regional` 供日常、媒体、镜像兜底及 AWS 组，`priority` 供首尔相关组。公开版镜像组优先 `首尔拉取`，再尝试 `镜像拉取-兜底`。可选池文件缺失或显式设置为 `proxies: []` 时，对应组复用 primary。三个名称都可能指向相同的出口，组名不保证地理位置。需要地区隔离时，在 `gateway_profile.py` 的 `group()` 内按组名配置 filter 或单独指定 provider，确认匹配非空且不含套餐提示节点。公开版会话组每 300 秒探测 Connector 根路径，接受 404 或 200。其余组沿用 204 探测。

可选的空闲恢复检查需要 Linux、systemd 和支持 HTTP/2 的 python3-pycurl。将 `server/gemini-session-check.py` 安装至 `/usr/local/libexec/`，将 `server/systemd/gemini-session-check.{service,timer}` 安装至 `/etc/systemd/system/`。运行 `systemctl daemon-reload` 和 `systemctl start gemini-session-check.service`，首次检查约需五分钟。通过后运行 `systemctl enable --now gemini-session-check.timer`。

检查每小时通过本机 7897 端口连接一次，空闲 282 秒后再请求并记录是否重新建连。`journalctl -u gemini-session-check.service` 中的 `fresh=True` 表示新建了连接。失败只记入日志，不切换节点。HTTP/2 探测无法验证已登录的 gRPC 工具调用。停用时执行 `systemctl disable --now gemini-session-check.timer`。

## DNS 与流量如何配合

`dnsmasq` 使用 no-resolv、no-hosts、cache-size=0，只将查询转交 `127.0.0.1:1053`。这避免再经过系统上游。INPUT 守卫核对目的地址、来源段、网卡及 TCP/UDP 53，允许回环。内网设备至网关之间仍为普通 DNS。

生成器按流量规则遍历。DOMAIN 变为精确键，DOMAIN-SUFFIX 转为 `+.` 后缀键。同键先出现的保留。关键词、IP、REJECT 无法简单转成同义解析策略。生产还补充少量服务特例、本地域名及 `geosite:cn`。DNS 引擎对不同范围的键有自己的匹配逻辑，流量条数不会等于解析条数。

| 生产 DNS 去向 | 键数 | 解析链 |
|---|---:|---|
| 日常上网 | 337 | Google / Cloudflare DoH 通过该组，未分类域名也默认走此组 |
| 国内 | 240 | doh.pub、dns.alidns.com，包含 geosite:cn 这一键 |
| AI-Gemini、AI-Global、AI-Coding | 87、59、57 | 分别指定出口组 |
| AI-Media、媒体流、AI-Research | 43、45、27 | 分别指定出口组 |
| 镜像拉取、AI-Claude、AI-GPT、Antigravity | 19、15、12、8 | 分别指定出口组 |
| WebRTC | 15 | 已知 STUN 域名使用同组 DoH |
| Gemini-Session | 4 | 会话域名及 Gemini 精确键使用同组 DoH |
| 本地解析 | 9 | 主路由 `.1` 处理管理入口、主机名、内网后缀和反查等 |

生产配置把路由器管理域名的根域与 `www` 精确交给主路由。以 `router.example` 为例，`+.router.example` 也会匹配根域，可能覆盖本地解析。若子域需要国内 DoH，可用 `*.router.example` 并为管理入口和 STUN 单独配置精确键。上线前分别实查根域、`www` 和独立子域的 TCP 与 UDP 应答。

两版均关闭 `respect-rules`，海外上游地址通过 `#组名` 明确出站。生产的默认引导和代理节点域名解析使用 `223.5.5.5`、`1.12.12.12` 的 HTTPS DoH，节点解析明确指定 `#DIRECT`。公开网关模板的这两项使用 `223.5.5.5`、`119.29.29.29`、`114.114.114.114` 的普通 DNS。引导上游仍能看到它处理的查询。评估隐私时还要考虑 LAN 明文和应用自行使用的 DoH。

诊断时用不同的随机探针分开看国内和国际结果。一次样本中，国内 Alibaba 探针出现广州移动，国际检测项为境外解析器。这个结果符合预期，无法推出所有查询永远不会走其他上游，也无法据此解释搜索账号定位。此前从四条接入路径各测 8 次，国际探针中观察到国内递归出口的次数从 16/32 降至 0/32。此为特定配置和时间下的历史数据。

## 改一条规则时

在 `policy.json` 的宽泛规则之前放入新例外，同时给 `gateway-tests.json` 增加目标域、父域、相似但不应命中的域。执行 `python3 -B tests/check.py`，检查 DNS 对应键、组名和候选。部署后发起新连接观察实际命中，已有长连接可能继续使用原出口。改公开版规则不会自动改变运行中的 mint。
