# 校园网认证页与 Docker 网桥冲突

[网关运维](operations.md) · [网关脚本](../gateway/mint-gateway)

适用于客户端默认网关为 `192.168.31.60`、主路由为 `192.168.31.1`、物理接口为 `wlo1` 的单臂 IPv4 网关。本站点的认证页为 `http://172.19.0.1/`，页面声明 TCP 80 用于状态查询，801 用于登录和注销。此功能只允许访问指定页面和服务，仍需按校园网要求手动认证。

## 为什么会拒绝连接

Linux 的 local 表优先于 mihomo 策略路由。Docker 即使没有运行中的容器，网桥仍可持有 172.19.0.1。客户端流量会被送给 mint 本机，加 DIRECT 规则无法纠正本机地址冲突。移除冲突后，还需处理非 Meta 出口的故障阻断。直接访问数字 IP 不依赖域名解析。

```bash
ip -4 route get 172.19.0.1 from 192.168.31.177 iif wlo1
ip -4 address show
ip -4 route show table local exact 172.19.0.1/32
docker network ls
```

若返回 `local ... dev lo`，先核对网桥、容器和 Compose 依赖。只在管理员确认后迁移或移除冲突网络。脚本不删除 Docker 对象。新建网络时避免复用 `172.19.0.0/16`，主机路由无法覆盖未来的 local 地址。若站点不同，先修改脚本的 PORTAL、PORTS、ROUTE、接口与回程地址，并核实实际登录页依赖。

## 按需开启

默认关闭。已有部署先备份原脚本及授权状态，将本仓库的 `gateway/mint-gateway` 安装至 `/opt/mint-gateway/mint-gateway`，权限 0755 或 0700。以下操作在已授权客户端的 mint 上以 root 执行。

```bash
touch /opt/mint-gateway/campus-portal
systemctl reload mint-gateway
ip -4 route show exact 172.19.0.1/32
iptables -nvL MGW_LAN
nft list table ip mint_gateway
```

脚本创建经 `.1` 的 `/32` 路由，metric 31901。只有授权源从 wlo1 进入、经同一网卡发往该地址的 TCP 80 和 801 才能经过认证例外。nftables 在 postrouting 仅对此路径做 masquerade，主路由将回复送回 mint，连接跟踪将回复还原给客户端。其他流量保留既有守卫、Docker DNAT 逻辑及 FORWARD 默认策略。该功能不额外开放公网监听端口。

## 验收和恢复

在网关为 `.60` 的 LAN 客户端执行。使用实际客户端测试，mint 本机请求不走 FORWARD。

```bash
curl --noproxy '*' -m 5 -sS -o /dev/null -w '%{http_code}\n' http://172.19.0.1/
nc -vz -w 3 172.19.0.1 801
```

关注 MGW_LAN 的双向计数和 portal_snat 新连接计数。已认证时可能显示注销页，请勿点击注销。掉线时可在浏览器手动输入含 `http://` 的完整地址。若额外跳转其他主机或端口，核实后再扩展。切勿公开带登录参数的 URL 或日志。HTTP 无加密，请在受信网络核对学校提供的地址。

仅停用此例外时将 `/opt/mint-gateway/campus-portal` 改名为 `campus-portal.disabled` 后执行 `systemctl reload mint-gateway`，核对专用路由和 NAT 链已撤销。`mint-gateway rollback` 会同时撤销全部客户端授权，保留开关文件，重新授权前按需关闭。恢复旧脚本前先用新版撤销例外。重启、网卡重连或新建 Docker 网络后复核路由，必要时重载网关服务。
