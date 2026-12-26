# Home Agent (Android ARM64)

独立、精简、免 Root 的 EasyTier 回家透明网关客户端，专为 **LAN-agent** 设计，解决官方 EasyTier Android App 在 5G/外部 Wi-Fi 下的 DNS 污染与「私人 DNS」绕过 VPN 探测失败问题。完整服务端部署与故障排查请见 [EasyTier 回家透明网关](../../docs/easytier-home-gateway.md)。

## 架构与数据流

```text
Android App / 系统 DNS
  └── VpnService tun0 (198.19.0.2/30, MTU 1360, 排除本 App 防回环)
        └── libhev-socks5-tunnel.so (mapdns 198.19.0.1:53 / 198.19.64.0/18)
              └── 127.0.0.1:7897 (EasyTier port-forward)
                    └── libeasytier.so (v2.6.4 --no-tun --bind-device false --machine-id <UUID>)
                          └── 家中 Mint EasyTier (10.100.0.2) -> Mihomo :7897（规则分流 + 远程无污染解析）
```

## 核心特性

- **整机透明 VPN（默认）**：基于 Android 官方 `VpnService` + `hev-socks5-tunnel`（内置 `mapdns`）+ EasyTier 2.6.4 `--no-tun`，将整机流量与域名查询原样送回家中 Mint Mihomo 进行分流与远程解析。
- **仅本地代理模式**：不占系统 VPN 槽位，仅在本地开放 HTTP/SOCKS5 (`:7897`)、PAC (`:8080`) 与 EasyTier SOCKS5 (`:10808`)。
- **Android 运行时兼容**：
  - 启动前通过 Android `InetAddress` 预解析中转域名与 STUN IPv4（`stun.miwifi.com` / `stun.hitv.com`），避免缺少 `/etc/resolv.conf` 导致静态 musl 二进制解析超时。
  - 传入 `--bind-device false`、`0.0.0.0` 监听地址与 `--rpc-portal-whitelist 127.0.0.1,::1`，兼容旧内核（如 Linux 4.4）。
  - 每设备持久化唯一 `--machine-id <UUID>`，防止多台 Android 设备同时在线时身份抖动。
  - 同网段时探测 Mint Mihomo `:7897` 识别在家状态并自动优先直连 `gatewayLanIp:11010`，避免频繁触碰服务端 `:11010` 监听日志。
- **安全与易用**：
  - `network_secret` 通过 `AndroidKeyStore` AES-256-GCM 硬件加密保存，不写入明文 `home_agent.tsv`，日志自动脱敏。
  - 配置弹窗校验本机虚拟 IP 与 Mint EasyTier IP 是否在同一 `/24` 网段；运行中保存配置会自动重启回家网关。
  - 界面版本号动态读取 `PackageManager` `versionName`；APK 默认值均为占位符（`my-home-mesh` / `relay.example.com` / `10.100.0.14/24`）。

## 目录结构

| 路径 | 职责 |
|---|---|
| `src/top/lanagent/homeagent/MainActivity.java` | 单页暗色控制台、实时节点延迟卡片、配置弹窗与日志查看 |
| `src/top/lanagent/homeagent/HomeAgentManager.java` | EasyTier 进程管理、KeyStore 加解密、UUID 持久化、在家探测与自动重启 |
| `src/top/lanagent/homeagent/HomeAgentStore.java` | 纯 Java 配置读写、CLI 参数构造、`/24` 校验、表解析与密钥脱敏（零 Android 依赖） |
| `src/top/lanagent/homeagent/HomeAgentVpnService.java` | Android `VpnService` 生命周期与 `tun0` / `mapdns` 启动 |
| `src/hev/sockstun/TProxyService.java` | `libhev-socks5-tunnel.so` JNI 封装 |
| `tests/HomeAgentTest.java` | 纯 Java 宿主单元测试（16 项断言） |
| `build.sh` | 一键测试、下载官方 `.so`、编译、D8、对齐与签名脚本 |

## 构建、签名与安装

依赖：JDK 17、Android SDK (`platforms/android-34`、`build-tools/34.0.0`)。

```bash
cd android/home-agent
chmod +x build.sh

# 1. 运行纯 Java 单元测试
./build.sh --test

# 2. 构建 v2/v3 签名 ARM64 APK（自动下载官方 EasyTier v2.6.4 与 sockstun v9.0 原生库）
./build.sh
```

常用环境变量：
- `BUNDLE_LIB_DIR=/path/to/libs`：复用本地已缓存的 `libeasytier.so`、`libeasytiercli.so`、`libhev-socks5-tunnel.so`。
- `VERSION_CODE=3 VERSION_NAME=1.0.2`：覆盖构建版本号。
- `HOME_AGENT_KEYSTORE` / `HOME_AGENT_KEYSTORE_PASS` / `HOME_AGENT_KEY_ALIAS` / `HOME_AGENT_KEY_PASS`：使用自定义签名证书（未设置时默认使用 `~/.android/debug.keystore`）。

通过 ADB 安装或无损覆盖升级（保留 KeyStore 密钥与配置）：

```bash
adb install -r build/home-agent-v1.0.2-arm64.apk
# 如需排查启动或 VPN 异常，查看 App 内「日志」或运行：
adb logcat -d | grep -iE "homeagent|easytier|TProxy|VpnService" | tail -n 40
```

## 更新记录

- **`v1.0.2`（`versionCode 3`）**：启用定制 **归家光环隧道** 自适应应用图标（`mipmap-anydpi-v26` + `mdpi..xxxhdpi` 全密度 `ic_launcher` / `ic_launcher_round` / `ic_launcher_foreground`，底色 `#0B182A`），`build.sh` 接入 `aapt2 compile` 资源编译链路。
- **`v1.0.1`（`versionCode 2`）**：持久化每设备 `--machine-id <UUID>`；增加 `/24` 网段一致性警告；运行中保存配置自动重启；在家探测端口改为 Mihomo `:7897`；动态读取 `versionName`。
- **`v1.0.0`（`versionCode 1`）**：首个独立发布版，实现免 Root `VpnService` + `mapdns` + EasyTier 2.6.4 整机透明回家网关与 `AndroidKeyStore` 密钥加密。

## 上游组件许可

- [EasyTier](https://github.com/EasyTier/EasyTier) (`easytier-core` / `easytier-cli` v2.6.4)：Apache-2.0
- [hev-socks5-tunnel](https://github.com/heiher/hev-socks5-tunnel) / [sockstun](https://github.com/heiher/sockstun) v9.0：MIT
