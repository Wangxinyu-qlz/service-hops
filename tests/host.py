"""Run against the real OpenIDEA --stdio host, in a disposable home. Python 3.11+ and blake3."""
import base64
import itertools
import json
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import tomllib
import zipfile

import blake3

ROOT = Path(__file__).resolve().parents[1]
MANIFEST = tomllib.loads((ROOT / "plugin.toml").read_text())
PLUGIN = MANIFEST["id"]


class Ide:
    def __init__(self, proc, project):
        self.proc = proc
        self.ids = itertools.count(1)
        self.events = []
        self.choose = None
        self.project = project
        self.rpc("initialize", version=5)
        self.invoke("open_project", path=str(project))
        self.invoke("project_trust_set", path=str(project), trusted=True, folder=False)
        package = ROOT / "release" / f"{PLUGIN}-{MANIFEST['version']}.oiplugin"
        with zipfile.ZipFile(package) as archive:
            files = {k: archive.read(k) for k in sorted(archive.namelist()) if not k.endswith("/")}
        assert all((ROOT / k).read_bytes() == b for k, b in files.items())
        digest = blake3.blake3(b"".join(k.encode() + b"\0" + v + b"\0" for k, v in files.items())).hexdigest()
        grants = MANIFEST["capabilities"]["required"]
        assert set(grants) == {"project.read", "editor.read"}
        packages = [dict(id=PLUGIN, digest=digest, granted=grants, enabled=True)]
        assert PLUGIN in self.invoke("plugin_sync_packages", packages=packages)["missing"]
        payload = [dict(path=k, data=base64.b64encode(b).decode()) for k, b in files.items()]
        assert PLUGIN in self.invoke("plugin_sync_packages", packages=packages, files={PLUGIN: payload})["installed"]

    def send(self, method, **params):
        tag = next(self.ids)
        raw = json.dumps(dict(jsonrpc="2.0", id=tag, method=method, params=params)).encode()
        self.proc.stdin.write(f"Content-Length: {len(raw)}\r\n\r\n".encode() + raw)
        self.proc.stdin.flush()
        return tag

    def rpc(self, method, **params):
        tag = self.send(method, **params)
        stream = self.proc.stdout
        while True:
            headers = {}
            while True:
                line = stream.readline()
                assert line, "host exited"
                if not line.strip():
                    break
                key, val = line.decode().split(":", 1)
                headers[key.lower()] = val.strip()
            msg = json.loads(stream.read(int(headers["content-length"])))
            assert "error" not in msg, msg
            if msg.get("id") == tag and "method" not in msg:
                return msg["result"]
            if msg.get("method") == "plugin":
                event = msg["params"]["event"]
                self.events.append(event)
                if event["type"] == "promptRequested":
                    answer = self.choose(event["prompt"])
                    self.send("invoke", window="main", cmd="plugin_answer_prompt",
                              args=dict(promptId=event["promptId"], answer=answer))

    def invoke(self, cmd, **args):
        return self.rpc("invoke", window="main", cmd=cmd, args=args)

    def definition(self, file, number, token, destinations):
        src = next(self.project.rglob(file))
        doc = self.invoke("doc_open", path=str(src))
        line = src.read_text().splitlines()[number-1]
        pos = dict(line=number-1, col=len(line[:line.index(token)].encode("utf-16-le"))//2)
        result = self.invoke("lsp_goto", doc=doc["id"], pos=pos, kind="definition", exact=False)
        found = {Path(item["path"]).name for item in result}
        assert set(destinations) <= found, result
        print(f"Definition {file}:{number} -> {sorted(found)}")

    def jump(self, filename, number, icon, destination, line, services=()):
        src = next(self.project.rglob(filename))
        doc = self.invoke("doc_open", path=str(src))
        for attempt in range(4):
            response = self.invoke("plugin_gutter_actions", doc=doc["id"])
            if not response["late"]:
                break
            time.sleep(0.2)
        buttons = [a for p, a in response["actions"] if p == PLUGIN and a["line"] == number - 1]
        assert buttons, (filename, number, response)
        button = next(a for a in buttons if a["icon"] == f"icons/{icon}.svg")
        assert button["command"] == "jump"
        self.events.clear()

        def choose(prompt):
            assert prompt["kind"] == "quickPick" and prompt.get("anchor") is None, prompt
            items = prompt["items"]
            labels = [i["label"].split("  ›")[0] for i in items]
            assert labels == sorted(labels) and set(services) <= set(labels), items
            if not destination:
                return None
            target = next((i for i in items if i["description"].startswith(f"{destination}:{line} ")), None)
            assert target, items
            return [target["key"]]

        self.choose = choose
        start = time.monotonic()
        result = self.invoke("plugin_run_command", pluginId=PLUGIN, commandId="jump",
                             arg=button["argument"], editor=None)
        assert not result, (result, self.events[-3:])
        assert any(e["type"] == "promptRequested" for e in self.events)
        opened = [e for e in self.events if e["type"] == "openLocation"]
        if destination:
            assert len(opened) == 1, self.events[-3:]
            event = opened[0]
            assert Path(event["path"]).name == destination and event["line"] == line - 1, event
            assert event["column"] > 0, event
        else:
            assert not opened
        print(f"{filename}:{number} -> {destination or 'cancel'}:{line}  {time.monotonic()-start:.3f}s")


def smoke(ide):
    ide.jump("Checkout.java", 7, "feign", "StockController.java", 7, ["contract", "stock"])
    ide.jump("StockClient.java", 6, "feign", "Checkout.java", 7, ["gateway", "stock"])
    ide.jump("StockController.java", 7, "http", "StockClient.java", 6, ["contract", "gateway", "portal"])
    ide.jump("OrderEvents.java", 7, "rocketmq", "PaidListener.java", 3)
    ide.jump("PaidListener.java", 3, "rocketmq", "OrderEvents.java", 7)
    ide.jump("Stock.vue", 2, "http", "StockController.java", 7)
    ide.jump("Stock.vue", 3, "http", "main.py", 7)
    ide.jump("main.py", 7, "http", "Stock.vue", 3)
    ide.jump("Checkout.java", 7, "feign", None, 0)
    ide.definition("Checkout.java", 7, "find", ["StockClient.java", "StockController.java"])
    ide.definition("StockClient.java", 6, "find", ["Checkout.java", "StockController.java"])
    ide.definition("StockController.java", 7, "get", ["Checkout.java", "StockClient.java"])
    ide.jump("Submit.java", 4, "feign", "StockController.java", 7)
    ide.definition("OrderEvents.java", 7, "syncSend", ["PaidListener.java"])


def run(server, prepare, test):
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()
        project = root / "project"
        prepare(project)
        env = dict(HOME=str(root), OPENIDEA_SERVER_HOME=str(root / "api"),
                   OPENIDEA_SKIP_SHELL_ENV="1", PATH="/usr/bin:/bin", SHELL="/bin/sh",
                   LANG="en_US.UTF-8", TMPDIR=tmp, RUST_LOG="warn")
        with subprocess.Popen([server, "--stdio"], cwd=root, env=env, stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE) as proc:
            signal.signal(signal.SIGALRM, lambda *_: sys.exit("OpenIDEA test timed out"))
            signal.alarm(90)
            try:
                test(Ide(proc, project))
            finally:
                signal.alarm(0)
                proc.stdin.close()
                try:
                    proc.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    proc.kill()


if __name__ == "__main__":
    run(Path(sys.argv[1]).resolve(), lambda p: shutil.copytree(ROOT / "demo", p, ignore=shutil.ignore_patterns(".openidea")), smoke)
