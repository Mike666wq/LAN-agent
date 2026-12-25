# Home Agent (Android ARM64)

独立、精简、免 Root 的 EasyTier 回家透明网关客户端，专为 **LAN-agent** 设计，解决官方 EasyTier Android App 在 5G/外部 Wi-Fi 下的 DNS 污染与「私人 DNS」绕过 VPN 探测失败问题。

## 核心特性

- **整机透明 VPN（默认）**：基于 Android 官方 `VpnService` + `hev-socks5-tunnel`（内置 `mapdns`）+ EasyTier 2.6.4 `--no-tun`，将整机流量与域名查询原样送回家中 Mint Mihomo 进行分流与远程无污染解析。
- **仅本地代理模式**：不占系统 VPN 槽位，仅在本地开放 HTTP/SOCKS5 (`:7897`)、PAC (`:8080`) 与 EasyTier SOCKS5 (`:10808`)。
- **Android 运行时兼容**：
  - 启动前通过 Android `InetAddress` 预解析中转域名与 STUN IPv4（避免缺少 `/etc/resolv.conf` 导致静态 musl 二进制解析超时）。
  - 禁用 `SO_BINDTODEVICE("lo")` 并配置 `--rpc-portal-whitelist 127.0.0.1,::1`，兼容旧内核（如 Linux 4.4）。
  - 在家局域网自动优先直连 `gatewayLanIp:11010`。
- **安全与隐私**：`network_secret` 通过 `AndroidKeyStore` AES-256-GCM 硬件加密保存，不写入明文 TSV，日志自动脱敏。APK 默认值均为占位符（`my-home-mesh` / `relay.example.com` / `10.100.0.14/24`）。

## 构建与测试

依赖：JDK 17、Android SDK (`platforms/android-34`、`build-tools/34.0.0`)。

```bash
cd android/home-agent
chmod +x build.sh

# 运行纯 Java 单元测试
./build.sh --test

# 构建 v3 签名 ARM64 APK（自动下载官方 EasyTier v2.6.4 与 sockstun v9.0 原生库）
./build.sh
```

若本地已缓存官方 ARM64 `.so`（`libeasytier.so`、`libeasytiercli.so`、`libhev-socks5-tunnel.so`），可通过 `BUNDLE_LIB_DIR=/path/to/libs ./build.sh` 复用。

## 上游组件许可

- [EasyTier](https://github.com/EasyTier/EasyTier) (`easytier-core` / `easytier-cli` v2.6.4)：Apache-2.0
- [hev-socks5-tunnel](https://github.com/heiher/hev-socks5-tunnel) / [sockstun](https://github.com/heiher/sockstun) v9.0：MIT
