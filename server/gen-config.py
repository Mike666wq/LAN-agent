#!/usr/bin/env python3
import os
import re
import shutil
import subprocess
import sys
import tempfile
from datetime import datetime
from pathlib import Path
from urllib.request import HTTPRedirectHandler, Request, build_opener

import yaml

BASE = Path(__file__).resolve().parent
HOME = Path('/etc/mihomo')
PUBLIC = Path('/opt/pac')
CORE = '/usr/local/bin/mihomo'


class HTTPSRedirect(HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        if not newurl.startswith('https://'):
            raise ValueError()
        return super().redirect_request(req, fp, code, msg, headers, newurl)


def fetch(url, cache):
    if not url.startswith('https://'):
        raise SystemExit('Set SUB_URL to an HTTPS subscription')
    request = Request(url, headers={'User-Agent': 'mihomo'})
    try:
        with build_opener(HTTPSRedirect).open(request, timeout=45) as response:
            data = response.read(8 * 1024 * 1024 + 1)
    except OSError:
        if not cache.is_file():
            raise SystemExit('Download failed, no cache') from None
        print('Download failed, using last validated cache', file=sys.stderr)
        return cache.read_bytes()
    if len(data) > 8 * 1024 * 1024:
        raise SystemExit('Subscription too large')
    return data


def build(data, secret):
    nodes = yaml.safe_load(data)['proxies']
    if not isinstance(nodes, list) or not nodes:
        raise ValueError()
    names = []
    for node in nodes:
        if not isinstance(node.get('name'), str) or not node['name'].strip() or not node.get('server'):
            raise ValueError()
        names.append(node['name'])
    if len(set(names)) != len(names):
        raise ValueError()
    cfg = {
        'mixed-port': 7897, 'allow-lan': True, 'bind-address': '*',
        'lan-allowed-ips': ['127.0.0.0/8', '192.168.31.0/24', '10.100.0.0/24'],
        'mode': 'rule', 'log-level': 'warning', 'ipv6': False,
        'external-controller': '127.0.0.1:9090', 'secret': secret,
        'tun': {'enable': False, 'stack': 'system', 'auto-route': False},
        'dns': {'enable': True, 'listen': '127.0.0.1:1053', 'enhanced-mode': 'redir-host',
                'nameserver': ['1.1.1.1', '9.9.9.9']},
        'proxies': nodes,
        'proxy-groups': [{'name': 'PROXY', 'type': 'select', 'proxies': names}],
        'rules': ['DOMAIN,localhost,DIRECT', 'DOMAIN-SUFFIX,local,DIRECT',
                  'DOMAIN-SUFFIX,lan,DIRECT', 'IP-CIDR,127.0.0.0/8,DIRECT,no-resolve',
                  'IP-CIDR,10.0.0.0/8,DIRECT,no-resolve', 'IP-CIDR,172.16.0.0/12,DIRECT,no-resolve',
                  'IP-CIDR,192.168.0.0/16,DIRECT,no-resolve', 'MATCH,PROXY'],
    }
    if (HOME / 'ui/index.html').is_file():
        cfg['external-ui'] = str(HOME / 'ui')
    if os.getenv("LAN_PROFILE") == "gateway":
        from gateway_profile import configure
        configure(cfg)
    return yaml.safe_dump(cfg, allow_unicode=True, sort_keys=False).encode()


def install(path, data, mode):
    with tempfile.TemporaryDirectory(dir=path.parent) as tmp:
        staged = Path(tmp) / path.name
        staged.write_bytes(data)
        staged.chmod(mode)
        staged.replace(path)


def main():
    os.umask(0o077)
    secret = os.getenv('CTL_SECRET', '')
    if not re.fullmatch('[0-9a-fA-F]{64}', secret):
        raise SystemExit('Set CTL_SECRET to 32 random bytes in hex')
    cache = HOME / 'providers/subscription.yaml'
    data = fetch(os.getenv('SUB_URL', ''), cache)
    config = build(data, secret)
    client = (BASE / 'templates/client-upstream.yaml').read_bytes()
    pac = (BASE / 'templates/proxy.pac').read_bytes()
    if b'FindProxyForURL' not in pac or b'PROXY ' not in pac:
        raise SystemExit('Invalid PAC')
    gateway = os.getenv('LAN_PROFILE') == 'gateway'
    cases = BASE / ('gateway-tests.json' if gateway else 'rule-tests.json')
    with tempfile.TemporaryDirectory(prefix='validate-', dir=HOME) as tmp:
        work = Path(tmp)
        (work / 'providers').mkdir()
        (work / 'providers/subscription.yaml').write_bytes(data)
        if gateway:
            for source in HOME.iterdir():
                if source.is_file() and source.suffix.lower() in {'.dat', '.mmdb', '.metadb'}:
                    (work / source.name).symlink_to(source)
            for name in ('regional.yaml', 'priority.yaml'):
                source = HOME / 'providers' / name
                if source.is_file():
                    (work / 'providers' / name).symlink_to(source)
        if (HOME / 'ui/index.html').is_file():
            (work / 'ui').symlink_to(HOME / 'ui', target_is_directory=True)
        for name, content in [('config.yaml', config), ('client-upstream.yaml', client)]:
            candidate = Path(tmp) / name
            candidate.write_bytes(content)
            subprocess.run([CORE, '-t', '-d', tmp, '-f', str(candidate)], check=True,
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=60)
        subprocess.run([sys.executable, str(BASE / 'test-rules.py'), '--config',
                        str(work / 'config.yaml'), '--cases', str(cases)], check=True)
    releases = BASE / 'releases'
    release = releases / datetime.now().strftime('%Y%m%d-%H%M%S-%f')
    release.mkdir(parents=True)
    for dest, content, mode in [(cache, data, 0o600), (PUBLIC / 'proxy.pac', pac, 0o644),
                                (PUBLIC / 'client-upstream.yaml', client, 0o644),
                                (HOME / 'config.yaml', config, 0o600)]:
        (release / dest.name).write_bytes(content)
        install(dest, content, mode)
    (release / 'complete').touch()
    snapshots = sorted(p.parent for p in releases.glob('????????-??????-??????/complete'))
    for old in snapshots[:-5]:
        shutil.rmtree(old)
    print('Published', release.name)


if __name__ == '__main__':
    try:
        main()
    except Exception as error:
        raise SystemExit('Generation failed: ' + type(error).__name__) from None
