"""Run from the repository root. No live subscriptions, services or firewall changes."""
import importlib.util
import json
import os
from pathlib import Path
import secrets
import subprocess
import sys
import tempfile

import yaml

ROOT = Path(__file__).resolve().parents[1]
SERVER = ROOT / 'server'
sys.path.insert(0, str(SERVER))
import gateway_profile as gateway

spec = importlib.util.spec_from_file_location('generator', SERVER / 'gen-config.py')
gen = importlib.util.module_from_spec(spec)
spec.loader.exec_module(gen)
node = b'proxies: [{name: test-node, type: socks5, server: 127.0.0.1, port: 1080}]'
uu_path = ROOT / 'macos/mint-UU-mac.yaml'
uu = yaml.safe_load(uu_path.read_bytes())
assert uu['mode'] == 'rule' and uu['tun']['enable'] and not uu['allow-lan']
assert uu['dns']['nameserver'] == ['tcp://127.0.0.1:15353']
assert uu['dns']['enhanced-mode'] == 'fake-ip' and not uu['dns'].get('fallback')
assert uu['proxies'] == [dict(name='mint-UU', type='socks5', server='127.0.0.1', port=7898, udp=False)]
assert uu['proxy-groups'][0]['proxies'] == ['mint-UU']
assert uu['rules'][0] == 'PROCESS-NAME-REGEX,(?i)^UURemote.*$,DIRECT'
assert uu['rules'][-2:] == ['NETWORK,UDP,REJECT', 'MATCH,PROXY']
print('UU TCP profile OK')
core = os.environ.get('MIHOMO_BIN')
with tempfile.TemporaryDirectory(dir=ROOT) as directory:
    home = gen.HOME = Path(directory)
    gateway.PROVIDERS = home / 'providers'
    gateway.PROVIDERS.mkdir()
    (gateway.PROVIDERS / 'subscription.yaml').write_bytes(node)
    if core:
        for name in ['Country.mmdb', 'geoip.dat', 'geosite.dat']:
            source = Path(os.environ['MIHOMO_DATA']).resolve() / name
            if not source.is_file():
                raise FileNotFoundError(name)
            (home / name).symlink_to(source)
    for mode, extra in [('basic', False), ('gateway', False), ('gateway', True)]:
        os.environ['LAN_PROFILE'] = mode
        if extra:
            for pool in ('regional', 'priority'):
                (gateway.PROVIDERS / (pool + '.yaml')).write_bytes(node.replace(b'test-node', pool.encode()))
        raw = gen.build(node, secrets.token_hex(32))
        cfg = yaml.safe_load(raw)
        cases = 'rule-tests.json'
        if mode == 'gateway':
            cases = 'gateway-tests.json'
            assert cfg['tun']['enable'] and cfg['tun']['device'] == 'Meta'
            groups = {g['name'] for g in cfg['proxy-groups']}
            assert len(groups) == 18 and len(cfg['proxy-providers']) == (3 if extra else 1)
            for g in cfg['proxy-groups']:
                assert set(g.get('use', [])) <= cfg['proxy-providers'].keys()
                assert set(g.get('proxies', [])) <= groups
            for r in cfg['rules']:
                assert r.split(',')[1 if r.startswith('MATCH,') else 2] in groups | {'DIRECT', 'REJECT'}
            dns = cfg['dns']['nameserver-policy']
            assert dns['+.chatgpt.com'] == gateway.doh('AI-GPT')
            assert dns['+.lan'] == ['192.168.31.1']
            assert dns['geosite:cn'] == gateway.DOMESTIC
            assert cfg['dns']['nameserver'] == gateway.doh('日常上网')
            print(len(cfg['rules']), 'rules,', len(dns), 'DNS entries')
        config = home / 'config.yaml'
        config.write_bytes(raw)
        subprocess.run([sys.executable, str(SERVER / 'test-rules.py'), '--config', str(config),
                        '--cases', str(SERVER / cases)], check=True)
        if core:
            for path in (config, SERVER / 'templates/client-upstream.yaml', uu_path):
                subprocess.run([core, '-t', '-d', str(home), '-f', str(path)], check=True, timeout=40)
    for invalid in (b'proxies: []', b'proxies: [{name: bad}]'):
        try:
            gen.build(invalid, secrets.token_hex(32))
        except ValueError:
            continue
        raise AssertionError('accepted invalid provider')
print('PASS', 'including core syntax' if core else 'without optional mihomo binary')
