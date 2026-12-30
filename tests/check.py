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

from check_publication import check_publication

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
    providers = home / 'providers'
    providers.mkdir()
    (providers / 'subscription.yaml').write_bytes(node)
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
                (providers / (pool + '.yaml')).write_bytes(node.replace(b'test-node', pool.encode()))
        raw = gen.build(node, secrets.token_hex(32), gen.optional_providers() if mode == 'gateway' else ())
        cfg = yaml.safe_load(raw)
        cases = 'rule-tests.json'
        if mode == 'gateway':
            cases = 'gateway-tests.json'
            assert cfg['tun']['enable'] and cfg['tun']['device'] == 'Meta'
            by_name = {g['name']: g for g in cfg['proxy-groups']}
            groups = set(by_name)
            assert len(groups) == 20 and len(cfg['proxy-providers']) == (3 if extra else 1)
            session = by_name['Gemini-Session']
            assert session['type'] == 'fallback'
            assert session['proxies'] == ['AI-Gemini-AWS', 'AI-Google-Seoul', 'AI-Gemini-JP']
            assert session['url'] == 'https://robinfrontend-pa.googleapis.com/'
            assert session['expected-status'] == '404/200'
            assert by_name['AI-Gemini-AWS']['use'] == ['regional' if extra else 'primary']
            pools = ['AI-Google-Seoul', 'AI-Gemini-JP', 'AI-Gemini-AWS']
            assert by_name['Antigravity']['proxies'] == pools
            assert by_name['AI-Gemini']['proxies'] == pools[1:] + pools[:1]
            # The domain matcher skips source conditions, so inspect the generated rules too.
            assert not any('SRC-' in rule.upper() or ',src' in rule.lower() for rule in cfg['rules'])
            assert [r for r in cfg['rules'] if 'Gemini-Session' in r] == [
                'DOMAIN-SUFFIX,gemini.google.com,Gemini-Session',
                'DOMAIN,robinfrontend-pa.googleapis.com,Gemini-Session',
                'DOMAIN,signaler-pa.clients6.google.com,Gemini-Session',
            ]
            for g in cfg['proxy-groups']:
                assert set(g.get('use', [])) <= cfg['proxy-providers'].keys()
                assert set(g.get('proxies', [])) <= groups
            assert 'PROCESS-NAME,easytier-core,DIRECT' in cfg['rules']
            assert '10.100.0.0/24' in cfg['tun']['route-exclude-address']
            rtc = [r for r in cfg['rules'] if r.startswith('AND,')]
            assert len(rtc) == 2 and rtc[0].endswith(',WebRTC')
            assert rtc[1] == rtc[0].rsplit(',', 1)[0] + ',REJECT'
            assert cfg['rules'][11:13] == rtc and rtc[0].startswith('AND,((NETWORK,UDP),')
            assert '(NOT,((GEOIP,CN)))' in rtc[0] and '(NOT,((GEOIP,CN)))' in rtc[1]
            assert '(DST-PORT,3478)' in rtc[0] and '(DST-PORT,19302)' in rtc[0]
            assert '(DST-PORT,443)' not in rtc[0] and '(DOMAIN-REGEX,' in rtc[0]
            assert by_name['WebRTC']['use'] == (['regional', 'priority'] if extra else ['primary'])
            for r in cfg['rules']:
                if r in rtc:
                    continue
                assert r.split(',')[1 if r.startswith('MATCH,') else 2] in groups | {'DIRECT', 'REJECT'}
            dns = cfg['dns']['nameserver-policy']
            for host in ('+.gemini.google.com', 'robinfrontend-pa.googleapis.com',
                         'signaler-pa.clients6.google.com'):
                assert dns[host] == gateway.doh('Gemini-Session')
            assert dns['+.generativelanguage.googleapis.com'] == gateway.doh('AI-Gemini')
            assert dns['+.daily-cloudcode-pa.googleapis.com'] == gateway.doh('Antigravity')
            for h in ('stun.qq.com', 'stun.l.google.com', 'stun.nextcloud.com', '+.stun.twilio.com'):
                assert dns[h] == gateway.doh('WebRTC')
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
        except gen.UpdateError:
            continue
        raise AssertionError('accepted invalid provider')
# Verify EasyTier home-gateway assets exist and mint-gateway compiles cleanly
gw_script = ROOT / 'gateway/mint-gateway'
gw_src = gw_script.read_text(encoding='utf-8')
assert 'ET_DEV' in gw_src and '10.100.0.0/24' in gw_src and 'o Meta -s {ET_CIDR}' in gw_src
assert 'mihomo_local_bypass' in gw_src
compile(gw_src, str(gw_script), 'exec')
for rel in ('easytier/default.conf.example', 'easytier/desktop.conf.example',
            'easytier/relay.docker-compose.yml.example', 'easytier/easytier@.service.example',
            'easytier/bypass-proxy.sh.example', 'easytier/easytier-nat.nft',
            'easytier/easytier-nat.service-dropin.conf', 'docs/easytier-home-gateway.md'):
    assert (ROOT / rel).is_file(), f'missing {rel}'
print('EasyTier home gateway assets OK')
check_publication(SERVER, core, os.environ.get('MIHOMO_DATA'))
print('PASS', 'including core syntax' if core else 'without optional mihomo binary')
