package hev.sockstun;

/**
 * Minimal JNI bridge matching the exported native symbols in official
 * libhev-socks5-tunnel.so (hev/sockstun/TProxyService).
 */
public final class TProxyService {
    static {
        System.loadLibrary("hev-socks5-tunnel");
    }

    private TProxyService() { }

    public static native boolean TProxyStartService(String configPath, int fd);
    public static native boolean TProxyStopService();
    public static native boolean TProxyIsRunning();
    public static native long[] TProxyGetStats();
}
