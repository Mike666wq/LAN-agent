"""LAN gateway overlay. Only policy and provider references go into config.yaml."""
import json
from pathlib import Path

POLICY = Path(__file__).with_name('policy.json')
PROVIDERS = Path('/etc/mihomo/providers')
DOMESTIC = ['https://doh.pub/dns-query', 'https://dns.alidns.com/dns-query']
BOOTSTRAP = ['223.5.5.5', '119.29.29.29', '114.114.114.114']


def doh(group):
    return [f'https://{host}/dns-query#{group}' for host in ('8.8.8.8', '1.1.1.1')]


def dns_policy(rules):
    result = {}
    for rule in rules:
        fields = rule.split(',')
        if len(fields) != 3 or fields[0] not in ('DOMAIN', 'DOMAIN-SUFFIX'):
            continue
        kind, domain, target = fields
        if target == 'REJECT':
            continue
        key = ('+.' if kind == 'DOMAIN-SUFFIX' else '') + domain.lower()
        result.setdefault(key, DOMESTIC.copy() if target == 'DIRECT' else doh(target))
    stun_hosts = ['stun.miwifi.com', 'stun.qq.com', 'stun.douyucdn.cn', 'stun1.douyucdn.cn',
                  'stun.hitv.com', 'ipv4.am.i.mullvad.net', 'stun.nextcloud.com', 'stun.cloudflare.com',
                  'stunserver.stunprotocol.org', '+.stun.twilio.com']
    stun_hosts += ['stun' + n + '.l.google.com' for n in ('', '1', '2', '3', '4')]
    for host in stun_hosts:
        result[host] = doh('WebRTC')
    result['geosite:cn'] = DOMESTIC.copy()
    for key in ('mint', 'localhost', '+.lan', '+.local', '+.home.arpa', '+.31.168.192.in-addr.arpa'):
        result[key] = ['192.168.31.1']
    return result


def configure(cfg):
    rules = json.loads(POLICY.read_text(encoding='utf-8'))
    if not rules or rules[-1] != 'MATCH,日常上网':
        raise ValueError('Missing terminal rule')
    sources = {'primary': 'subscription.yaml'}
    for pool in ('regional', 'priority'):
        if (PROVIDERS / (pool + '.yaml')).is_file():
            sources[pool] = pool + '.yaml'
    cfg.pop('proxies', None)
    cfg['proxy-providers'] = {key: {'type': 'file', 'path': './providers/' + filename}
                              for key, filename in sources.items()}
    groups = [{'name': '手动选择', 'type': 'select', 'proxies': ['自动选择'], 'use': ['primary']}]

    def group(name, pool='primary', children=None, ordered=False):
        kind = 'fallback' if ordered or children else 'url-test'
        entry = {'name': name, 'type': kind, 'interval': 300, 'lazy': True,
                 'url': 'https://www.gstatic.com/generate_204'}
        if children:
            entry['proxies'] = children
        else:
            entry['use'] = [pool if pool in sources else 'primary']
        if kind == 'url-test':
            entry['tolerance'] = 50
        groups.append(entry)

    group('WebRTC', 'regional', ordered=True)
    groups[-1]['use'] = list(dict.fromkeys([groups[-1]['use'][0]] + (['priority'] if 'priority' in sources else [])))
    groups[-1]['lazy'] = False
    group('自动选择')
    group('日常上网', 'regional')
    group('媒体流', 'regional')
    group('首尔拉取', 'priority', ordered=True)
    group('镜像拉取-兜底', 'regional')
    group('镜像拉取', children=['首尔拉取', '镜像拉取-兜底'])
    group('AI-Google-Seoul', 'priority', ordered=True)
    group('AI-Gemini-JP', ordered=True)
    group('AI-Gemini-AWS', 'regional', ordered=True)
    pools = ['AI-Google-Seoul', 'AI-Gemini-JP', 'AI-Gemini-AWS']
    group('Antigravity', children=pools)
    group('AI-Gemini', children=pools[1:] + pools[:1])
    group('Gemini-Session', children=['AI-Gemini-AWS', 'AI-Google-Seoul', 'AI-Gemini-JP'])
    groups[-1].update({'url': 'https://robinfrontend-pa.googleapis.com/',
                       'expected-status': '404/200', 'timeout': 8000, 'lazy': False})
    for product in ('GPT', 'Claude', 'Global', 'Coding', 'Media', 'Research'):
        group('AI-' + product)
    cfg['proxy-groups'] = groups
    cfg['rules'] = rules
    cfg['interface-name'] = 'wlo1'
    cfg['profile'] = {'store-selected': True, 'store-fake-ip': False}
    cfg['tun'] = {'enable': True, 'device': 'Meta', 'stack': 'system', 'auto-route': True,
                  'strict-route': False, 'auto-detect-interface': True, 'dns-hijack': ['any:53'],
                  'route-exclude-address': ['192.168.0.0/16', '10.42.0.0/16', '10.43.0.0/16',
                                            '172.16.0.0/12', '100.64.0.0/10', '10.100.0.0/24']}
    cfg['dns'].update({'ipv6': False, 'respect-rules': False,
                       'default-nameserver': BOOTSTRAP.copy(), 'proxy-server-nameserver': BOOTSTRAP.copy(),
                       'nameserver': doh('日常上网'), 'nameserver-policy': dns_policy(rules)})
