#!/usr/bin/env python3
"""Run the real macOS removal helper in an isolated, unprivileged sandbox.

Only identity, file ownership, locking and launchd are mocked; all deletions run
against real temporary files, including a real Unix socket. Never invokes sudo.
"""
from pathlib import Path
import json
import os
import socket
import subprocess
import sys
import tempfile


MOCK = r'''
import json, os, pathlib, sys
name = pathlib.Path(sys.argv[0]).name
args = sys.argv[1:]
state_path = pathlib.Path(os.environ['QA_STATE'])
state = json.loads(state_path.read_text())
if name == 'id':
    assert args in (['-u'], ['-nu', '501'], ['-u', 'qa'])
    print('0' if args == ['-u'] else 'qa' if args[0] == '-nu' else '501')
elif name == 'stat':
    assert args[:2] in (['-f', '%u'], ['-f', '%Lp'])
    path = pathlib.Path(args[-1])
    print('0' if args[1] == '%u' else oct(path.stat().st_mode & 0o7777)[2:])
elif name == 'lockf':
    assert args == ['-s', '-t', '0', '9']
elif name == 'launchctl':
    state.setdefault('calls', []).append(args)
    if args[0] == 'print':
        state_path.write_text(json.dumps(state))
        if not state['loaded']: sys.exit(1)
        print('state = waiting')
    elif args[0] == 'bootout':
        if state.get('fail_bootout'):
            state['fail_bootout'] = False
            state_path.write_text(json.dumps(state)); sys.exit(1)
        state['loaded'] = False
    elif args[0] == 'bootstrap': state['loaded'] = True
    else: raise AssertionError(args)
    state_path.write_text(json.dumps(state))
else: raise AssertionError((name, args))
'''


def main():
    if sys.platform != 'darwin':
        print('SKIP: macOS helper syntax and system tools require macOS.'); return
    helper = Path(__file__).resolve().parents[2] / 'src-tauri/scripts/install-macos-service.sh'
    with tempfile.TemporaryDirectory(prefix='ld-mc-', dir='/tmp') as temporary:
        root = Path(temporary)
        commands = root / 'commands'; commands.mkdir()
        for name in ('id', 'stat', 'launchctl', 'lockf'):
            path = commands / name
            path.write_text(f'#!{sys.executable}\n' + MOCK)
            path.chmod(0o755)
        for scenario in ('complete', 'unknown-files', 'orphaned-logs', 'bootout-failure', 'foreign-log-link'):
            sandbox = root / scenario; sandbox.mkdir()
            activation = sandbox / 'private/var/db/llama-deck-501'
            logs = sandbox / 'private/var/log/llama-deck-501'
            daemons = sandbox / 'Library/LaunchDaemons'
            for folder in (activation, logs, daemons): folder.mkdir(parents=True)
            plist = daemons / 'io.llamadeck.runner.501.plist'
            plist.write_text('<!-- Llama Deck launchd service; UID=501; version=1 -->\n<plist/>\n')
            for filename in ('launchd.log', 'launchd-error.log'): (logs / filename).write_text('runner log\n')
            (activation / 'install.lock').write_text('')
            model = sandbox / 'model.gguf'; model.write_bytes(b'model data')
            settings = sandbox / 'settings.json'; settings.write_bytes(b'settings and credentials')
            before_data = [(path, path.read_bytes(), path.stat().st_mtime_ns) for path in (model, settings)]
            connection = socket.socket(socket.AF_UNIX); connection.bind(str(activation / 'activation.sock')); connection.close()
            loaded = scenario != 'orphaned-logs'
            if not loaded: plist.unlink()
            if scenario == 'unknown-files':
                for folder in (activation, logs): (folder / 'keep-unknown-file').write_bytes(b'preserve')
            if scenario == 'foreign-log-link':
                (logs / 'launchd.log').unlink(); (logs / 'launchd.log').symlink_to(model)
            state = sandbox / 'state.json'
            state.write_text(json.dumps({'loaded': loaded, 'fail_bootout': scenario == 'bootout-failure'}))
            source = helper.read_text().replace('PATH=/usr/sbin:/usr/bin:/sbin:/bin', f'PATH={commands}:/usr/sbin:/usr/bin:/sbin:/bin')
            for prefix in ('/Library/LaunchDaemons', '/private/var/db', '/private/var/log'):
                source = source.replace(prefix, str(sandbox) + prefix)
            for prefix, name in (('/usr/bin/id', 'id'), ('/usr/bin/stat', 'stat'), ('/bin/launchctl', 'launchctl'), ('/usr/bin/lockf', 'lockf')):
                source = source.replace(prefix, str(commands / name))
            script = sandbox / 'remove.sh'; script.write_text(source)
            outcome = subprocess.run(['/bin/bash', str(script), 'remove', '501'], env={**os.environ, 'QA_STATE': str(state)}, capture_output=True, text=True, timeout=15)
            expected = 1 if scenario == 'bootout-failure' else 2 if scenario == 'foreign-log-link' else 0
            assert outcome.returncode == expected, (scenario, outcome.stderr, outcome.stdout)
            for path, data, modified in before_data: assert (path.read_bytes(), path.stat().st_mtime_ns) == (data, modified)
            if expected:
                assert plist.exists() and json.loads(state.read_text())['loaded']
            else:
                assert not plist.exists() and not json.loads(state.read_text())['loaded']
                assert not (activation / 'activation.sock').exists()
                assert not (activation / 'install.lock').exists()
                assert not (logs / 'launchd.log').exists() and not (logs / 'launchd-error.log').exists()
                if scenario == 'unknown-files':
                    assert all((folder / 'keep-unknown-file').read_bytes() == b'preserve' for folder in (activation, logs))
                else: assert not activation.exists() and not logs.exists()
            assert not list(daemons.glob('.llama-deck-*')), 'transaction directory leaked'
            print(f'PASS: {scenario}')


if __name__ == '__main__': main()
