"""Exercise the systemd ExecStart script with isolated HTTP, core and service fixtures."""
import fcntl
from http.client import HTTPConnection
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import secrets
import shutil
import socket
from socketserver import BaseRequestHandler, UDPServer
import ssl
import stat
import subprocess
import sys
import tempfile
from threading import Thread

import yaml


def provider(name):
    return yaml.safe_dump({'proxies': [dict(name=name, type='socks5', server='127.0.0.1', port=1080)]}).encode()


def record(root, message):
    with (root / 'events').open('a') as event_log:
        print(message, file=event_log)


def fixture_command(command, args):
    root = Path(os.environ['FIXTURE_ROOT'])
    home = Path(os.environ['MIHOMO_HOME'])
    runtime = root / 'runtime.json'
    fault = os.environ.get('FIXTURE_FAULT')
    if command == 'systemctl' and 'REAL_SERVICE_PORT' in os.environ:
        connection = HTTPConnection('127.0.0.1', int(os.environ['REAL_SERVICE_PORT']), timeout=8)
        try:
            connection.request('POST', '/' + args[0])
            response = connection.getresponse()
            sys.stdout.buffer.write(response.read())
            return int(response.status != 200)
        finally:
            connection.close()
    if command == 'mihomo-test':
        assert args[0] == '-t' and args[1] == '-d' and args[3] == '-f'
        work, path = Path(args[2]), Path(args[4])
        assert work.parent == home and work.name.startswith('validate-') and path.parent == work
        cfg = yaml.safe_load(path.read_bytes())
        for entry in cfg.get('proxy-providers', {}).values():
            source = work / entry['path']
            assert source.is_file() and not source.is_symlink()
            assert yaml.safe_load(source.read_bytes())['proxies']
        record(root, f'validate:{path.name}')
        if fault == 'client-syntax' and path.name == 'client-upstream.yaml':
            return 1
        return 0
    state = json.loads(runtime.read_text())
    if command == 'dig':
        assert args == ['@127.0.0.1', '-p', '1053', 'example.org', 'A', '+time=1', '+tries=1', '+short']
        if state['primary'] == 'dns-failure':
            return 1
        record(root, f'dns:{state["primary"]}')
        print('192.0.2.1')
        return 0
    assert command == 'systemctl' and args[-1] == 'mihomo.service'
    action = args[0]
    if action == 'show':
        assert args[1] == '--property=ActiveState,InvocationID'
        print(f'ActiveState={state["state"]}\nInvocationID={state.get("invocation", "")}')
        return 0
    if action == 'stop':
        record(root, 'stop')
        runtime.write_text(json.dumps({'state': 'inactive'}))
        return 0
    assert action in ('start', 'restart')
    cfg = yaml.safe_load((home / 'config.yaml').read_bytes())
    primary = yaml.safe_load((home / 'providers/subscription.yaml').read_bytes())['proxies'][0]['name']
    record(root, f'{action}:{primary}')
    if primary == 'start-failure':
        runtime.write_text(json.dumps({'state': 'failed'}))
        return 1
    if primary == 'stale-invocation':
        return 0
    providers = {name: yaml.safe_load((home / entry['path']).read_bytes())['proxies']
                 for name, entry in cfg.get('proxy-providers', {}).items()}
    if primary == 'provider-failure':
        providers['primary'] = [dict(name='old-primary')]
    runtime.write_text(json.dumps({'state': 'active', 'invocation': secrets.token_hex(16),
                                   'config': cfg, 'primary': primary, 'providers': providers}))
    return 0


class QuietHandler(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def reply(self, status, body=b''):
        self.send_response(status)
        self.send_header('Content-Length', str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def controller_handler(root):
    class Controller(QuietHandler):
        def do_GET(self):
            state = json.loads((root / 'runtime.json').read_text())
            if state['state'] != 'active':
                self.reply(503)
                return
            config = state['config']
            if self.headers.get('Authorization') != f'Bearer {config["secret"]}':
                self.reply(401)
                return
            if self.path == '/proxies':
                body = {'proxies': {
                    group['name']: {'all': group.get('proxies', []) + [
                        node['name'] for pool in group.get('use', []) for node in state['providers'][pool]]}
                    for group in config['proxy-groups']}}
            elif self.path == '/providers/proxies':
                body = {'providers': {name: {'proxies': nodes} for name, nodes in state['providers'].items()}}
            else:
                self.reply(404)
                return
            record(root, f'controller:{self.path}:{state["primary"]}')
            self.reply(200, json.dumps(body).encode())
    return Controller


def subscription_handler(root):
    class Subscription(QuietHandler):
        def do_GET(self):
            data = (root / 'response').read_bytes()
            if data == b'HTTP failure':
                self.reply(503)
            else:
                self.reply(200, data)
    return Subscription


class FixtureDNS(BaseRequestHandler):
    def handle(self):
        query, listener = self.request
        # Mihomo queries this upstream with one ordinary A question and may append EDNS.
        end = query.index(b'\0', 12) + 5
        header = query[:2] + bytes.fromhex('81800001000100000000')
        answer = bytes.fromhex('c00c00010001000000010004c0000201')
        listener.sendto(header + query[12:end] + answer, self.client_address)


def real_service(root, core, home, dns_port):
    class Service(QuietHandler):
        def do_POST(self):
            runtime = self.server
            if self.path == '/show':
                active = runtime.process is not None and runtime.process.poll() is None
                state = 'active' if active else 'inactive'
                invocation = runtime.invocation if active else ''
                self.reply(200, f'ActiveState={state}\nInvocationID={invocation}\n'.encode())
                return
            if runtime.process is not None:
                runtime.process.terminate()
                runtime.process.wait(timeout=5)
                runtime.process = None
            if self.path == '/stop':
                self.reply(200)
                return
            assert self.path in ('/start', '/restart')
            config = yaml.safe_load((home / 'config.yaml').read_bytes())
            name = yaml.safe_load((home / 'providers/subscription.yaml').read_bytes())['proxies'][0]['name']
            # Keep the actual provider and group config. Confine network and DNS to the fixture.
            config['tun']['enable'] = False
            config.pop('interface-name')
            config.pop('mixed-port')
            for group in config['proxy-groups']:
                group['lazy'] = True
            config['dns']['nameserver-policy'] = {}
            config['dns']['nameserver'] = [f'127.0.0.1:{dns_port}']
            if name == 'real-dns-failure':
                config['dns']['enable'] = False
            path = home / 'fixture-runtime.yaml'
            path.write_text(yaml.safe_dump(config, allow_unicode=True))
            with (root / 'core.log').open('ab') as log:
                runtime.process = subprocess.Popen([core, '-d', str(home), '-f', str(path)],
                                                   stdout=log, stderr=log)
            runtime.invocation = secrets.token_hex(16)
            record(root, f'core:{name}:{runtime.process.pid}')
            self.reply(200)
    return Service


def verify_real_core(root, home, public, install, entry, env, core, data_dir):
    for name in ['Country.mmdb', 'geoip.dat', 'geosite.dat']:
        (home / name).symlink_to(Path(data_dir).resolve() / name)
    for kind in (socket.SOCK_STREAM, socket.SOCK_DGRAM):
        with socket.socket(socket.AF_INET, kind) as probe:
            probe.bind(('127.0.0.1', 1053))
    with socket.socket() as controller_probe:
        controller_probe.bind(('127.0.0.1', 0))
        controller_port = controller_probe.getsockname()[1]
    with (UDPServer(('127.0.0.1', 0), FixtureDNS) as dns,
          ThreadingHTTPServer(('127.0.0.1', 0), real_service(root, core, home, dns.server_address[1])) as service):
        service.process = None
        servers = (dns, service)
        threads = [Thread(target=server.serve_forever, daemon=True) for server in servers]
        for thread in threads:
            thread.start()
        (Path(env['PATH'].split(os.pathsep)[0]) / 'dig').unlink()
        env = dict(env, LAN_PROFILE='gateway', MIHOMO_BIN=core, MIHOMO_CONTROLLER_PORT=str(controller_port),
                   REAL_SERVICE_PORT=str(service.server_port))
        cache = home / 'providers/subscription.yaml'
        live = (cache, home / 'config.yaml', public / 'proxy.pac', public / 'client-upstream.yaml')
        releases = install / 'releases'
        try:
            def run(name):
                (root / 'response').write_bytes(provider(name))
                return subprocess.run([str(install / entry)], cwd=root, env=env, timeout=45,
                                      text=True, capture_output=True)

            for name in ('real-first', 'real-replacement'):
                result = run(name)
                assert result.returncode == 0 and 'Published ' in result.stdout, result.stderr
            before = [path.read_bytes() for path in live]
            snapshots = set(releases.iterdir())
            result = run('real-dns-failure')
            assert result.returncode != 0 and 'readiness check failed (gateway DNS)' in result.stderr, result.stderr
            assert 'Previous publication restored' in result.stderr, result.stderr
            assert [path.read_bytes() for path in live] == before and set(releases.iterdir()) == snapshots
            events = [line.split(':')[1:] for line in (root / 'events').read_text().splitlines()
                      if line.startswith('core:')]
            assert [name for name, _ in events] == [
                'real-first', 'real-replacement', 'real-dns-failure', 'real-replacement']
            assert len({pid for _, pid in events}) == 4
        finally:
            for server in servers:
                server.shutdown()
            for thread in threads:
                thread.join()
            if service.process is not None and service.process.poll() is None:
                service.process.terminate()
                service.process.wait(timeout=5)
    print('Mihomo gateway: fresh processes, live groups/providers, DNS response and DNS rollback OK')


def check_publication(server, core=None, data_dir=None):
    unit = (server / 'systemd/mihomo-update.service').read_text()
    entry = Path(next(line.split('=', 1)[1] for line in unit.splitlines() if line.startswith('ExecStart=')))
    assert entry == Path('/opt/mihomo-migrate/update.sh')
    with tempfile.TemporaryDirectory() as temp:
        root = Path(temp)
        install = root / 'opt/mihomo-migrate'
        home, public, bin_dir = root / 'home', root / 'pac', root / 'bin'
        for path in (home / 'providers', public, bin_dir):
            path.mkdir(parents=True)
        install.mkdir(parents=True)
        (install / 'templates').mkdir()
        for name in ('update.sh', 'gen-config.py', 'test-rules.py', 'rule-tests.json', 'gateway_profile.py',
                     'policy.json', 'gateway-tests.json', 'templates/proxy.pac', 'templates/client-upstream.yaml'):
            shutil.copy2(server / name, install / name)
        (root / 'runtime.json').write_text(json.dumps({'state': 'inactive'}))
        (root / 'events').touch()
        for name in ('systemctl', 'mihomo-test', 'dig'):
            wrapper = bin_dir / name
            wrapper.write_text('#!/bin/sh\nexec "$PYTHON" -B "$PUBLICATION_FIXTURE" "$0" "$@"\n')
            wrapper.chmod(0o755)
        cert, key = root / 'cert.pem', root / 'key.pem'
        subprocess.run(['openssl', 'req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-days', '1',
                        '-subj', '/CN=localhost', '-keyout', str(key), '-out', str(cert)], check=True,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        with (ThreadingHTTPServer(('127.0.0.1', 0), subscription_handler(root)) as source,
              ThreadingHTTPServer(('127.0.0.1', 0), controller_handler(root)) as controller):
            tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
            tls.load_cert_chain(cert, key)
            source.socket = tls.wrap_socket(source.socket, server_side=True)
            servers = (source, controller)
            threads = [Thread(target=httpd.serve_forever, daemon=True) for httpd in servers]
            for thread in threads:
                thread.start()
            env = dict(os.environ, PYTHON=sys.executable, PUBLICATION_FIXTURE=str(Path(__file__).resolve()),
                       PATH=str(bin_dir) + os.pathsep + os.environ['PATH'], FIXTURE_ROOT=str(root),
                       MIHOMO_HOME=str(home), PAC_ROOT=str(public), MIHOMO_BIN=str(bin_dir / 'mihomo-test'),
                       MIHOMO_CONTROLLER_PORT=str(controller.server_port), LAN_PROFILE='basic',
                       SUB_URL=f'https://localhost:{source.server_port}/subscription', CTL_SECRET=secrets.token_hex(32),
                       SSL_CERT_FILE=str(cert), no_proxy='localhost,127.0.0.1')
            try:
                verify_updates(root, home, public, install, entry.name, env)
                if core:
                    verify_real_core(root, home, public, install, entry.name, env, str(Path(core).resolve()), data_dir)
            finally:
                for httpd in servers:
                    httpd.shutdown()
                for thread in threads:
                    thread.join()
    print('Subscription publication, rollback and lock OK')


def verify_updates(root, home, public, install, entry, env):
    cache = home / 'providers/subscription.yaml'
    config = home / 'config.yaml'
    pac = public / 'proxy.pac'
    client = public / 'client-upstream.yaml'
    live = (cache, config, pac, client)
    release_root = install / 'releases'

    def run(data, error=None, **overrides):
        (root / 'response').write_bytes(data)
        result = subprocess.run([str(install / entry)], cwd=root, env=dict(env, **overrides), timeout=30,
                                text=True, capture_output=True)
        if error is None:
            assert result.returncode == 0 and 'Published ' in result.stdout, result.stderr
        else:
            assert result.returncode != 0 and error in result.stderr, (result.stdout, result.stderr)
        return result.stderr

    def snapshot():
        return {path: (path.read_bytes(), stat.S_IMODE(path.stat().st_mode)) for path in live}

    def releases():
        return {path.name for path in release_root.iterdir()}

    def events():
        return (root / 'events').read_text().splitlines()

    run(provider('start-failure'), 'Mihomo systemctl start failed')
    assert all(not path.exists() for path in live) and not releases()
    assert json.loads((root / 'runtime.json').read_text())['state'] == 'inactive'
    run(provider('initial'))
    assert cache.read_bytes() == provider('initial') and len(releases()) == 1
    assert [mode for _, mode in snapshot().values()] == [0o600, 0o600, 0o644, 0o644]
    run(b'HTTP failure')
    assert cache.read_bytes() == provider('initial') and len(releases()) == 2

    # Both public template candidates differ, making accidental early publication observable.
    for name, comment in ((pac.name, b'//'), (client.name, b'#')):
        template = install / 'templates' / name
        template.write_bytes(template.read_bytes() + b'\n' + comment + b' fixture version two\n')
    before, existing = snapshot(), releases()
    event_count = len(events())
    for data, error in [(b'', 'Malformed primary provider'), (b'proxies: [', 'Malformed primary provider'),
                        (b'proxies: []', 'Empty primary provider'),
                        (b'proxies: [null]', 'Malformed primary provider node')]:
        run(data, error)
    run(provider('rejected'), 'Mihomo rejected staged client-upstream.yaml', FIXTURE_FAULT='client-syntax')
    cases = install / 'rule-tests.json'
    valid_cases = cases.read_bytes()
    cases.write_bytes(b'not JSON')
    run(provider('rejected'), 'Staged rule checks failed')
    cases.write_bytes(valid_cases)
    with (home / '.subscription-update.lock').open('a') as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        run(provider('contender'), 'Subscription update already running')
    pending = release_root / '.rollback-injected'
    pending.mkdir()
    run(provider('contender'), 'Unresolved publication')
    pending.rmdir()
    assert snapshot() == before and releases() == existing
    assert not any(event.startswith(('start:', 'restart:', 'stop')) for event in events()[event_count:])

    error = run(provider('stale-invocation'), 'readiness check failed (new systemd invocation)')
    assert 'Previous publication restored' in error and snapshot() == before and releases() == existing
    assert events()[-4:] == ['restart:stale-invocation', 'stop', 'restart:initial', 'controller:/proxies:initial']

    regional = home / 'providers/regional.yaml'
    priority = home / 'providers/priority.yaml'
    regional.write_bytes(b'proxies: []\n')
    priority.write_bytes(provider('priority-node'))
    run(provider('gateway-primary'), LAN_PROFILE='gateway')
    groups = {g['name']: g for g in yaml.safe_load(config.read_bytes())['proxy-groups']}
    assert groups['AI-Gemini-AWS']['use'] == ['primary'] and groups['AI-Google-Seoul']['use'] == ['priority']
    assert groups['WebRTC']['use'] == ['primary', 'priority']
    assert regional.read_bytes() == b'proxies: []\n' and priority.read_bytes() == provider('priority-node')
    assert events()[-1] == 'dns:gateway-primary'
    before, existing = snapshot(), releases()
    regional.write_bytes(b'proxies: null\n')
    run(provider('rejected'), 'Malformed regional provider', LAN_PROFILE='gateway')
    assert snapshot() == before and releases() == existing
    regional.write_bytes(b'proxies: []\n')
    for failure, check in [('provider-failure', 'controller proxy groups and providers'),
                           ('dns-failure', 'gateway DNS')]:
        error = run(provider(failure), f'readiness check failed ({check})', LAN_PROFILE='gateway')
        assert 'Previous publication restored' in error and snapshot() == before and releases() == existing
        assert events()[-5:] == ['stop', 'restart:gateway-primary', 'controller:/proxies:gateway-primary',
                                 'controller:/providers/proxies:gateway-primary', 'dns:gateway-primary']
        assert json.loads((root / 'runtime.json').read_text())['primary'] == 'gateway-primary'
    assert not list(home.glob('validate-*'))


if __name__ == '__main__':
    raise SystemExit(fixture_command(Path(sys.argv[1]).name, sys.argv[2:]))
