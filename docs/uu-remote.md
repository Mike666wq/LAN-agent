# 在外用 Mac 通过 UU 远程接入 mint

[下载 Clash Verge 配置](https://raw.githubusercontent.com/Mike666wq/LAN-agent/main/macos/mint-UU-mac.yaml) · [查看配置源码](../macos/mint-UU-mac.yaml) · [分流原理](policy.md)

适合网页、AI 对话、编程工具和 SSH 等 TCP 应用。家中的 Mac mini 保持在线，UU 远程通过它访问同一局域网的 mint。外面的 Mac 只保存回环地址，无需导入节点订阅、修改家中 DHCP 或在公网开放代理端口。

```mermaid
flowchart LR
    A[外部 Mac 应用] --> T[Clash Verge TUN]
    T -->|SOCKS5 TCP| P[127.0.0.1:7898]
    T -->|Fake-IP 上游 TCP| D[127.0.0.1:15353]
    P --> U[UU 远程 · 家中 Mac mini]
    D --> U
    U -->|7897| M[mint mihomo]
    U -->|53| S[dnsmasq]
    S -->|1053| M
    M --> R[按规则直连或代理]
```

## 1. 先在外部 Mac 建立两条映射

关闭外部 Mac 的 TUN，连接 UU 远程，选择家中的 Mac mini，在端口映射中添加下表两行。目标地址是家中 Mac mini 能访问的 mint LAN 地址。无需再叠加 SSH 隧道。

| 名称 | 外部 Mac 本地端口 | 目标地址 | 目标端口 |
|---|---:|---|---:|
| mint-Proxy | 7898 | 192.168.31.60 | 7897 |
| mint-DNS | 15353 | 192.168.31.60 | 53 |

仅需要 TCP。确认本地端口仅对回环可用，避免把家中代理共享给外部网络。若端口冲突，修改映射后同步调整 YAML 的 `proxies[0].port` 或 `dns.nameserver`。Clash 的 `mixed-port` 是独立的本地入口，不能占用 7898。

在外部 Mac 的终端分别测试两条通道。

```bash
lsof -nP -iTCP:7898 -iTCP:15353 -sTCP:LISTEN
dig +tcp +time=3 +tries=1 @127.0.0.1 -p 15353 example.com A
curl --noproxy '' --proxy socks5h://127.0.0.1:7898 --max-time 10 -I https://example.com/
```

DNS 应有 NOERROR 与 A 记录，curl 应收到目标站点的 HTTP 响应。`socks5h` 会将域名交给代理，因此 curl 成功不能单独证明 15353 正常。任一失败时先检查 UU 映射、Mac mini 到 mint 的连通性以及 mint 的来源限制。

## 2. 导入并开启 TUN

把下载的 YAML 作为本地配置导入外部 Mac 的 Clash Verge，选中配置，按需安装服务模式。保留原系统 DNS，无需在 macOS DNS 设置中填写端口。先停用这台外部 Mac 上可能自动恢复 PAC 的守护，家中 Mac mini 的设置保持原样。

| 项目 | 选择 |
|---|---|
| 代理模式 | 规则（Rule） |
| 虚拟网卡 | 开启，gVisor，自动路由和自动检测接口 |
| 系统代理、DNS 覆写、允许局域网连接 | 关闭 |
| PROXY | mint-UU |

`UURemote` 开头的进程优先直连，避免 UU 的承载连接再次送入 UU。其后放行回环、私网等本地目标。TUN 接管的普通 DNS 使用 Fake-IP，真实查询经 `tcp://127.0.0.1:15353`。其余公网 UDP 拒绝，剩余 TCP 送给 mint。国内 TCP 也先回家，再由 mint 决定是否直连。外地的内网域名和校园网解析可能因此不同。

## 3. 验收与退出

- 打开 [分流检测](https://ip.skk.moe/)，对照国内、海外及 AI 网站出口。再看 DNS 出口，区分国内和国际探针。面板里确认外部 Mac 应用命中 `mint-UU`，UU 自身连接命中 DIRECT。mint 通常看到家中转发设备的源 IP，还需用目标域名和时间区分其他连接。
- 试用时网页分流正常，开启 UDP 的对照配置未能打通 WebRTC UDP。只确认当前链路的结果，不能据此判断所有 UU 版本。这里保留 `udp: false` 和 `NETWORK,UDP,REJECT`。QUIC 可能回退到 TCP，实时通话、游戏和只支持 UDP 的服务可能失败。
- 开 TUN 后 UU 断开时，先关 TUN，重连 UU 并复测两条映射。检查当前版本的进程名、服务权限、实际生效的 DNS 覆写和端口。进程直连规则无法独自解决 UU 尚未联网时的 DNS 依赖。
- 正常退出时先关外部 Mac 的 TUN，再断开 UU，按需恢复原配置。此配置不提供全设备断网保护，浏览器独立加密 DNS、其他 VPN 和 IPv6 路径需另行验证。
