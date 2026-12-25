package top.lanagent.homeagent;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.graphics.Color;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.text.InputType;
import android.text.TextUtils;
import android.view.Gravity;
import android.view.View;
import android.widget.Button;
import android.widget.EditText;
import android.widget.HorizontalScrollView;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import android.widget.Toast;
import java.util.List;
import java.util.Locale;

/**
 * Standalone Home Agent Android App (ARM64).
 * Dark-first single-screen console for rootless full-device transparent home gateway
 * via EasyTier 2.6.4 + hev-socks5-tunnel (mapdns) -> Mint Mihomo.
 */
public final class MainActivity extends Activity {
    static final int REQ_VPN_PERMISSION = 201;

    private static final int BG = 0xFF0E1117;
    private static final int CARD = 0xFF161B22;
    private static final int TILE = 0xFF10151C;
    private static final int EDGE = 0xFF2B323C;
    private static final int FG = 0xFFE6EDF3;
    private static final int MUTED = 0xFF8B949E;
    private static final int ACCENT = 0xFF3B82F6;
    private static final int SUCCESS = 0xFF2EA043;
    private static final int WARN = 0xFFD29922;
    private static final int ERROR = 0xFFF85149;

    private final Handler ui = new Handler(Looper.getMainLooper());
    private LinearLayout contentRoot;
    private final Runnable stateListener = () -> ui.post(this::render);

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        HomeAgentManager.shared().init(this);
        getWindow().setStatusBarColor(BG);
        getWindow().setNavigationBarColor(BG);

        ScrollView scroll = new ScrollView(this);
        scroll.setBackgroundColor(BG);
        contentRoot = new LinearLayout(this);
        contentRoot.setOrientation(LinearLayout.VERTICAL);
        contentRoot.setPadding(dp(16), dp(20), dp(16), dp(28));
        scroll.addView(contentRoot);
        setContentView(scroll);

        HomeAgentManager.shared().addListener(stateListener);
        render();
    }

    @Override
    protected void onDestroy() {
        HomeAgentManager.shared().removeListener(stateListener);
        super.onDestroy();
    }

    @Override
    protected void onActivityResult(int req, int res, Intent data) {
        super.onActivityResult(req, res, data);
        if (req == REQ_VPN_PERMISSION) {
            if (res == RESULT_OK) HomeAgentManager.shared().onVpnPermissionGranted();
            else HomeAgentManager.shared().onVpnPermissionDenied();
        }
    }

    private void render() {
        HomeAgentManager mgr = HomeAgentManager.shared();
        HomeAgentStore.Config cfg = mgr.config();
        boolean running = mgr.isRunning();
        boolean starting = mgr.isStarting();
        HomeAgentManager.Presence pres = mgr.presence();

        contentRoot.removeAllViews();

        // Top app header
        LinearLayout header = new LinearLayout(this);
        header.setOrientation(LinearLayout.HORIZONTAL);
        header.setGravity(Gravity.CENTER_VERTICAL);
        LinearLayout titleCol = new LinearLayout(this);
        titleCol.setOrientation(LinearLayout.VERTICAL);
        LinearLayout brandRow = new LinearLayout(this);
        brandRow.setOrientation(LinearLayout.HORIZONTAL);
        brandRow.setGravity(Gravity.CENTER_VERTICAL);
        brandRow.addView(text("Home Agent", 22, FG, true), endGap(8));
        brandRow.addView(badge("v" + appVersionName(), ACCENT, withAlpha(ACCENT, 38)));
        titleCol.addView(brandRow);
        titleCol.addView(text("EasyTier 回家透明网关 · 零 DNS 污染", 12, MUTED, false), topGap(2));
        header.addView(titleCol, new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f));

        int pCol = pres == HomeAgentManager.Presence.HOME_LAN ? SUCCESS
                : (pres == HomeAgentManager.Presence.AWAY ? ACCENT : MUTED);
        header.addView(badge(pres.label, pCol, withAlpha(pCol, 34)));
        contentRoot.addView(header);

        // Main status card
        LinearLayout card = panel();
        LinearLayout cardHead = new LinearLayout(this);
        cardHead.setOrientation(LinearLayout.HORIZONTAL);
        cardHead.setGravity(Gravity.CENTER_VERTICAL);
        LinearLayout cTitle = new LinearLayout(this);
        cTitle.setOrientation(LinearLayout.VERTICAL);
        cTitle.addView(text("网关状态", 16, FG, true));
        cTitle.addView(text(cfg.gatewayLanIp + " / " + cfg.gatewayEtIp, 11, MUTED, false));
        cardHead.addView(cTitle, new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f));
        int sCol = running ? SUCCESS : (starting ? WARN : MUTED);
        String sLbl = running ? "运行中" : (starting ? "启动中…" : "已停止");
        cardHead.addView(badge(sLbl, sCol, withAlpha(sCol, 38)));
        card.addView(cardHead);

        String modeHint = cfg.mode == HomeAgentStore.Mode.TRANSPARENT_VPN
                ? "接管整机 App 与 DNS" : "不占 VPN 槽位";
        String tunnelVal;
        int tunnelCol;
        if (running && cfg.mode == HomeAgentStore.Mode.TRANSPARENT_VPN && mgr.isVpnActive()) {
            long[] st = mgr.vpnStats();
            tunnelVal = (st != null && st.length >= 4)
                    ? ("↑" + formatBytes(st[1]) + " / ↓" + formatBytes(st[3]))
                    : "tun0 已接管";
            tunnelCol = SUCCESS;
        } else if (running) {
            tunnelVal = ":" + cfg.mihomoPort + " / :" + cfg.localSocksPort;
            tunnelCol = SUCCESS;
        } else {
            tunnelVal = "待启动";
            tunnelCol = MUTED;
        }

        boolean binsOk = mgr.hasEasyTierBin() && mgr.hasVpnTunnelLib();
        String secVal = !mgr.hasSecret() ? "未填写密钥" : (binsOk ? "KeyStore · 就绪" : "缺少组件");
        int secCol = (!mgr.hasSecret() || !binsOk) ? WARN : SUCCESS;

        LinearLayout row1 = new LinearLayout(this);
        row1.setOrientation(LinearLayout.HORIZONTAL);
        row1.addView(tile("当前模式", cfg.mode.label, modeHint, ACCENT), tileLp(true));
        row1.addView(tile("隧道与流量", tunnelVal, "MTU 1360 · mapdns", tunnelCol), tileLp(false));
        card.addView(row1, topGap(14));

        LinearLayout row2 = new LinearLayout(this);
        row2.setOrientation(LinearLayout.HORIZONTAL);
        row2.addView(tile("安全与组件", secVal, "EasyTier 2.6.4 + hev", secCol), tileLp(true));
        row2.addView(tile("本地入口", "HTTP :" + cfg.mihomoPort, "SOCKS :" + cfg.localSocksPort + " · PAC :" + cfg.pacPort, FG), tileLp(false));
        card.addView(row2, topGap(8));

        if (!mgr.lastError().isEmpty()) {
            LinearLayout err = new LinearLayout(this);
            err.setPadding(dp(12), dp(8), dp(12), dp(8));
            err.setBackground(roundBg(withAlpha(ERROR, 30), dp(8), withAlpha(ERROR, 110), dp(1)));
            err.addView(text("⚠ " + mgr.lastError(), 12, ERROR, true));
            card.addView(err, topGap(12));
        }

        // Primary CTA button
        Button mainBtn = button(
                running ? "停止回家网关" : (starting ? "正在启动…" : "一键启动"),
                running ? ERROR : ACCENT, Color.WHITE, false);
        mainBtn.setEnabled(!starting);
        mainBtn.setAlpha(starting ? 0.6f : 1f);
        mainBtn.setOnClickListener(v -> {
            if (running) {
                mgr.stopAsync(() -> ui.post(() -> {
                    Toast.makeText(this, "已停止回家网关", Toast.LENGTH_SHORT).show();
                    render();
                }));
            } else {
                Runnable done = () -> ui.post(() -> {
                    if (mgr.isRunning()) {
                        Toast.makeText(this, "已启动: " + cfg.mode.label, Toast.LENGTH_SHORT).show();
                    } else if (!mgr.lastError().isEmpty()) {
                        Toast.makeText(this, mgr.lastError(), Toast.LENGTH_LONG).show();
                    }
                    render();
                });
                mgr.startWithActivity(this, done);
            }
        });
        LinearLayout.LayoutParams mainLp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, dp(46));
        mainLp.topMargin = dp(14);
        card.addView(mainBtn, mainLp);

        // Secondary action strip
        HorizontalScrollView hsv = new HorizontalScrollView(this);
        hsv.setHorizontalScrollBarEnabled(false);
        LinearLayout acts = new LinearLayout(this);
        acts.setOrientation(LinearLayout.HORIZONTAL);

        Button cfgBtn = button("配置", withAlpha(ACCENT, 34), ACCENT, true);
        cfgBtn.setOnClickListener(v -> showConfigDialog());
        acts.addView(cfgBtn, endGap(8));

        Button proxyBtn = button("复制代理", TILE, FG, true);
        proxyBtn.setOnClickListener(v -> {
            String u = "http://127.0.0.1:" + cfg.mihomoPort;
            copy("proxy", u);
            Toast.makeText(this, "已复制: " + u, Toast.LENGTH_SHORT).show();
        });
        acts.addView(proxyBtn, endGap(8));

        Button pacBtn = button("复制 PAC", TILE, FG, true);
        pacBtn.setOnClickListener(v -> {
            String u = "http://127.0.0.1:" + cfg.pacPort + "/proxy.pac";
            copy("pac", u);
            Toast.makeText(this, "已复制: " + u, Toast.LENGTH_SHORT).show();
        });
        acts.addView(pacBtn, endGap(8));

        Button logBtn = button("日志", TILE, MUTED, true);
        logBtn.setOnClickListener(v -> new AlertDialog.Builder(this)
                .setTitle("运行日志（已脱敏）")
                .setMessage(mgr.logsSnapshot())
                .setPositiveButton("复制", (d, w) -> {
                    copy("logs", mgr.logsSnapshot());
                    Toast.makeText(this, "已复制日志", Toast.LENGTH_SHORT).show();
                })
                .setNegativeButton("关闭", null)
                .show());
        acts.addView(logBtn);
        hsv.addView(acts);
        card.addView(hsv, topGap(10));

        contentRoot.addView(card, topGap(16));

        // Live Mesh Peers Card
        List<HomeAgentStore.MeshPeer> peers = mgr.latestPeers();
        LinearLayout peerCard = panel();
        peerCard.addView(text("实时组网节点 (" + peers.size() + ")", 14, FG, true));
        if (peers.isEmpty()) {
            peerCard.addView(text(running ? "正在发现节点…" : "启动后显示 P2P / 中转延迟与丢包", 12, MUTED, false), topGap(8));
        } else {
            for (HomeAgentStore.MeshPeer mp : peers) {
                int cCol = mp.isLocal() ? ACCENT : (mp.isP2p() ? SUCCESS : WARN);
                String pill = mp.isLocal() ? "本机"
                        : (mp.isP2p() ? ("P2P " + mp.latencyMs + "ms · " + mp.loss)
                        : ("中转 " + mp.latencyMs + "ms"));

                LinearLayout row = new LinearLayout(this);
                row.setOrientation(LinearLayout.HORIZONTAL);
                row.setGravity(Gravity.CENTER_VERTICAL);
                row.setPadding(dp(12), dp(9), dp(12), dp(9));
                row.setBackground(roundBg(TILE, dp(8), EDGE, dp(1)));

                View dot = new View(this);
                GradientDrawable gd = new GradientDrawable();
                gd.setShape(GradientDrawable.OVAL);
                gd.setColor(cCol);
                dot.setBackground(gd);
                LinearLayout.LayoutParams dlp = new LinearLayout.LayoutParams(dp(8), dp(8));
                dlp.setMarginEnd(dp(8));
                row.addView(dot, dlp);

                LinearLayout col = new LinearLayout(this);
                col.setOrientation(LinearLayout.VERTICAL);
                col.addView(text(mp.hostname.isEmpty() ? mp.ipv4 : mp.hostname, 13, FG, true));
                col.addView(mono(mp.ipv4, 10, MUTED));
                row.addView(col, new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f));
                row.addView(badge(pill, cCol, withAlpha(cCol, 34)));
                peerCard.addView(row, topGap(6));
            }
        }
        contentRoot.addView(peerCard, topGap(12));

        // Quick guide footer card
        LinearLayout guide = panel();
        guide.addView(text("首次使用提示", 13, FG, true));
        guide.addView(text(
                "1. 点「配置」填入与服务端一致的网络名、网络密钥与中转节点。\n"
                        + "2. 「整机透明 VPN」通过内置 mapdns 将域名交由家中 Mihomo 远程解析，5G / Wi-Fi 全 App 零 DNS 污染。\n"
                        + "3. 无需 Root，也不需要开启 Android 系统「私人 DNS」。",
                11, MUTED, false), topGap(6));
        contentRoot.addView(guide, topGap(12));
    }

    private void showConfigDialog() {
        HomeAgentManager mgr = HomeAgentManager.shared();
        HomeAgentStore.Config cfg = mgr.config();
        HomeAgentStore.Config defs = HomeAgentStore.Config.defaults();

        ScrollView sv = new ScrollView(this);
        sv.setBackgroundColor(BG);
        LinearLayout body = new LinearLayout(this);
        body.setOrientation(LinearLayout.VERTICAL);
        body.setPadding(dp(16), dp(14), dp(16), dp(14));

        // Mode cards
        body.addView(text("运行模式", 13, FG, true));
        final HomeAgentStore.Mode[] selected = new HomeAgentStore.Mode[]{cfg.mode};
        final HomeAgentStore.Mode[] modes = new HomeAgentStore.Mode[]{
                HomeAgentStore.Mode.TRANSPARENT_VPN,
                HomeAgentStore.Mode.LOCAL_PROXY
        };
        final String[] bText = new String[]{"推荐", "不占 VPN"};
        final int[] bColor = new int[]{SUCCESS, ACCENT};
        final LinearLayout[] cards = new LinearLayout[2];
        final TextView[] dots = new TextView[2];

        Runnable syncCards = () -> {
            for (int i = 0; i < 2; i++) {
                boolean active = selected[0] == modes[i];
                cards[i].setBackground(roundBg(
                        active ? withAlpha(ACCENT, 34) : CARD,
                        dp(10),
                        active ? ACCENT : EDGE,
                        active ? dp(2) : dp(1)));
                dots[i].setText(active ? "●" : "○");
                dots[i].setTextColor(active ? ACCENT : MUTED);
            }
        };

        for (int i = 0; i < 2; i++) {
            final HomeAgentStore.Mode m = modes[i];
            LinearLayout mc = new LinearLayout(this);
            mc.setOrientation(LinearLayout.HORIZONTAL);
            mc.setGravity(Gravity.CENTER_VERTICAL);
            mc.setPadding(dp(12), dp(10), dp(12), dp(10));
            TextView dot = text("○", 15, MUTED, true);
            dot.setPadding(0, 0, dp(10), 0);
            mc.addView(dot);
            LinearLayout col = new LinearLayout(this);
            col.setOrientation(LinearLayout.VERTICAL);
            LinearLayout tr = new LinearLayout(this);
            tr.setOrientation(LinearLayout.HORIZONTAL);
            tr.setGravity(Gravity.CENTER_VERTICAL);
            tr.addView(text(m.label, 13, FG, true), endGap(6));
            tr.addView(badge(bText[i], bColor[i], withAlpha(bColor[i], 34)));
            col.addView(tr);
            col.addView(text(m.summary, 10, MUTED, false), topGap(2));
            mc.addView(col, new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f));
            mc.setOnClickListener(v -> {
                selected[0] = m;
                syncCards.run();
            });
            cards[i] = mc;
            dots[i] = dot;
            body.addView(mc, topGap(8));
        }
        syncCards.run();

        // Auth panel
        body.addView(text("组网认证", 13, FG, true), topGap(14));
        LinearLayout auth = panel();
        auth.addView(text("EasyTier 网络名", 11, MUTED, true));
        EditText etNetName = input("如 my-home-mesh");
        etNetName.setText(cfg.networkName);
        auth.addView(etNetName, topGap(4));

        LinearLayout secHead = new LinearLayout(this);
        secHead.setOrientation(LinearLayout.HORIZONTAL);
        secHead.setGravity(Gravity.CENTER_VERTICAL);
        secHead.addView(text("EasyTier 网络密钥", 11, MUTED, true),
                new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f));
        if (mgr.hasSecret()) {
            secHead.addView(badge("KeyStore 硬件加密", SUCCESS, withAlpha(SUCCESS, 34)));
        }
        auth.addView(secHead, topGap(10));

        LinearLayout secRow = new LinearLayout(this);
        secRow.setOrientation(LinearLayout.HORIZONTAL);
        secRow.setGravity(Gravity.CENTER_VERTICAL);
        EditText etSecret = input(mgr.hasSecret() ? "已加密保存（留空保留）" : "输入 EasyTier 网络密钥");
        etSecret.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD);
        secRow.addView(etSecret, new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f));
        final boolean[] vis = new boolean[]{false};
        Button eyeBtn = button("显示", TILE, MUTED, true);
        eyeBtn.setOnClickListener(v -> {
            vis[0] = !vis[0];
            int pos = etSecret.getSelectionEnd();
            etSecret.setInputType(vis[0]
                    ? (InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD)
                    : (InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD));
            if (pos >= 0 && pos <= etSecret.getText().length()) etSecret.setSelection(pos);
            eyeBtn.setText(vis[0] ? "隐藏" : "显示");
        });
        LinearLayout.LayoutParams eyeLp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT, dp(42));
        eyeLp.setMarginStart(dp(6));
        secRow.addView(eyeBtn, eyeLp);
        auth.addView(secRow, topGap(4));
        auth.addView(mono("查看命令: grep network_secret /opt/easytier/config/default.conf", 9, MUTED), topGap(6));
        body.addView(auth, topGap(6));

        // Collapsible advanced params
        LinearLayout advToggle = new LinearLayout(this);
        advToggle.setOrientation(LinearLayout.HORIZONTAL);
        advToggle.setGravity(Gravity.CENTER_VERTICAL);
        advToggle.setPadding(dp(12), dp(10), dp(12), dp(10));
        advToggle.setBackground(roundBg(CARD, dp(10), EDGE, dp(1)));
        TextView advTitle = text("高级网络参数 ▸", 12, FG, true);
        advToggle.addView(advTitle, new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f));
        advToggle.addView(text("节点 · IP · 端口", 10, MUTED, false));

        LinearLayout adv = panel();
        adv.setVisibility(View.GONE);
        adv.addView(text("初始节点 (peers，逗号分隔)", 11, MUTED, true));
        EditText etPeers = input("tcp://relay.example.com:11010,udp://relay.example.com:11010");
        etPeers.setText(cfg.peers);
        adv.addView(etPeers, topGap(4));

        LinearLayout idRow = new LinearLayout(this);
        idRow.setOrientation(LinearLayout.HORIZONTAL);
        LinearLayout vipCol = new LinearLayout(this);
        vipCol.setOrientation(LinearLayout.VERTICAL);
        vipCol.addView(text("本机虚拟 IPv4", 11, MUTED, true));
        EditText etVip = input("10.100.0.14/24");
        etVip.setText(cfg.localVirtualIp);
        vipCol.addView(etVip, topGap(4));
        idRow.addView(vipCol, tileLp(true));

        LinearLayout hostCol = new LinearLayout(this);
        hostCol.setOrientation(LinearLayout.VERTICAL);
        hostCol.addView(text("设备主机名", 11, MUTED, true));
        EditText etHost = input("home-agent");
        etHost.setText(cfg.hostname);
        hostCol.addView(etHost, topGap(4));
        idRow.addView(hostCol, tileLp(false));
        adv.addView(idRow, topGap(10));

        LinearLayout gwRow = new LinearLayout(this);
        gwRow.setOrientation(LinearLayout.HORIZONTAL);
        LinearLayout lanCol = new LinearLayout(this);
        lanCol.setOrientation(LinearLayout.VERTICAL);
        lanCol.addView(text("Mint 局域网 IP", 11, MUTED, true));
        EditText etLanGw = input("192.168.31.60");
        etLanGw.setText(cfg.gatewayLanIp);
        lanCol.addView(etLanGw, topGap(4));
        gwRow.addView(lanCol, tileLp(true));

        LinearLayout etCol = new LinearLayout(this);
        etCol.setOrientation(LinearLayout.VERTICAL);
        etCol.addView(text("Mint EasyTier IP", 11, MUTED, true));
        EditText etEtGw = input("10.100.0.2");
        etEtGw.setText(cfg.gatewayEtIp);
        etCol.addView(etEtGw, topGap(4));
        gwRow.addView(etCol, tileLp(false));
        adv.addView(gwRow, topGap(10));

        adv.addView(text("端口（Mihomo / PAC / SOCKS5）", 11, MUTED, true), topGap(10));
        LinearLayout pRow = new LinearLayout(this);
        pRow.setOrientation(LinearLayout.HORIZONTAL);
        EditText etMihomo = input("7897");
        etMihomo.setInputType(InputType.TYPE_CLASS_NUMBER);
        etMihomo.setText(String.valueOf(cfg.mihomoPort));
        EditText etPac = input("8080");
        etPac.setInputType(InputType.TYPE_CLASS_NUMBER);
        etPac.setText(String.valueOf(cfg.pacPort));
        EditText etSocks = input("10808");
        etSocks.setInputType(InputType.TYPE_CLASS_NUMBER);
        etSocks.setText(String.valueOf(cfg.localSocksPort));
        pRow.addView(etMihomo, tileLp(true));
        pRow.addView(etPac, tileLp(true));
        pRow.addView(etSocks, tileLp(false));
        adv.addView(pRow, topGap(4));

        Button resetBtn = button("恢复默认参数", TILE, MUTED, true);
        resetBtn.setOnClickListener(v -> {
            etNetName.setText(defs.networkName);
            etPeers.setText(defs.peers);
            etVip.setText(defs.localVirtualIp);
            etHost.setText(defs.hostname);
            etLanGw.setText(defs.gatewayLanIp);
            etEtGw.setText(defs.gatewayEtIp);
            etMihomo.setText(String.valueOf(defs.mihomoPort));
            etPac.setText(String.valueOf(defs.pacPort));
            etSocks.setText(String.valueOf(defs.localSocksPort));
            Toast.makeText(this, "已填入默认参数（不影响已保存密钥）", Toast.LENGTH_SHORT).show();
        });
        adv.addView(resetBtn, topGap(10));

        final boolean[] open = new boolean[]{false};
        advToggle.setOnClickListener(v -> {
            open[0] = !open[0];
            adv.setVisibility(open[0] ? View.VISIBLE : View.GONE);
            advTitle.setText(open[0] ? "高级网络参数 ▾" : "高级网络参数 ▸");
        });
        body.addView(advToggle, topGap(14));
        body.addView(adv, topGap(6));

        sv.addView(body);
        AlertDialog dlg = new AlertDialog.Builder(this)
                .setTitle("回家网关配置")
                .setView(sv)
                .setPositiveButton("保存配置", null)
                .setNegativeButton("取消", null)
                .create();
        dlg.setOnShowListener(di -> dlg.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(v -> {
            String vip = etVip.getText().toString().trim();
            String etGw = etEtGw.getText().toString().trim();
            Runnable commitSave = () -> {
                try {
                    HomeAgentStore.Config next = new HomeAgentStore.Config(
                            selected[0],
                            etNetName.getText().toString(),
                            etPeers.getText().toString(),
                            vip,
                            etHost.getText().toString(),
                            etLanGw.getText().toString(),
                            etGw,
                            parsePort(etMihomo.getText().toString(), 7897),
                            parsePort(etPac.getText().toString(), 8080),
                            parsePort(etSocks.getText().toString(), 10808));
                    boolean wasRunning = mgr.isRunning();
                    mgr.saveConfig(next);
                    String newSec = etSecret.getText().toString().trim();
                    if (!newSec.isEmpty()) mgr.saveSecret(newSec);
                    dlg.dismiss();
                    if (wasRunning) {
                        Toast.makeText(this, "配置已保存，正在自动重启回家网关…", Toast.LENGTH_SHORT).show();
                        mgr.restartWithActivity(this, () -> ui.post(() -> {
                            String msg = mgr.isRunning()
                                    ? ("回家网关已重启 (" + next.mode.label + ")")
                                    : ("重启失败: " + mgr.lastError());
                            Toast.makeText(this, msg, Toast.LENGTH_LONG).show();
                            render();
                        }));
                    } else {
                        Toast.makeText(this, "配置已保存", Toast.LENGTH_SHORT).show();
                        render();
                    }
                } catch (Exception e) {
                    Toast.makeText(this, "保存失败: " + e.getMessage(), Toast.LENGTH_LONG).show();
                }
            };
            if (!HomeAgentStore.isSameIpv4Slash24(vip, etGw)) {
                new AlertDialog.Builder(this)
                        .setTitle("网段不一致警告")
                        .setMessage("本机虚拟 IP (" + vip + ") 与 Mint EasyTier IP (" + etGw
                                + ") 不在同一 /24 网段，网关回包无法路由导致无网。建议改为同一网段。")
                        .setPositiveButton("仍要保存", (d2, w2) -> commitSave.run())
                        .setNegativeButton("返回修改", null)
                        .show();
            } else {
                commitSave.run();
            }
        }));
        dlg.show();
    }

    private LinearLayout panel() {
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setPadding(dp(14), dp(14), dp(14), dp(14));
        box.setBackground(roundBg(CARD, dp(12), EDGE, dp(1)));
        return box;
    }

    private View tile(String label, String value, String sub, int valueColor) {
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setPadding(dp(10), dp(9), dp(10), dp(9));
        box.setBackground(roundBg(TILE, dp(9), EDGE, dp(1)));
        box.addView(text(label, 10, MUTED, true));
        TextView v = text(value, 13, valueColor, true);
        v.setSingleLine(true);
        v.setEllipsize(TextUtils.TruncateAt.END);
        box.addView(v, topGap(2));
        TextView s = mono(sub, 9, MUTED);
        s.setSingleLine(true);
        s.setEllipsize(TextUtils.TruncateAt.END);
        box.addView(s, topGap(2));
        return box;
    }

    private Button button(String label, int bg, int fg, boolean compact) {
        Button b = new Button(this);
        b.setText(label);
        b.setAllCaps(false);
        b.setTextColor(fg);
        b.setTextSize(compact ? 12 : 14);
        b.setTypeface(Typeface.DEFAULT_BOLD);
        b.setMinHeight(0);
        b.setMinimumHeight(0);
        b.setPadding(dp(compact ? 12 : 16), dp(compact ? 8 : 10), dp(compact ? 12 : 16), dp(compact ? 8 : 10));
        b.setBackground(roundBg(bg, dp(compact ? 8 : 10), bg == TILE ? EDGE : bg, dp(1)));
        return b;
    }

    private EditText input(String hint) {
        EditText et = new EditText(this);
        et.setHint(hint);
        et.setHintTextColor(MUTED);
        et.setTextColor(FG);
        et.setTextSize(12);
        et.setSingleLine(true);
        et.setPadding(dp(10), dp(9), dp(10), dp(9));
        et.setBackground(roundBg(TILE, dp(8), EDGE, dp(1)));
        return et;
    }

    private TextView badge(String label, int fg, int bg) {
        TextView tv = new TextView(this);
        tv.setText(label);
        tv.setTextColor(fg);
        tv.setTextSize(10);
        tv.setTypeface(Typeface.DEFAULT_BOLD);
        tv.setPadding(dp(8), dp(3), dp(8), dp(3));
        tv.setBackground(roundBg(bg, dp(99), withAlpha(fg, 80), dp(1)));
        return tv;
    }

    private TextView text(String s, int sp, int color, boolean bold) {
        TextView tv = new TextView(this);
        tv.setText(s);
        tv.setTextColor(color);
        tv.setTextSize(sp);
        if (bold) tv.setTypeface(Typeface.DEFAULT_BOLD);
        return tv;
    }

    private TextView mono(String s, int sp, int color) {
        TextView tv = new TextView(this);
        tv.setText(s);
        tv.setTextColor(color);
        tv.setTextSize(sp);
        tv.setTypeface(Typeface.MONOSPACE);
        return tv;
    }

    private GradientDrawable roundBg(int fill, int radius, int strokeColor, int strokeWidth) {
        GradientDrawable gd = new GradientDrawable();
        gd.setColor(fill);
        gd.setCornerRadius(radius);
        if (strokeWidth > 0) gd.setStroke(strokeWidth, strokeColor);
        return gd;
    }

    private LinearLayout.LayoutParams topGap(int dpVal) {
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        lp.topMargin = dp(dpVal);
        return lp;
    }

    private LinearLayout.LayoutParams endGap(int dpVal) {
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        lp.setMarginEnd(dp(dpVal));
        return lp;
    }

    private LinearLayout.LayoutParams tileLp(boolean startCol) {
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f);
        if (startCol) lp.setMarginEnd(dp(8));
        return lp;
    }

    private int dp(int v) {
        return Math.round(v * getResources().getDisplayMetrics().density);
    }

    private static int withAlpha(int color, int alpha) {
        return (color & 0x00FFFFFF) | ((alpha & 0xFF) << 24);
    }

    private static String formatBytes(long b) {
        if (b < 1024L) return b + "B";
        if (b < 1024L * 1024L) return String.format(Locale.US, "%.1fKB", b / 1024.0);
        if (b < 1024L * 1024L * 1024L) return String.format(Locale.US, "%.1fMB", b / (1024.0 * 1024.0));
        return String.format(Locale.US, "%.2fGB", b / (1024.0 * 1024.0 * 1024.0));
    }

    private static int parsePort(String s, int def) {
        try { return Integer.parseInt(s.trim()); } catch (Exception e) { return def; }
    }

    private String appVersionName() {
        try {
            String v = getPackageManager().getPackageInfo(getPackageName(), 0).versionName;
            return (v == null || v.trim().isEmpty()) ? "1.0.1" : v.trim();
        } catch (Exception ignored) {
            return "1.0.1";
        }
    }

    private void copy(String label, String text) {
        ClipboardManager cm = (ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
        if (cm != null) cm.setPrimaryClip(ClipData.newPlainText(label, text));
    }
}
