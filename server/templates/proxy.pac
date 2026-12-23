function FindProxyForURL(url, host) {
  host = host.toLowerCase();
  if (isPlainHostName(host) || dnsDomainIs(host, '.local') || dnsDomainIs(host, '.lan') ||
      /^(127\.|10\.|192\.168\.|172\.(1[6-9]|2[0-9]|3[01])\.)[0-9.]+$/.test(host)) {
    return 'DIRECT';
  }
  return 'PROXY 192.168.31.60:7897';
}
