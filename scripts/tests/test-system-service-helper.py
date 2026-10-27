#!/usr/bin/env python3
"""Exercise the privileged integration and boot-only helper in a private sandbox.

Every OS mutation/systemd command is replaced with a sandbox-checking mock. The
real helper's fixed paths and PATH are rewritten explicitly before execution;
this test never calls sudo, pkexec, a real systemctl, or writes system files.
"""
from __future__ import annotations

import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import textwrap
import xml.etree.ElementTree as ET

REPOSITORY = Path(__file__).resolve().parents[2]
HELPER = REPOSITORY / "src-tauri/scripts/install-system-service.sh"
MARKER = "# Llama Deck managed service; UID=501\n"
INTEGRATION = "# Llama Deck service integration; UID=501; version=2"
PREVIOUS_UNIT = MARKER + "[Service]\nUser=501\nExecStart=/old/binary\n[Install]\nWantedBy=multi-user.target\n"
MOCK = r'''
import json, os, pathlib, shutil, sys, tempfile
sandbox = pathlib.Path(os.environ["QA_SANDBOX"]).resolve()
state_path = pathlib.Path(os.environ["QA_STATE"])
name = pathlib.Path(sys.argv[0]).name
args = sys.argv[1:]
state = json.loads(state_path.read_text())

def save(): state_path.write_text(json.dumps(state))
def inside(value):
    path = pathlib.Path(value)
    assert path.is_absolute(), (name, "relative path", value)
    # Do not resolve the final component: mocks must safely remove a symlink,
    # while reads/writes explicitly reject one before following it.
    assert path.parent.resolve().is_relative_to(sandbox) or path == sandbox, (name, "escaped sandbox", value)
    return path

def operands(values):
    return [inside(value) for value in values if value != "--" and not value.startswith("-")]

def mutated(operation, path):
    state.setdefault("mutations", []).append([operation, str(path)])
    save()

def fail_once(label):
    if state.get("fail") == label and not state.get("failed_once"):
        state["failed_once"] = True; save(); sys.exit(1)

if name == "id":
    assert args == ["-u"]; print(0)
elif name == "getent":
    assert args == ["passwd", "501"]
    print("qa:x:501:20:qa:/fake/home:/bin/bash")
elif name == "stat":
    assert args[:2] in (["-c", "%u"], ["-c", "%a"])
    path = pathlib.Path(args[-1]); assert path.is_absolute()
    assert path.resolve().is_relative_to(sandbox) or sandbox.is_relative_to(path.resolve()), (name, path)
    if args[1] == "%u": print(501 if path.name == "data" or path.name == state.get("unowned") else 0)
    else: print(oct(path.stat().st_mode & 0o7777)[2:])
elif name == "flock":
    assert args == ["-n", "9"]
elif name == "realpath":
    assert args[:2] == ["-e", "--"]; path = inside(args[-1]); assert path.exists(); print(path.resolve())
elif name == "install":
    paths = []; directory = False; mode = None; index = 0
    while index < len(args):
        value = args[index]
        if value == "-d": directory = True; index += 1
        elif value in ("-o", "-g", "-m"):
            if value == "-m": mode = int(args[index + 1], 8)
            else: assert args[index + 1] == "root"
            index += 2
        elif value == "--": index += 1
        else: paths.append(inside(value)); index += 1
    if directory:
        for path in paths:
            assert not path.is_symlink(); path.mkdir(parents=True, exist_ok=True); path.chmod(mode or 0o755)
    else:
        assert len(paths) == 2; assert not paths[1].is_symlink()
        if paths[1].parent.name == "policies": fail_once("install-policy")
        shutil.copyfile(paths[0], paths[1]); paths[1].chmod(mode or 0o644)
        mutated("install", paths[1])
elif name == "cp":
    assert args[:2] == ["-p", "--"]; source, destination = operands(args[2:])
    assert not source.is_symlink() and not destination.is_symlink(); shutil.copy2(source, destination); mutated("cp", destination)
elif name == "mv":
    assert args[:2] == ["-f", "--"]; source, destination = operands(args[2:])
    assert not source.is_symlink() and not destination.is_symlink(); source.replace(destination); mutated("mv", destination)
    if destination.parent.name == "policies": fail_once("move-policy")
elif name == "rm":
    assert args[0] in ("-f", "-rf") and args[1] == "--"
    for path in operands(args[2:]):
        if path.is_dir() and not path.is_symlink(): assert args[0] == "-rf"; shutil.rmtree(path)
        else: path.unlink(missing_ok=True)
        mutated("rm", path)
        if path.name == "io.llamadeck.service.boot-501.policy": fail_once("remove-policy")
elif name == "rmdir":
    assert args[0] == "--"
    for path in operands(args[1:]):
        try: path.rmdir()
        except OSError: sys.exit(1)
        mutated("rmdir", path)
elif name == "mktemp":
    assert args[0] == "-d" and len(args) == 2; template = inside(args[1]); assert template.name.endswith("XXXXXX")
    print(tempfile.mkdtemp(prefix=template.name[:-6], dir=template.parent))
elif name == "cmp":
    assert args[:2] == ["-s", "--"]; first, second = operands(args[2:]); sys.exit(0 if first.read_bytes() == second.read_bytes() else 1)
elif name == "timeout":
    assert args[:3] == ["--signal=TERM", "--kill-after=5s", "45s"]
    systemctl = sandbox / "commands/systemctl"; assert args[3] == str(systemctl)
    os.environ["QA_BOUNDED_SYSTEMCTL"] = "true"
    os.execv(str(systemctl), [str(systemctl), *args[4:]])
elif name == "systemctl":
    assert os.environ.get("QA_BOUNDED_SYSTEMCTL") == "true"
    operation = args[0]; unit = state_path.parent / "units/llama-deck-501.service"; exists = unit.exists()
    assert args[-1] == "llama-deck-501.service" or args == ["daemon-reload"] or args == ["show", "--property=Version", "--value"], args
    state.setdefault("calls", []).append(args)
    if operation == "show":
        prop = next(value.split("=", 1)[1] for value in args if value.startswith("--property="))
        print({"Version": "259", "FragmentPath": str(unit) if exists else "", "LoadState": "loaded" if exists else "not-found"}.get(prop, "")); save(); sys.exit(0)
    if operation in ("is-enabled", "is-active"):
        if state.get("fail") == operation + "-timeout" and not state.get("failed_once"):
            state["failed_once"] = True; save(); sys.exit(124)
        if operation == "is-enabled":
            enabled = state.get("enabled", "disabled") if exists else "not-found"
            if "--quiet" not in args: print(enabled)
            save(); sys.exit(0 if enabled.startswith("enabled") else 1)
        save(); sys.exit(0 if state.get("active") else 3)
    if operation == "daemon-reload": pass
    elif operation in ("enable", "disable"):
        persistent = inside(state_path.parent / "links/persistent/llama-deck-501.service")
        runtime = inside(state_path.parent / "links/runtime/llama-deck-501.service")
        link = runtime if "--runtime" in args else persistent
        if operation == "enable":
            if not link.is_symlink(): link.symlink_to(unit)
        else: link.unlink(missing_ok=True)
        state["enabled"] = "enabled" if persistent.is_symlink() else "enabled-runtime" if runtime.is_symlink() else "disabled"
    elif operation == "stop":
        assert state.get("removing"), ("prepare/boot helper must never stop a service", args)
        state["active"] = False
    elif operation == "start":
        assert state.get("removing") and state.get("failed_once") and state.get("removal_was_active"), ("only rollback may restart a previously active unit", args)
        state["active"] = True
    else: raise AssertionError(("Unexpected service mutation", args))
    if state.get("rollback_fail") and state.get("failed_once") and operation == "disable": save(); sys.exit(1)
    save(); fail_once(operation)
else: raise AssertionError(("Unexpected mock", name, args))
'''


def exercise(sandbox: Path) -> list[dict]:
    commands = sandbox / "commands"
    commands.mkdir()
    for name in ("id", "getent", "stat", "flock", "realpath", "install", "cp", "mv", "rm", "rmdir", "mktemp", "cmp", "systemctl", "timeout"):
        command = commands / name
        command.write_text(f"#!{sys.executable}\n" + textwrap.dedent(MOCK))
        command.chmod(0o755)
    source = HELPER.read_text()
    assert source.startswith("#!/bin/bash\n")
    assert "PATH=/usr/sbin:/usr/bin:/sbin:/bin" in source
    assert "/usr/bin/systemctl" in source and "/usr/bin/timeout" in source
    results: list[dict] = []

    class Scenario:
        def __init__(self, name, *, previous=False, enabled="disabled", active=False, fail=None, collision=None, symlink=False, writable=False):
            self.name = name
            self.directory = sandbox / name
            self.directory.mkdir()
            for folder in ("units", "helpers", "policies", "rules", "data", "resources"):
                (self.directory / folder).mkdir()
            # A protected PolicyKit rule directory is normal on Ubuntu.
            (self.directory / "rules").chmod(0o750)
            self.executable = self.directory / "app"
            self.executable.write_text("#!/bin/sh\nexit 0\n")
            self.executable.chmod(0o755)
            self.unit = self.directory / "units/llama-deck-501.service"
            self.boot = self.directory / "helpers/boot-501"
            self.policy = self.directory / "policies/io.llamadeck.service.boot-501.policy"
            self.rule = self.directory / "rules/49-llama-deck-501.rules"
            self.paths = (self.unit, self.boot, self.policy, self.rule)
            if previous:
                self.unit.write_text(PREVIOUS_UNIT)
                self.unit.chmod(0o666 if writable else 0o644)
            if collision is not None:
                self.paths[collision].write_text("unrelated integration\n")
            if symlink:
                target = self.directory / "unrelated.service"
                target.write_text("keep me\n")
                self.unit.symlink_to(target)
            self.persistent_link = self.directory / "links/persistent/llama-deck-501.service"
            self.runtime_link = self.directory / "links/runtime/llama-deck-501.service"
            for link in (self.persistent_link, self.runtime_link): link.parent.mkdir(parents=True)
            if enabled == "enabled": self.persistent_link.symlink_to(self.unit)
            elif enabled == "enabled-runtime": self.runtime_link.symlink_to(self.unit)
            self.state = self.directory / "state.json"
            self.state.write_text(json.dumps({"enabled": enabled, "active": active, "fail": fail}))
            copied = source.replace("PATH=/usr/sbin:/usr/bin:/sbin:/bin", f"PATH={commands}:/usr/bin:/bin")
            for old, new in (("/etc/systemd/system", "units"), ("/usr/local/libexec/llama-deck", "helpers"), ("/usr/share/polkit-1/actions", "policies"), ("/etc/polkit-1/rules.d", "rules"), ("/run/llama-deck", "locks")):
                copied = copied.replace(old, str(self.directory / new))
            for command in ("systemctl", "timeout"):
                copied = copied.replace(f"/usr/bin/{command}", str(commands / command))
            assert not re.search(r"/(?:etc/systemd|etc/polkit|usr/local/libexec|usr/share/polkit|run/llama-deck|usr/bin/systemctl|usr/bin/timeout)", copied)
            self.helper = self.directory / "prepare.sh"
            self.helper.write_text(copied)
            self.environment = {**os.environ, "PATH": str(commands) + ":" + os.environ["PATH"], "HOME": str(self.directory), "PKEXEC_UID": "501", "QA_STATE": str(self.state), "QA_SANDBOX": str(sandbox)}

        def snapshot(self):
            return {str(path): (path.read_bytes(), path.stat().st_mode & 0o7777, path.stat().st_mtime_ns) for path in self.paths if path.exists() and not path.is_symlink()}

        def run(self, *, operation="prepare", boot=False, requesting_uid="501", arguments=None, expected=0):
            path = self.boot if boot else self.helper
            argv = arguments if arguments is not None else ([operation] if boot else [operation, "501"] if operation == "remove" else [operation, "501", str(self.executable), str(self.directory / "resources"), str(self.directory / "data")])
            if not boot:
                state = json.loads(self.state.read_text())
                state.update(removing=operation == "remove", removal_was_active=state.get("active", False))
                self.state.write_text(json.dumps(state))
            outcome = subprocess.run(["bash", str(path), *argv], env={**self.environment, "PKEXEC_UID": requesting_uid}, capture_output=True, text=True, timeout=60)
            final = json.loads(self.state.read_text())
            assert outcome.returncode == expected, (self.name, outcome.returncode, outcome.stderr, final)
            assert not list((self.directory / "units").glob(".llama-deck-change.*")), (self.name, "leaked transaction")
            assert not list(self.directory.rglob("*.llama-deck-stage-*")), (self.name, "leaked stage")
            results.append({"scenario": self.name + ("-boot-" + operation if boot else "-" + operation), "exit": outcome.returncode, "passed": True})
            return final

        def set_state(self, **values):
            state = json.loads(self.state.read_text())
            state.update(values)
            if "enabled" in values:
                for link in (self.persistent_link, self.runtime_link): link.unlink(missing_ok=True)
                if values["enabled"] == "enabled": self.persistent_link.symlink_to(self.unit)
                elif values["enabled"] == "enabled-runtime": self.runtime_link.symlink_to(self.unit)
            self.state.write_text(json.dumps(state))

    for label, previous, enabled, active in (("prepare-new", False, "disabled", False), ("prepare-migrate-stopped", True, "disabled", False), ("prepare-migrate-active", True, "enabled", True), ("prepare-runtime-enabled", True, "enabled-runtime", True)):
        item = Scenario(label, previous=previous, enabled=enabled, active=active)
        final = item.run()
        assert final["enabled"] == enabled and final["active"] == active
        assert all(path.exists() for path in item.paths)
        assert item.unit.read_text().startswith(MARKER + INTEGRATION)
        assert item.boot.stat().st_mode & 0o777 == 0o755
        snapshot = item.snapshot()
        item.set_state(calls=[], mutations=[])
        final = item.run()
        assert item.snapshot() == snapshot
        assert not any(call[0] == "daemon-reload" for call in final["calls"])
        assert not any(mutation[0] in ("install", "mv") for mutation in final["mutations"])

    # Execute the actual emitted JS rule against independent adversarial subjects
    # and action details, rather than only checking for matching strings.
    configured = item
    rule = configured.rule.read_text()
    assert rule.startswith("// " + INTEGRATION)
    js = r'''
const fs = require('fs'), vm = require('vm');
let rule;
vm.runInNewContext(fs.readFileSync(process.argv[1], 'utf8'), {polkit:{addRule:r=>rule=r,Result:{YES:'yes'}}});
const unit='llama-deck-501.service', program=process.argv[2];
const ask=(id,user,details)=>rule({id,lookup:key=>details[key]},{user});
for(const verb of ['start','stop']) if(ask('org.freedesktop.systemd1.manage-units','qa',{unit,verb})!=='yes') throw Error('denied owner runtime');
for(const verb of ['restart','reload','kill','set-property','enable','disable']) if(ask('org.freedesktop.systemd1.manage-units','qa',{unit,verb})!==undefined) throw Error('broad runtime verb');
for(const other of ['llama-deck-502.service','sshd.service','llama-deck-501.service extra']) if(ask('org.freedesktop.systemd1.manage-units','qa',{unit:other,verb:'start'})!==undefined) throw Error('other unit allowed');
if(ask('org.freedesktop.systemd1.manage-unit-files','qa',{unit,verb:'enable'})!==undefined) throw Error('broad unit-files permission');
if(ask('org.freedesktop.systemd1.manage-units','another',{unit,verb:'start'})!==undefined) throw Error('other user allowed');
if(ask('io.llamadeck.service.boot-501','qa',{program})!=='yes') throw Error('owner boot denied');
if(ask('io.llamadeck.service.boot-501','qa',{program:'/bin/bash'})!==undefined) throw Error('arbitrary helper allowed');
if(ask('io.llamadeck.service.boot-502','qa',{program})!==undefined) throw Error('other boot action allowed');
if(ask('io.llamadeck.service.boot-501','another',{program})!==undefined) throw Error('other boot user allowed');
'''
    subprocess.run(["node", "-e", js, str(configured.rule), str(configured.boot)], check=True, timeout=10)
    policy = ET.fromstring(configured.policy.read_text())
    action = policy.find("action")
    assert action is not None and action.attrib["id"] == "io.llamadeck.service.boot-501"
    assert {child.text for child in action.find("defaults")} == {"no"}
    assert action.find("annotate").text == str(configured.boot)
    results.append({"scenario": "scoped-polkit-rule-and-deny-default-policy", "passed": True})

    for previous in (False, True):
        for failure in ("daemon-reload", "install-policy", "move-policy"):
            item = Scenario(f"prepare-rollback-{previous}-{failure}", previous=previous, enabled="enabled" if previous else "disabled", active=previous, fail=failure)
            item.run(expected=1)
            assert item.unit.exists() == previous
            if previous: assert item.unit.read_text() == PREVIOUS_UNIT
            assert not any(path.exists() for path in item.paths[1:])
            final = json.loads(item.state.read_text())
            assert final["enabled"] == ("enabled" if previous else "disabled") and final["active"] == previous

    item = Scenario("prepare-full-installation-rollback", previous=True, enabled="enabled", active=True)
    item.run()
    for path in item.paths:
        with path.open("a") as stream:
            stream.write("\n<!-- prior marker -->\n" if path == item.policy else "\n# prior marker\n")
    snapshot = item.snapshot()
    item.set_state(fail="move-policy", failed_once=False)
    item.run(expected=1)
    assert item.snapshot() == snapshot

    for failure in ("is-enabled-timeout", "is-active-timeout"):
        item = Scenario("prepare-" + failure, previous=True, enabled="enabled", active=True, fail=failure)
        item.run(expected=1)
        assert item.unit.read_text() == PREVIOUS_UNIT
        assert not any(path.exists() for path in item.paths[1:])
    for index in range(4):
        item = Scenario(f"reject-collision-{index}", collision=index)
        item.run(expected=2)
        assert not json.loads(item.state.read_text()).get("calls")
    for label, options in (("reject-symlink", {"symlink": True}), ("reject-writable-unit", {"previous": True, "writable": True})):
        item = Scenario(label, **options)
        item.run(expected=2)
    item = Scenario("reject-unowned-unit", previous=True)
    item.set_state(unowned=item.unit.name)
    item.run(expected=2)
    for mode in ("start", "stop", "enable", "disable", "prepare another.service"):
        item = Scenario("reject-mode-" + mode.replace(" ", "-"))
        item.run(operation=mode, expected=2)
    item = Scenario("reject-installer-foreign-uid")
    item.run(requesting_uid="502", expected=2)

    for label, enabled, active, mode in (("boot-enable-stopped", "disabled", False, "enable"), ("boot-enable-running", "disabled", True, "enable"), ("boot-disable-stopped", "enabled", False, "disable"), ("boot-disable-running", "enabled", True, "disable"), ("boot-disable-runtime-enabled", "enabled-runtime", True, "disable")):
        item = Scenario(label, previous=True, enabled=enabled, active=active)
        item.run()
        snapshot = item.snapshot()
        item.set_state(calls=[], mutations=[])
        final = item.run(operation=mode, boot=True)
        assert final["enabled"] == ("enabled" if mode == "enable" else "disabled") and final["active"] == active
        assert item.snapshot() == snapshot
        assert not final.get("mutations")
        assert all(call[0] not in ("daemon-reload", "start", "stop") for call in final["calls"])
        item.set_state(calls=[], mutations=[])
        final = item.run(operation=mode, boot=True)
        assert not any(call[0] in ("enable", "disable") for call in final["calls"])

    for mode, enabled in (("enable", "disabled"), ("disable", "enabled"), ("disable", "enabled-runtime")):
        item = Scenario(f"boot-rollback-{mode}-{enabled}", previous=True, enabled=enabled, active=True)
        item.run()
        snapshot = item.snapshot()
        item.set_state(fail=mode, failed_once=False, calls=[], mutations=[])
        final = item.run(operation=mode, boot=True, expected=1)
        assert final["enabled"] == enabled and final["active"]
        assert item.snapshot() == snapshot and not final.get("mutations")

    item = Scenario("boot-rollback-incomplete", previous=True)
    item.run()
    item.set_state(fail="enable", rollback_fail=True, failed_once=False)
    item.run(operation="enable", boot=True, expected=75)
    for fault in ("is-enabled-timeout", "is-active-timeout"):
        item = Scenario("boot-" + fault, previous=True)
        item.run()
        item.set_state(fail=fault, failed_once=False, calls=[], mutations=[])
        final = item.run(operation="enable", boot=True, expected=1)
        assert not any(call[0] in ("enable", "disable") for call in final["calls"])
    for label, argv, uid in (("foreign-uid", ["enable"], "502"), ("runtime-start", ["start"], "501"), ("extra-argument", ["enable", "sshd.service"], "501"), ("missing-argument", [], "501")):
        item = Scenario("boot-reject-" + label)
        item.run()
        item.set_state(calls=[])
        final = item.run(boot=True, arguments=argv, requesting_uid=uid, expected=2)
        assert not final["calls"]
    for unsafe in ("symlink", "writable", "unowned"):
        item = Scenario("boot-reject-unit-" + unsafe)
        item.run()
        if unsafe == "symlink":
            item.unit.unlink(); item.unit.symlink_to(item.executable)
        elif unsafe == "writable": item.unit.chmod(0o666)
        else: item.set_state(unowned=item.unit.name)
        item.set_state(calls=[])
        final = item.run(operation="enable", boot=True, expected=2)
        assert not final["calls"]
    item = Scenario("boot-toggle-after-reboot-lockdir-removed")
    item.run()
    snapshot = item.snapshot()
    shutil.rmtree(item.directory / "locks")
    final = item.run(operation="enable", boot=True)
    assert final["enabled"] == "enabled" and not final["active"]
    assert item.snapshot() == snapshot
    assert (item.directory / "locks").stat().st_mode & 0o777 == 0o700
    item = Scenario("boot-reject-writable-helper-parent")
    item.run()
    item.boot.parent.chmod(0o777)
    item.set_state(calls=[])
    final = item.run(operation="enable", boot=True, expected=2)
    assert not final["calls"]
    for enabled, active in (("disabled", False), ("disabled", True), ("enabled", False), ("enabled", True), ("enabled-runtime", True)):
        item = Scenario(f"remove-{enabled}-{active}", previous=True, enabled=enabled, active=active)
        item.run()
        data = item.directory / "data/keep-model.gguf"
        data.write_bytes(b"keep model and application data")
        sentinel = (data.read_bytes(), data.stat().st_mtime_ns)
        item.set_state(calls=[], mutations=[])
        final = item.run(operation="remove")
        assert not any(path.exists() or path.is_symlink() for path in item.paths)
        assert not item.persistent_link.is_symlink() and not item.runtime_link.is_symlink()
        assert not final["active"] and final["enabled"] == "disabled"
        assert (data.read_bytes(), data.stat().st_mtime_ns) == sentinel
        assert not any(call[0] == "start" for call in final["calls"])
        assert not (item.directory / "locks").exists()
        assert not (item.directory / "helpers").exists()
        item.set_state(calls=[], mutations=[])
        final = item.run(operation="remove")
        assert not any(call[0] in ("start", "stop", "enable", "disable", "daemon-reload") for call in final["calls"])

    item = Scenario("remove-preserves-other-users-and-unknown-files")
    item.run()
    foreign_helper = item.directory / "helpers/boot-502"
    foreign_lock = item.directory / "locks/install-502.lock"
    unknown_helper = item.directory / "helpers/keep-user-file"
    for path in (foreign_helper, foreign_lock, unknown_helper): path.write_bytes(b"preserve this")
    item.run(operation="remove")
    assert not (item.directory / "locks/install-501.lock").exists()
    assert all(path.read_bytes() == b"preserve this" for path in (foreign_helper, foreign_lock, unknown_helper))

    item = Scenario("remove-both-persistent-runtime-links", previous=True, enabled="enabled", active=True)
    item.run()
    item.runtime_link.symlink_to(item.unit)
    item.run(operation="remove")
    assert not item.runtime_link.is_symlink() and not item.persistent_link.is_symlink()

    item = Scenario("remove-deleted-app-and-resources")
    item.run()
    item.executable.unlink()
    shutil.rmtree(item.directory / "resources")
    final = item.run(operation="remove", arguments=["remove", "501", "/missing/app", "/missing/resources", "/missing/data"])
    assert not any(path.exists() for path in item.paths) and not final["active"]
    assert (item.directory / "data").exists()

    item = Scenario("remove-incomplete-installation-without-unit")
    item.run()
    item.unit.unlink()
    item.set_state(calls=[])
    final = item.run(operation="remove")
    assert not any(path.exists() for path in item.paths)
    assert not any(call[0] in ("start", "stop", "enable", "disable") for call in final["calls"])

    for failure in ("stop", "disable", "remove-policy", "daemon-reload"):
        for enabled, active in (("disabled", False), ("enabled", True), ("enabled-runtime", True)):
            item = Scenario(f"remove-rollback-{failure}-{enabled}-{active}", previous=True, enabled=enabled, active=active)
            item.run()
            snapshot = item.snapshot()
            item.set_state(fail=failure, failed_once=False, calls=[], mutations=[])
            final = item.run(operation="remove", expected=1)
            assert item.snapshot() == snapshot
            assert final["enabled"] == enabled and final["active"] == active
            assert item.persistent_link.is_symlink() == (enabled == "enabled")
            assert item.runtime_link.is_symlink() == (enabled == "enabled-runtime")
            starts = [call for call in final["calls"] if call[0] == "start"]
            assert bool(starts) == active

    for index in range(4):
        item = Scenario(f"remove-reject-foreign-file-{index}", collision=index)
        before = item.snapshot()
        final = item.run(operation="remove", expected=2)
        assert item.snapshot() == before and not final.get("calls")
    item = Scenario("remove-reject-symlink", symlink=True)
    item.run(operation="remove", expected=2)
    item = Scenario("remove-reject-foreign-user", previous=True)
    item.run(operation="remove", requesting_uid="502", expected=2)
    return results


def main():
    if os.geteuid() == 0:
        raise SystemExit("Run this mock test without sudo/root; no administrator access is needed.")
    with tempfile.TemporaryDirectory(prefix=".llama-deck-service-tests-", dir=Path.home()) as temporary:
        sandbox = Path(temporary).resolve()
        assert sandbox.parent == Path.home().resolve() and sandbox.stat().st_mode & 0o777 == 0o700
        results = exercise(sandbox)
    print(json.dumps(results, indent=2))


if __name__ == "__main__":
    main()
