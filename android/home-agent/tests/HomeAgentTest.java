package top.lanagent.homeagent;

import java.io.File;
import java.nio.file.Files;
import java.util.Arrays;
import java.util.Collections;
import java.util.List;
import java.util.Map;

/**
 * Host JVM unit tests for HomeAgentStore (zero Android dependencies).
 */
public final class HomeAgentTest {
    private static int passed = 0;

    private static void check(String name, boolean cond) {
        if (!cond) throw new AssertionError("FAIL: " + name);
        passed++;
    }

    public static void main(String[] args) throws Exception {
        File tmpDir = Files.createTempDirectory("test-home-agent").toFile();
        try {
            HomeAgentStore store = new HomeAgentStore(tmpDir);
            HomeAgentStore.Config def = store.load();
            check("sanitized defaults loaded",
                    def.mode == HomeAgentStore.Mode.TRANSPARENT_VPN
                            && "my-home-mesh".equals(def.networkName)
                            && "10.100.0.14/24".equals(def.localVirtualIp)
                            && "10.100.0.2".equals(def.gatewayEtIp)
                            && "192.168.31.60".equals(def.gatewayLanIp)
                            && def.peers.contains("relay.example.com"));

            HomeAgentStore.Config custom = new HomeAgentStore.Config(
                    HomeAgentStore.Mode.LOCAL_PROXY,
                    "custom-net", "tcp://r.example.org:11010,udp://r.example.org:11010",
                    "10.100.0.25/24", "my-phone",
                    "192.168.31.60", "10.100.0.2",
                    7898, 8081, 10809);
            store.save(custom);
            HomeAgentStore.Config loaded = store.load();
            check("config TSV round-trip",
                    loaded.mode == HomeAgentStore.Mode.LOCAL_PROXY
                            && "custom-net".equals(loaded.networkName)
                            && "10.100.0.25/24".equals(loaded.localVirtualIp)
                            && "my-phone".equals(loaded.hostname)
                            && loaded.mihomoPort == 7898 && loaded.pacPort == 8081 && loaded.localSocksPort == 10809);

            String rawTsv = new String(Files.readAllBytes(new File(tmpDir, HomeAgentStore.FILE_NAME).toPath()), "UTF-8");
            check("TSV never contains network_secret", !rawTsv.contains("secret="));

            check("unknown mode falls back to TRANSPARENT_VPN",
                    HomeAgentStore.Mode.fromName("LEGACY") == HomeAgentStore.Mode.TRANSPARENT_VPN);

            List<String> notun = HomeAgentStore.buildNotunArgs(
                    "/lib/libeasytier.so", def, "topSecret123", HomeAgentStore.DEFAULT_RPC_BIND,
                    Arrays.asList("tcp://192.0.2.10:11010"), Arrays.asList("198.51.100.1:3478"));
            check("buildNotunArgs contains --no-tun, --bind-device false, wildcard forwards, rpc whitelist, stun",
                    notun.contains("--no-tun")
                            && notun.contains("--bind-device")
                            && notun.contains("false")
                            && notun.contains("--stun-servers")
                            && notun.contains("198.51.100.1:3478")
                            && notun.contains("tcp://0.0.0.0:7897/10.100.0.2:7897")
                            && notun.contains("tcp://0.0.0.0:8080/10.100.0.2:8080")
                            && notun.contains("--rpc-portal-whitelist")
                            && notun.contains("127.0.0.1,::1")
                            && notun.contains("topSecret123"));

            check("replaceUriHost keeps scheme and port",
                    "tcp://192.0.2.10:11010".equals(
                            HomeAgentStore.replaceUriHost("tcp://relay.example.com:11010", "192.0.2.10")));

            Map<String, String> dnsMap = Collections.singletonMap("relay.example.com", "192.0.2.10");
            List<String> homePeers = HomeAgentStore.buildEffectivePeers(def, true, dnsMap);
            check("HOME_LAN effective peers prioritize Mint LAN direct",
                    homePeers.size() == 4
                            && "tcp://192.168.31.60:11010".equals(homePeers.get(0))
                            && "udp://192.168.31.60:11010".equals(homePeers.get(1))
                            && homePeers.contains("tcp://192.0.2.10:11010"));

            List<String> awayPeers = HomeAgentStore.buildEffectivePeers(def, false, dnsMap);
            check("AWAY effective peers exclude LAN IP",
                    awayPeers.size() == 2
                            && awayPeers.contains("tcp://192.0.2.10:11010")
                            && awayPeers.contains("udp://192.0.2.10:11010"));

            String yaml = HomeAgentStore.buildHevTunnelConfig(1360, 7897);
            check("buildHevTunnelConfig emits mtu, socks5, mapdns",
                    yaml.contains("mtu: 1360")
                            && yaml.contains("port: 7897")
                            && yaml.contains("address: '127.0.0.1'")
                            && yaml.contains("mapdns:")
                            && yaml.contains("198.19.0.1")
                            && yaml.contains("198.19.64.0"));

            check("redactSecrets --network-secret",
                    !HomeAgentStore.redactSecrets("cmd --network-secret myPass99 --ipv4 10.100.0.14").contains("myPass99"));
            check("redactSecrets network_secret=",
                    !HomeAgentStore.redactSecrets("network_secret = \"abcDEF123\"").contains("abcDEF123"));
            check("redactSecrets Rust network_secret: Some()",
                    !HomeAgentStore.redactSecrets("network_secret: Some(\"xyz999\")").contains("xyz999"));

            String peerTbl = "| ipv4 | hostname | cost | lat(ms) | loss | rx | tx | tunnel | NAT | version |\n"
                    + "|---|---|---|---|---|---|---|---|---|---|\n"
                    + "| 10.100.0.14/24 | home-agent | Local | - | - | - | - | - | Symmetric | 2.6.4 |\n"
                    + "| 10.100.0.2/24 | mint | p2p | 8.40 | 0.0% | 5.0 kB | 4.0 kB | udp,tcp | Symmetric | 2.6.4 |\n";
            List<HomeAgentStore.MeshPeer> peers = HomeAgentStore.parseEasyTierPeerTable(peerTbl);
            check("parseEasyTierPeerTable parses 2 rows",
                    peers.size() == 2 && peers.get(0).isLocal() && peers.get(1).isP2p()
                            && "mint".equals(peers.get(1).hostname) && "8.40".equals(peers.get(1).latencyMs));

            String nodeTbl = "| Virtual IP | 10.100.0.2/24 |\n"
                    + "|---|---|\n"
                    + "| Hostname | mint |\n"
                    + "| Proxy CIDRs | 192.168.31.0/24 |\n"
                    + "| UDP Stun Type | Symmetric |\n";
            HomeAgentStore.MeshNode node = HomeAgentStore.parseEasyTierNodeTable(nodeTbl);
            check("parseEasyTierNodeTable",
                    node != null && "192.168.31.0/24".equals(node.proxyCidrs) && "mint".equals(node.hostname));

            check("isSameIpv4Slash24 matches same /24 with or without CIDR",
                    HomeAgentStore.isSameIpv4Slash24("10.100.0.14/24", "10.100.0.2")
                            && HomeAgentStore.isSameIpv4Slash24("10.100.0.14", "10.100.0.20/24")
                            && !HomeAgentStore.isSameIpv4Slash24("10.200.0.20/24", "10.100.0.2")
                            && !HomeAgentStore.isSameIpv4Slash24("invalid", "10.100.0.2")
                            && !HomeAgentStore.isSameIpv4Slash24("10.100.0.999", "10.100.0.2"));

            List<String> midArgs = HomeAgentStore.buildNotunArgs(
                    "/lib/libeasytier.so", def, "topSecret123", HomeAgentStore.DEFAULT_RPC_BIND,
                    Arrays.asList("tcp://192.0.2.10:11010"), Arrays.asList("198.51.100.1:3478"), "device-uuid-5678");
            int midIdx = midArgs.indexOf("--machine-id");
            check("7-arg buildNotunArgs emits --machine-id",
                    midIdx >= 0 && midIdx + 1 < midArgs.size() && "device-uuid-5678".equals(midArgs.get(midIdx + 1)));

            System.out.println("PASS: HomeAgentTest (" + passed + " checks)");
        } finally {
            deleteRec(tmpDir);
        }
    }

    private static void deleteRec(File f) {
        if (f == null || !f.exists()) return;
        File[] ch = f.listFiles();
        if (ch != null) for (File c : ch) deleteRec(c);
        //noinspection ResultOfMethodCallIgnored
        f.delete();
    }
}
