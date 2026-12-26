"""Launch the isolated demo with PDE Winc preferences, never its user state."""
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

ABSENT = object()
# Keep JSON strings intact when removing Winc's JSONC comments/trailing commas.
STRING = r'"(?:[^"\\]|\\.)*"'


def read(path):
    text = path.read_text(encoding="utf-8-sig")
    text = re.sub(f"({STRING})" + r"|//[^\r\n]*|/\*.*?\*/",
                  lambda m: m[1] or " ", text, flags=re.S)
    text = re.sub(f"({STRING})" + r"|,(?=\s*[}\]])", lambda m: m[1] or "", text)
    value = json.loads(text)
    if not isinstance(value, dict):
        raise ValueError(f"Expected an object in {path}")
    return value


def save(path, value):
    with tempfile.NamedTemporaryFile("w", dir=path.parent, encoding="utf-8",
                                     delete=False) as temp:
        json.dump(value, temp, ensure_ascii=False, indent=2)
        temp.write("\n")
    os.replace(temp.name, path)


def stamp(value):
    if value is ABSENT:
        return None
    if isinstance(value, dict):
        return {k: stamp(v) for k, v in value.items()}
    return hashlib.sha256(json.dumps(value, sort_keys=True).encode()).hexdigest()


def merge(local, incoming, previous):
    """Follow PDE per setting (including each shortcut), retaining local overrides."""
    if local == incoming or stamp(local) == previous:
        return incoming
    if isinstance(local, dict) and isinstance(incoming, dict):
        previous = previous if isinstance(previous, dict) else {}
        result = {}
        for key in dict.fromkeys([*local, *incoming]):
            value = merge(local.get(key, ABSENT), incoming.get(key, ABSENT), previous.get(key))
            if value is not ABSENT:
                result[key] = value
        return result
    return local


def sync(source, target):
    if source.resolve() == target.resolve():
        raise ValueError("The demo must use its own data directory")
    target.mkdir(exist_ok=True)
    incoming = read(source / "config.json")
    # Repository trust, session permissions and mobile grants are local decisions.
    if isinstance(incoming.get("git"), dict):
        incoming["git"].pop("trustAllRepositories", None)
    profiles = {"config.json": incoming}
    prefs = source / "agent-preferences.json"
    if prefs.is_file():
        profiles[prefs.name] = {
            name: {k: choices[k] for k in ("model", "effort") if k in choices}
            for name, choices in read(prefs).items() if isinstance(choices, dict)
        }

    tracking = target / "pde-settings.json"
    previous = read(tracking) if tracking.exists() else {}
    baseline = dict(previous)
    changes = []
    for name, values in profiles.items():
        path = target / name
        local = read(path) if path.exists() else {}
        merged = merge(local, values, previous.get(name))
        if local != merged or not path.exists():
            changes.append((path, merged))
        baseline[name] = stamp(values)
    for path, settings in changes:
        save(path, settings)
    if previous != baseline:
        save(tracking, baseline)


def main(args):
    folder = Path(__file__).resolve().parent
    root = Path(os.environ["PDE_ROOT"]).resolve()
    sys.path.insert(0, str(root / "Scripts/common/lib"))
    from programs import package_program
    from shell_environment import shell_environment
    from tool_paths import resolve_tool

    # The packaged prepare() may migrate the main profile. Only read it here.
    app = root / "Apps/Winc"
    source = package_program(app, read(app / "package.json")).parent / "data"
    data = folder / "data"
    if (source / "config.json").is_file():
        sync(source, data)
    else:
        print("PDE Winc has no config.json yet. Keeping local preferences.")
    if args == ["--configure-only"]:
        keyboard = read(data / "config.json").get("keyboard", {})
        print(f"{source} -> {data}")
        print("Keymap:", keyboard.get("keymap", "default"),
              "Shortcut overrides:", len(keyboard.get("shortcuts", {})))
        return

    env = shell_environment(root)
    env.pop("WINC_AGENT_HISTORY_PEER", None)
    if not env.get("DEPLOY_DEV_BIN"):
        try:
            env["DEPLOY_DEV_BIN"] = str(resolve_tool(root, "deploy-dev", env))
        except ValueError:
            pass
    subprocess.Popen([str(folder / "winc.exe"), "--new-instance",
                      *(args or [str(folder / "start.md")])], env=env)


if __name__ == "__main__":
    main(sys.argv[1:])
