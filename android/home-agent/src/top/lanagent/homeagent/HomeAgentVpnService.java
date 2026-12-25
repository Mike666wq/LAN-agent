package top.lanagent.homeagent;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.net.VpnService;
import android.os.Build;
import android.os.ParcelFileDescriptor;
import hev.sockstun.TProxyService;
import java.io.File;
import java.io.FileOutputStream;
import java.nio.charset.StandardCharsets;

/**
 * Android VpnService for rootless full-device transparent Home Gateway.
 * Routes device traffic via tun0 -> libhev-socks5-tunnel.so (mapdns) -> 127.0.0.1:7897 -> EasyTier -> Mint Mihomo.
 * Excludes this app itself to avoid routing loops.
 */
public final class HomeAgentVpnService extends VpnService {
    static final String ACTION_START = "top.lanagent.homeagent.VPN_START";
    static final String ACTION_STOP = "top.lanagent.homeagent.VPN_STOP";
    static final String EXTRA_SOCKS_PORT = "socks_port";
    private static final String CHANNEL_ID = "home_agent_vpn";
    private static final int NOTIF_ID = 1001;

    private static volatile boolean vpnActive = false;
    private ParcelFileDescriptor tunFd;

    static boolean isActive() {
        return vpnActive;
    }

    static long[] latestStats() {
        if (!vpnActive) return null;
        try {
            return TProxyService.TProxyGetStats();
        } catch (Throwable ignored) {
            return null;
        }
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        String action = intent != null ? intent.getAction() : null;
        if (ACTION_STOP.equals(action)) {
            stopTunnel(false, "");
            return START_NOT_STICKY;
        }
        int socksPort = intent != null ? intent.getIntExtra(EXTRA_SOCKS_PORT, 7897) : 7897;
        if (socksPort < 1024 || socksPort > 65535) socksPort = 7897;
        startTunnel(socksPort);
        return START_STICKY;
    }

    private void startTunnel(int socksPort) {
        if (tunFd != null && vpnActive) {
            return;
        }
        stopTunnel(true, "");
        try {
            VpnService.Builder builder = new VpnService.Builder();
            builder.setSession("Home Agent 回家网关");
            builder.setBlocking(false);
            builder.setMtu(HomeAgentStore.VPN_MTU);
            builder.addAddress(HomeAgentStore.VPN_TUN_IP, HomeAgentStore.VPN_TUN_PREFIX);
            builder.addRoute("0.0.0.0", 0);
            builder.addDnsServer(HomeAgentStore.VPN_DNS_IP);
            try {
                builder.addDisallowedApplication(getPackageName());
            } catch (PackageManager.NameNotFoundException ignored) { }

            tunFd = builder.establish();
            if (tunFd == null) {
                vpnActive = false;
                HomeAgentManager.shared().onVpnStopped("系统未授予 VPN 权限或被其他 VPN 抢占");
                stopSelf();
                return;
            }

            File conf = new File(getCacheDir(), "tproxy.conf");
            String yaml = HomeAgentStore.buildHevTunnelConfig(HomeAgentStore.VPN_MTU, socksPort);
            try (FileOutputStream fos = new FileOutputStream(conf, false)) {
                fos.write(yaml.getBytes(StandardCharsets.UTF_8));
            }

            boolean ok = TProxyService.TProxyStartService(conf.getAbsolutePath(), tunFd.getFd());
            if (!ok) {
                closeTunFd();
                vpnActive = false;
                HomeAgentManager.shared().onVpnStopped("hev-socks5-tunnel 启动失败");
                stopSelf();
                return;
            }

            startForeground(NOTIF_ID, buildNotification());
            vpnActive = true;
            HomeAgentManager.shared().onVpnStarted();
        } catch (Throwable t) {
            closeTunFd();
            vpnActive = false;
            String msg = t.getMessage() == null ? t.getClass().getSimpleName() : t.getMessage();
            HomeAgentManager.shared().onVpnStopped("透明 VPN 启动异常: " + msg);
            stopSelf();
        }
    }

    private void stopTunnel(boolean silent, String reason) {
        boolean wasActive = vpnActive;
        vpnActive = false;
        if (wasActive) {
            try {
                TProxyService.TProxyStopService();
            } catch (Throwable ignored) { }
        }
        closeTunFd();
        if (!silent) {
            try {
                stopForeground(true);
            } catch (Throwable ignored) { }
            HomeAgentManager.shared().onVpnStopped(reason == null ? "" : reason);
            stopSelf();
        }
    }

    private void closeTunFd() {
        ParcelFileDescriptor fd = tunFd;
        tunFd = null;
        if (fd != null) {
            try { fd.close(); } catch (Exception ignored) { }
        }
    }

    private Notification buildNotification() {
        NotificationManager nm = (NotificationManager) getSystemService(NOTIFICATION_SERVICE);
        if (nm != null && Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            NotificationChannel ch = new NotificationChannel(
                    CHANNEL_ID, "Home Agent 回家网关", NotificationManager.IMPORTANCE_LOW);
            ch.setShowBadge(false);
            nm.createNotificationChannel(ch);
        }
        Intent i = new Intent(this, MainActivity.class);
        i.setFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP | Intent.FLAG_ACTIVITY_SINGLE_TOP);
        int piFlags = Build.VERSION.SDK_INT >= Build.VERSION_CODES.M ? PendingIntent.FLAG_IMMUTABLE : 0;
        PendingIntent pi = PendingIntent.getActivity(this, 0, i, piFlags);

        Notification.Builder nb = Build.VERSION.SDK_INT >= Build.VERSION_CODES.O
                ? new Notification.Builder(this, CHANNEL_ID)
                : new Notification.Builder(this);
        return nb.setContentTitle("Home Agent 运行中")
                .setContentText("整机流量经 EasyTier P2P → 家中 Mihomo")
                .setSmallIcon(android.R.drawable.ic_lock_lock)
                .setOngoing(true)
                .setContentIntent(pi)
                .build();
    }

    @Override
    public void onRevoke() {
        stopTunnel(false, "VPN 已被系统或其他应用接管");
        super.onRevoke();
    }

    @Override
    public void onDestroy() {
        stopTunnel(false, "");
        super.onDestroy();
    }
}
