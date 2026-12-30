#!/usr/bin/env python3
import fcntl
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from datetime import datetime
from http.client import HTTPConnection, HTTPException
from ipaddress import IPv4Address
from pathlib import Path
from urllib.request import HTTPRedirectHandler, Request, build_opener

import yaml

BASE = Path(__file__).resolve().parent
HOME = Path(os.getenv('MIHOMO_HOME', '/etc/mihomo')).resolve()
PUBLIC = Path(os.getenv('PAC_ROOT', '/opt/pac')).resolve()
CORE = os.getenv('MIHOMO_BIN', '/usr/local/bin/mihomo')
CONTROLLER_PORT = int(os.getenv('MIHOMO_CONTROLLER_PORT', '9090'))
SERVICE = 'mihomo.service'
POOLS = ('regional', 'priority')
MAX_PROVIDER_BYTES = 8 * 1024 * 1024


class UpdateError(Exception):
    pass


class HTTPSRedirect(HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        if not newurl.startswith('https://'):
            raise UpdateError('Subscription redirect must use HTTPS')
        return super().redirect_request(req, fp, code, msg, headers, newurl)


def fetch(url, cache):
    if not url.startswith('https://'):
        raise UpdateError('Set SUB_URL to an HTTPS subscription')
    request = Request(url, headers={'User-Agent': 'mihomo'})
    try:
        with build_opener(HTTPSRedirect).open(request, timeout=45) as response:
            return response.read(MAX_PROVIDER_BYTES + 1)
    except (OSError, HTTPException):
        if not cache.is_file():
            raise UpdateError('Download failed, no cache') from None
        print('Download failed, validating cached primary provider', file=sys.stderr)
        return read_provider(cache)


def read_provider(path):
    with path.open('rb') as stream:
        return stream.read(MAX_PROVIDER_BYTES + 1)


def provider_nodes(data, label):
    if len(data) > MAX_PROVIDER_BYTES:
        raise UpdateError(f'{label} provider exceeds size limit')
    try:
        document = yaml.safe_load(data)
    except (yaml.YAMLError, RecursionError):
        raise UpdateError(f'Malformed {label} provider') from None
    nodes = document.get('proxies') if isinstance(document, dict) else None
    if not isinstance(nodes, list):
        raise UpdateError(f'Malformed {label} provider')
    names = set()
    for node in nodes:
        if not isinstance(node, dict) or any(
                not isinstance(node.get(key), str) or not node[key].strip()
                for key in ('name', 'type', 'server')):
            raise UpdateError(f'Malformed {label} provider node')
        if node['name'] in names:
            raise UpdateError(f'Duplicate node name in {label} provider')
        names.add(node['name'])
    return nodes


def optional_providers():
    providers = {}
    for pool in POOLS:
        try:
            providers[pool] = read_provider(HOME / 'providers' / (pool + '.yaml'))
        except FileNotFoundError:
            continue
    return providers


def build(data, secret, optional_pools=()):
    nodes = provider_nodes(data, 'primary')
    if not nodes:
        raise UpdateError('Empty primary provider')
    names = [node['name'] for node in nodes]
    cfg = {
        'mixed-port': 7897, 'allow-lan': True, 'bind-address': '*',
        'lan-allowed-ips': ['127.0.0.0/8', '192.168.31.0/24', '10.100.0.0/24'],
        'mode': 'rule', 'log-level': 'warning', 'ipv6': False,
        'external-controller': f'127.0.0.1:{CONTROLLER_PORT}', 'secret': secret,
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
        configure(cfg, optional_pools)
    return yaml.safe_dump(cfg, allow_unicode=True, sort_keys=False).encode()


def validate(work, gateway):
    if gateway:
        for source in HOME.iterdir():
            if source.is_file() and source.suffix.lower() in {'.dat', '.mmdb', '.metadb'}:
                (work / source.name).symlink_to(source)
    if (HOME / 'ui/index.html').is_file():
        (work / 'ui').symlink_to(HOME / 'ui', target_is_directory=True)
    for name in ('config.yaml', 'client-upstream.yaml'):
        try:
            subprocess.run([CORE, '-t', '-d', str(work), '-f', str(work / name)], check=True,
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=60)
        except (OSError, subprocess.SubprocessError):
            raise UpdateError(f'Mihomo rejected staged {name} or could not validate it') from None
    cases = BASE / ('gateway-tests.json' if gateway else 'rule-tests.json')
    try:
        subprocess.run([sys.executable, str(BASE / 'test-rules.py'), '--config',
                        str(work / 'config.yaml'), '--cases', str(cases)], check=True, timeout=30,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    except (OSError, subprocess.SubprocessError):
        raise UpdateError('Staged rule checks failed') from None


def service(*args):
    try:
        result = subprocess.run(['systemctl', *args, SERVICE], check=True, text=True,
                                stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=60)
    except (OSError, subprocess.SubprocessError):
        raise UpdateError(f'Mihomo systemctl {args[0]} failed') from None
    return result.stdout.strip()


def service_status():
    output = service('show', '--property=ActiveState,InvocationID')
    return dict(line.split('=', 1) for line in output.splitlines())


def controller_get(port, secret, path):
    connection = HTTPConnection('127.0.0.1', port, timeout=1)
    try:
        connection.request('GET', path, headers={'Authorization': 'Bearer ' + secret})
        response = connection.getresponse()
        if response.status == 200:
            return json.loads(response.read(2 * MAX_PROVIDER_BYTES))
        return {}
    finally:
        connection.close()


def expected_runtime(config, root):
    provider_names = {}
    for name, entry in config.get('proxy-providers', {}).items():
        data = read_provider(root / entry['path'])
        provider_names[name] = {node['name'] for node in provider_nodes(data, name)}
    groups = {}
    for group in config['proxy-groups']:
        members = set(group.get('proxies', ()))
        for name in group.get('use', ()):
            members.update(provider_names[name])
        groups[group['name']] = members
    match = re.fullmatch(r'127\.0\.0\.1:([0-9]{1,5})', config['external-controller'])
    if not match or not 0 < int(match[1]) <= 65535:
        raise UpdateError('Mihomo readiness requires a loopback IPv4 controller')
    return int(match[1]), config['secret'], groups, provider_names


def dns_ready():
    result = subprocess.run(['dig', '@127.0.0.1', '-p', '1053', 'example.org', 'A',
                             '+time=1', '+tries=1', '+short'], timeout=2, check=True, text=True,
                            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
    for line in result.stdout.splitlines():
        try:
            IPv4Address(line.strip())
            return True
        except ValueError:
            continue
    return False


def wait_ready(expected, old_invocation):
    port, secret, groups, provider_names = expected
    deadline = time.monotonic() + 10
    failed_check = 'new systemd invocation'
    while time.monotonic() < deadline:
        status = service_status()
        invocation = status.get('InvocationID', '')
        if (status.get('ActiveState') == 'active' and re.fullmatch('[0-9a-f]{32}', invocation)
                and invocation not in (old_invocation, '0' * 32)):
            failed_check = 'controller proxy groups and providers'
            try:
                proxies = controller_get(port, secret, '/proxies').get('proxies', {})
                groups_ready = all(name in proxies and members <= set(proxies[name].get('all', ()))
                                   for name, members in groups.items())
                providers_ready = not provider_names
                if groups_ready and provider_names:
                    providers = controller_get(port, secret, '/providers/proxies').get('providers', {})
                    providers_ready = all(
                        name in providers and members == {proxy['name'] for proxy in providers[name]['proxies']}
                        for name, members in provider_names.items())
                if groups_ready and providers_ready:
                    failed_check = 'gateway DNS' if provider_names else 'stable systemd invocation'
                    if (not provider_names or dns_ready()) and service_status() == status:
                        return
            except (OSError, HTTPException, ValueError, TypeError, AttributeError, KeyError,
                    subprocess.SubprocessError):
                pass
        time.sleep(0.25)
    raise UpdateError(f'Mihomo runtime readiness check failed ({failed_check})')


def install(source, path, mode=None):
    with tempfile.TemporaryDirectory(dir=path.parent) as tmp:
        staged = Path(tmp) / path.name
        shutil.copy2(source, staged, follow_symlinks=False)
        if mode is not None:
            staged.chmod(mode)
        staged.replace(path)


def publish(work, cache, optional, gateway):
    releases = BASE / 'releases'
    releases.mkdir(exist_ok=True)
    release = releases / datetime.now().strftime('%Y%m%d-%H%M%S-%f')
    files = [(cache, work / 'providers/subscription.yaml', 0o600),
             (HOME / 'config.yaml', work / 'config.yaml', 0o600),
             (PUBLIC / 'proxy.pac', work / 'proxy.pac', 0o644),
             (PUBLIC / 'client-upstream.yaml', work / 'client-upstream.yaml', 0o644)]
    expected = expected_runtime(yaml.safe_load((work / 'config.yaml').read_bytes()), work)
    status = service_status()
    state = status.get('ActiveState')
    if state not in ('active', 'inactive', 'failed'):
        raise UpdateError('Mihomo is changing state, retry the update')
    previous = Path(tempfile.mkdtemp(prefix='.rollback-', dir=releases))
    changed = []
    rollback_ok = True
    try:
        candidate = previous / 'release'
        candidate.mkdir()
        for dest, source, _ in files:
            shutil.copyfile(source, candidate / dest.name)
        (candidate / 'complete').touch()
        for dest, _, _ in files:
            if dest.exists() or dest.is_symlink():
                shutil.copy2(dest, previous / dest.name, follow_symlinks=False)
        prior_config = None
        if state == 'active':
            # Read the live path so relative symlink targets are resolved in their own directory.
            prior_config = expected_runtime(yaml.safe_load((HOME / 'config.yaml').read_bytes()), HOME)
        if gateway and optional_providers() != optional:
            raise UpdateError('Local provider files changed during validation, retry the update')
        for dest, source, mode in files[:2]:
            changed.append(dest)
            install(source, dest, mode)
        service('restart' if state == 'active' else 'start')
        wait_ready(expected, status.get('InvocationID'))
        for dest, source, mode in files[2:]:
            changed.append(dest)
            install(source, dest, mode)
        candidate.rename(release)
    except BaseException:
        if changed and not release.exists():
            rollback_ok = False
            try:
                # Keep the service from reading a partially restored runtime file set.
                last_invocation = status.get('InvocationID')
                try:
                    last_invocation = service_status().get('InvocationID') or last_invocation
                except UpdateError:
                    pass
                try:
                    service('stop')
                except UpdateError:
                    pass  # Still restore the files if the service manager is unavailable.
                restore_failed = False
                for dest in reversed(changed):
                    backup = previous / dest.name
                    try:
                        if backup.exists() or backup.is_symlink():
                            install(backup, dest)
                        else:
                            dest.unlink(missing_ok=True)
                    except OSError:
                        restore_failed = True
                if restore_failed:
                    raise UpdateError('Could not restore all publication files')
                if state == 'active':
                    service('restart')
                    wait_ready(prior_config, last_invocation)
                elif service_status().get('ActiveState') not in ('inactive', 'failed'):
                    raise UpdateError('Mihomo did not stop after rollback')
                rollback_ok = True
                print('Previous publication restored', file=sys.stderr)
            except Exception:
                raise UpdateError(f'Rollback incomplete; recovery files retained in {previous.name}') from None
        raise
    finally:
        if rollback_ok:
            shutil.rmtree(previous, ignore_errors=True)
    snapshots = sorted(p.parent for p in releases.glob('????????-??????-??????/complete'))
    for old in snapshots[:-5]:
        try:
            shutil.rmtree(old)
        except OSError:
            print('Could not prune an old release', file=sys.stderr)
    print('Published', release.name)


def update():
    secret = os.getenv('CTL_SECRET', '')
    if not re.fullmatch('[0-9a-fA-F]{64}', secret):
        raise UpdateError('Set CTL_SECRET to 32 random bytes in hex')
    if not 0 < CONTROLLER_PORT <= 65535:
        raise UpdateError('Invalid controller port')
    gateway = os.getenv('LAN_PROFILE') == 'gateway'
    cache = HOME / 'providers/subscription.yaml'
    primary = fetch(os.getenv('SUB_URL', ''), cache)
    optional = optional_providers() if gateway else {}
    included = {pool: data for pool, data in optional.items() if provider_nodes(data, pool)}
    config = build(primary, secret, included)
    client = (BASE / 'templates/client-upstream.yaml').read_bytes()
    pac = (BASE / 'templates/proxy.pac').read_bytes()
    if b'FindProxyForURL' not in pac or b'PROXY ' not in pac:
        raise UpdateError('Invalid PAC')
    with tempfile.TemporaryDirectory(prefix='validate-', dir=HOME) as tmp:
        work = Path(tmp)
        (work / 'providers').mkdir()
        (work / 'providers/subscription.yaml').write_bytes(primary)
        for pool, data in included.items():
            (work / 'providers' / (pool + '.yaml')).write_bytes(data)
        (work / 'config.yaml').write_bytes(config)
        (work / 'client-upstream.yaml').write_bytes(client)
        (work / 'proxy.pac').write_bytes(pac)
        validate(work, gateway)
        publish(work, cache, optional, gateway)


def main():
    os.umask(0o077)
    with (HOME / '.subscription-update.lock').open('a') as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise UpdateError('Subscription update already running') from None
        pending = sorted((BASE / 'releases').glob('.rollback-*'))
        if pending:
            raise UpdateError(f'Unresolved publication; inspect recovery files in {pending[0].name}')
        update()


def interrupted(*_):
    raise UpdateError('Subscription update interrupted')


if __name__ == '__main__':
    signal.signal(signal.SIGTERM, interrupted)
    signal.signal(signal.SIGINT, interrupted)
    try:
        main()
    except UpdateError as error:
        raise SystemExit(str(error)) from None
    except Exception as error:
        raise SystemExit('Subscription update failed: ' + type(error).__name__) from None
