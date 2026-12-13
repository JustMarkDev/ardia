import argparse
import http.server
import pathlib
import re
import ssl
import sys
import threading

REPO = 'ardia-browser/ardia'
NAME = re.compile(r'[0-9A-Za-z][0-9A-Za-z._-]{0,127}')
VERSION = re.compile(r'[0-9]+\.[0-9]+\.[0-9]+(-[a-z]+\.[0-9]+)?')
SCENARIO = re.compile(r'[a-z][a-z0-9-]{0,31}')
ASSETS_HOST = 'release-assets.githubusercontent.com'


class Repository:
    def __init__(self, root):
        self.root = root
        self.lock = threading.Lock()
        self.scenario = 'good'

    def current(self):
        with self.lock:
            return self.scenario

    def choose(self, scenario):
        if not SCENARIO.fullmatch(scenario) or not (self.root / scenario).is_dir():
            return False
        with self.lock:
            self.scenario = scenario
        return True

    def latest(self, scenario):
        return (self.root / scenario / 'latest').read_text().strip()


def handler(repository):
    class Handler(http.server.BaseHTTPRequestHandler):
        protocol_version = 'HTTP/1.1'

        def log_message(self, form, *args):
            sys.stderr.write(f'{self.headers.get("Host", "-")} {form % args}\n')

        def send(self, status, body=b'', headers=()):
            self.send_response(status)
            for name, value in headers:
                self.send_header(name, value)
            self.send_header('Content-Length', str(len(body)))
            self.send_header('Cache-Control', 'no-store')
            self.end_headers()
            if self.command != 'HEAD':
                self.wfile.write(body)

        def redirect(self, location):
            self.send(302, headers=(('Location', location),))

        def file(self, path):
            if not path.is_file():
                return self.send(404, b'not found\n')
            self.send(200, path.read_bytes(), (('Content-Type', 'application/octet-stream'),))

        def ardia(self, path):
            if path in ('/rpm/ardia.asc', '/rpm/ardia.repo', '/rpm/ardia-zypper.repo'):
                return self.file(repository.root / path.rsplit('/', 1)[1])
            cpu = 'arm64' if path.startswith('/rpm/stable/aarch64/') else 'x64'
            prefix = 'ardia-rpm-arm64-repodata-' if cpu == 'arm64' else 'ardia-rpm-repodata-'
            path = re.sub(r'^/rpm/stable/(x86_64|aarch64)/', '/rpm/stable/', path)
            match = re.fullmatch(r'/rpm/stable/repodata/(.+)', path)
            if match and NAME.fullmatch(match[1]):
                return self.redirect(f'https://github.com/{REPO}/releases/latest/download/{prefix}{match[1]}')
            match = re.fullmatch(rf'/rpm/stable/Ardia-([^/]+)-linux-{cpu}\.rpm', path)
            if match and VERSION.fullmatch(match[1]):
                return self.redirect(f'https://github.com/{REPO}/releases/download/v{match[1]}/Ardia-{match[1]}-linux-{cpu}.rpm')
            self.send(404, b'not found\n')

        def github(self, path):
            scenario = repository.current()
            match = re.fullmatch(rf'/{REPO}/releases/latest/download/(.+)', path)
            if match and NAME.fullmatch(match[1]):
                return self.redirect(f'https://github.com/{REPO}/releases/download/v{repository.latest(scenario)}/{match[1]}')
            match = re.fullmatch(rf'/{REPO}/releases/download/v([^/]+)/(.+)', path)
            if match and VERSION.fullmatch(match[1]) and NAME.fullmatch(match[2]):
                return self.redirect(f'https://{ASSETS_HOST}/{scenario}/v{match[1]}/{match[2]}')
            self.send(404, b'not found\n')

        def assets(self, path):
            match = re.fullmatch(r'/([^/]+)/v([^/]+)/(.+)', path)
            if match and SCENARIO.fullmatch(match[1]) and VERSION.fullmatch(match[2]) and NAME.fullmatch(match[3]):
                return self.file(repository.root / match[1] / f'v{match[2]}' / match[3])
            self.send(404, b'not found\n')

        def control(self, path):
            match = re.fullmatch(r'/scenario/(.+)', path)
            if match and repository.choose(match[1]):
                return self.send(200, f'{match[1]}\n'.encode())
            self.send(404, b'no such scenario\n')

        def do_GET(self):
            host = self.headers.get('Host', '').split(':')[0]
            path = self.path.split('?', 1)[0]
            routes = {'ardia.dev': self.ardia, 'github.com': self.github, ASSETS_HOST: self.assets, 'control.test': self.control}
            if host not in routes:
                return self.send(421, b'unknown host\n')
            routes[host](path)

        do_HEAD = do_GET

    return Handler


def main():
    parser = argparse.ArgumentParser(description='Serves the .rpm install test its stand-ins for ardia.dev and the GitHub release downloads over HTTPS.')
    parser.add_argument('--root', type=pathlib.Path, required=True)
    parser.add_argument('--cert', required=True)
    parser.add_argument('--key', required=True)
    parser.add_argument('--port', type=int, default=443)
    args = parser.parse_args()
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(args.cert, args.key)
    server = http.server.ThreadingHTTPServer(('', args.port), handler(Repository(args.root)))
    server.socket = context.wrap_socket(server.socket, server_side=True)
    server.serve_forever()


if __name__ == '__main__':
    main()
