#!/usr/bin/python3
"""rumahl OS command line tools: rumahl (alias rml) and rsh (Rumahl Shell)."""
import base64
import contextlib
import datetime
import json
import os
import re
import shlex
import shutil
import socket
import ssl
import stat
import subprocess
import sys
import urllib.parse
import urllib.request
import zipfile

try:
    import readline  # noqa: F401 - enables history and line editing when available
except ImportError:
    readline = None

NATIVE_EXTENSION = ".rux"
VERSION_FALLBACK = "1.0"


def os_version():
    return os.environ.get("RUMAHL_OS_VERSION") or VERSION_FALLBACK


def username():
    return os.environ.get("RUMAHL_USER") or "rumahl"


def machine():
    return os.environ.get("RUMAHL_MACHINE") or "rumahl"


def shell_name():
    return "Rumahl Shell" if os.environ.get("RUMAHL_SHELL") == "rsh" else "Bash"


def color_enabled(stream=None):
    stream = stream or sys.stdout
    return (
        hasattr(stream, "isatty")
        and stream.isatty()
        and "NO_COLOR" not in os.environ
        and os.environ.get("TERM") != "dumb"
    )


def paint(text, code, stream=None):
    if not code or not color_enabled(stream):
        return text
    return f"\033[{code}m{text}\033[0m"


def error(message):
    print(paint(f"error: {message}", "31", sys.stderr), file=sys.stderr)


def usage():
    return f"""rumahl OS {os_version()} - command line

Usage:
  rumahl <command> [arguments]
  rml <command> [arguments]

Commands:
  help [command]       Show this help or help for one command
  info                 Show account and session information
  version              Show the rumahl OS version
  whoami               Show the signed-in rumahl OS account
  cli                  List available rumahl OS CLIs
  install APP|FILE     Install an app from the rumahl Store or a local package
  list                 List installed rumahl OS apps
  search QUERY         Search the rumahl Store
  remove APP           Uninstall a rumahl OS app
  start APP            Start an installed app
  stop APP             Stop an installed app
  update [APP]         Update installed or a specific app
  run FILE.rux [args]  Run a native rumahl OS program
  shell                Open the Rumahl Shell (rsh)

Other CLIs:
  rsh                  Rumahl Shell

Native rumahl OS programs use the {NATIVE_EXTENSION} extension
(Rumahl Unified eXecutable)."""


def rsh_usage():
    return f"""rsh - Rumahl Shell (rumahl OS {os_version()})

Usage:
  rsh
  rsh -c <command>
  rsh <script>

With no arguments rsh opens an interactive Rumahl Shell. Its commands are
built into rumahl OS, so pwd, cd, ls, cat and the other common tools work
even when the system has no standard command programs installed."""


def command_help(name):
    topics = {
        "help": "help [command]\n\nShow the command overview or help for one command.",
        "info": "info\n\nShow the rumahl OS version, signed-in account, machine name, home directory and shell.",
        "version": "version\n\nShow the rumahl OS version (also --version).",
        "whoami": "whoami\n\nShow the signed-in rumahl OS account name.",
        "cli": "cli\n\nList the rumahl OS command line tools available in this session.",
        "install": "install [--source URL] [--file PATH] [--allow-unsigned] [--update] APP|FILE\n\nInstall an app from the rumahl Store by id/slug/title or a local package directory/ZIP.",
        "list": "list\n\nList installed rumahl OS apps.",
        "search": "search QUERY\n\nSearch the configured rumahl Store.",
        "remove": "remove [--cascade] APP\n\nUninstall an installed app.",
        "start": "start APP\n\nStart an installed app.",
        "stop": "stop APP\n\nStop an installed app.",
        "update": "update [--source URL] [APP]\n\nUpdate installed apps or one app from the Store.",
        "run": f"run FILE{NATIVE_EXTENSION} [arguments...]\n\nRun a native rumahl OS program. The file must use the {NATIVE_EXTENSION} extension (Rumahl Unified eXecutable).",
        "shell": "shell\n\nOpen the Rumahl Shell. This is the same as running rsh.",
        "rsh": rsh_usage(),
    }
    return topics.get(name)


def cmd_help(prog, args):
    if args:
        topic = command_help(args[0])
        if topic is None:
            print(f"{prog}: no help for '{args[0]}'", file=sys.stderr)
            return 2
        print(topic)
        return 0
    print(usage())
    return 0


def cmd_info():
    print(f"rumahl OS {os_version()}")
    print(f"Account: {username()}")
    print(f"Machine: {machine()}")
    print(f"Home: {os.environ.get('HOME') or os.path.expanduser('~')}")
    print(f"Shell: {shell_name()}")
    return 0


def cmd_cli():
    print(paint("Available rumahl OS CLIs:", "1"))
    print(f"  {paint('rumahl', '32')}  Main command line")
    print(f"  {paint('rml', '32')}     Alias for rumahl")
    print(f"  {paint('rsh', '32')}     Rumahl Shell")
    return 0


def resolve_program(target):
    if "/" in target or os.path.exists(target):
        return os.path.abspath(target) if os.path.isfile(target) else None
    for directory in os.environ.get("PATH", "").split(os.pathsep):
        if not directory:
            continue
        candidate = os.path.join(directory, target)
        if os.path.isfile(candidate):
            return os.path.abspath(candidate)
    return None


def shebang_command(path):
    try:
        with open(path, "rb") as source:
            first = source.readline(257)
    except OSError:
        return None
    if not first.startswith(b"#!") or len(first) > 256:
        return None
    try:
        parts = shlex.split(first[2:].decode("utf-8"))
    except (UnicodeDecodeError, ValueError):
        return None
    return parts or None


def cmd_run(prog, args):
    if not args:
        print(f"{prog}: run requires a {NATIVE_EXTENSION} file", file=sys.stderr)
        return 2
    target = args[0]
    if not target.endswith(NATIVE_EXTENSION):
        print(f"{prog}: {target}: native programs must use the {NATIVE_EXTENSION} extension", file=sys.stderr)
        return 2
    path = resolve_program(target)
    if path is None:
        print(f"{prog}: {target}: file not found", file=sys.stderr)
        return 127
    arguments = args[1:]
    command = shebang_command(path)
    if os.access(path, os.X_OK):
        try:
            sys.stdout.flush()
            sys.stderr.flush()
            os.execv(path, [path, *arguments])
        except PermissionError:
            if not command:
                print(f"{prog}: {target}: permission denied", file=sys.stderr)
                return 126
        except OSError as exc:
            print(f"{prog}: {target}: {exc.strerror or exc}", file=sys.stderr)
            return 126
    if command:
        try:
            sys.stdout.flush()
            sys.stderr.flush()
            os.execv(command[0], [*command, path, *arguments])
        except OSError as exc:
            print(f"{prog}: {target}: {exc.strerror or exc}", file=sys.stderr)
            return 126
    print(f"{prog}: {target}: not executable", file=sys.stderr)
    return 126


class CliError(Exception):
    def __init__(self, code, detail=None):
        self.code = code
        self.detail = detail
        super().__init__(code)


def cli_socket_path():
    return os.environ.get("RUMAHL_CLI_SOCKET") or "/run/rumahl-cli/control.sock"


def cli_request(payload):
    path = cli_socket_path()
    try:
        connection = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        connection.settimeout(30)
        connection.connect(path)
    except OSError as exc:
        raise CliError("service-unavailable", f"rumahl OS service is not reachable ({exc.strerror or exc})") from exc
    try:
        connection.sendall(json.dumps(payload, separators=(",", ":")).encode("utf-8") + b"\n")
        connection.shutdown(socket.SHUT_WR)
        connection.settimeout(None)
        reader = connection.makefile("rb")
        result = None
        last_progress = None
        while True:
            line = reader.readline()
            if not line:
                break
            try:
                event = json.loads(line.decode("utf-8"))
            except (ValueError, UnicodeDecodeError):
                continue
            kind = event.get("event")
            if kind == "progress":
                key = (event.get("stage"), event.get("progress"), event.get("detail"))
                if key != last_progress:
                    last_progress = key
                    detail = event.get("detail") or ""
                    print(f"  [{event.get('stage', '')} {int(event.get('progress') or 0)}%] {detail}".rstrip(), file=sys.stderr)
            elif kind == "result":
                result = event
                break
            elif kind == "error":
                raise CliError(event.get("code") or "operation-failed", event.get("detail"))
        if result is None:
            raise CliError("communication-failed", "rumahl OS service closed the connection")
        return result
    finally:
        connection.close()


def store_url_from_env():
    return os.environ.get("RUMAHL_STORE_INDEX_URL") or "https://store.rumahl.com/store.json"


def fetch_store_json(url, maximum):
    request = urllib.request.Request(url, headers={"Accept": "application/json", "User-Agent": "rumahl-rml/1"})
    insecure = os.environ.get("RUMAHL_STORE_INSECURE") == "1"
    context = ssl._create_unverified_context() if insecure else ssl.create_default_context()
    try:
        with urllib.request.urlopen(request, timeout=20, context=context) as response:
            data = response.read(maximum + 1)
    except Exception as exc:
        raise CliError("store-unavailable", f"{url}: {exc}") from exc
    if len(data) > maximum:
        raise CliError("store-response-too-large", url)
    try:
        return json.loads(data.decode("utf-8"))
    except (ValueError, UnicodeDecodeError) as exc:
        raise CliError("store-invalid-data", url) from exc


def store_app_id(entry):
    for key in ("appId", "id", "slug"):
        value = entry.get(key)
        if isinstance(value, str) and value.strip():
            return value.strip()
    return ""


def store_app_title(entry):
    for key in ("displayName", "title", "name", "slug", "appId", "id"):
        value = entry.get(key)
        if isinstance(value, str) and value.strip():
            return value.strip()
    return ""


def find_store_app(index, target):
    apps = index.get("apps") if isinstance(index, dict) else None
    if not isinstance(apps, list):
        raise CliError("store-invalid-data", "store index has no apps list")
    needle = target.strip().lower()
    if not needle:
        raise CliError("invalid-target", "app id, slug or title is required")
    exact = []
    partial = []
    for entry in apps:
        if not isinstance(entry, dict):
            continue
        names = [store_app_id(entry).lower(), store_app_title(entry).lower()]
        for key in ("slug", "id", "appId", "name"):
            value = entry.get(key)
            if isinstance(value, str):
                names.append(value.strip().lower())
        if needle in names:
            exact.append(entry)
        elif any(needle in name for name in names if name):
            partial.append(entry)
    matches = exact or partial
    if not matches:
        raise CliError("app-not-found", f"no store app matches {target!r}")
    if len(matches) > 1 and not exact:
        choices = ", ".join(store_app_id(item) for item in matches[:8])
        raise CliError("ambiguous-app", f"matches: {choices}")
    return matches[0]


def local_package_files(target):
    path = os.path.abspath(os.path.expanduser(target))
    files = []
    total = 0
    if os.path.isdir(path):
        for current, directories, names in os.walk(path):
            directories.sort()
            for name in sorted(names):
                full = os.path.join(current, name)
                if not os.path.isfile(full) or os.path.islink(full):
                    continue
                relative = os.path.relpath(full, path).replace(os.sep, "/")
                with open(full, "rb") as handle:
                    data = handle.read(46 * 1024 * 1024 + 1)
                total += len(data)
                if len(data) > 46 * 1024 * 1024 or total > 46 * 1024 * 1024 or len(files) >= 2048:
                    raise CliError("package-too-large", target)
                files.append({"path": relative, "content": base64.b64encode(data).decode("ascii")})
    elif zipfile.is_zipfile(path):
        try:
            with zipfile.ZipFile(path) as archive:
                for info in archive.infolist():
                    if info.is_dir():
                        continue
                    name = info.filename
                    if name.startswith("/") or any(part in ("", ".", "..") for part in name.split("/")):
                        raise CliError("invalid-package", name)
                    data = archive.read(info)
                    total += len(data)
                    if len(data) > 46 * 1024 * 1024 or total > 46 * 1024 * 1024 or len(files) >= 2048:
                        raise CliError("package-too-large", target)
                    files.append({"path": name, "content": base64.b64encode(data).decode("ascii")})
        except zipfile.BadZipFile as exc:
            raise CliError("invalid-package", target) from exc
    elif path.endswith(".json"):
        with open(path, "r", encoding="utf-8") as handle:
            document = json.load(handle)
        if not isinstance(document, dict) or document.get("packageVersion") != 1 or not isinstance(document.get("files"), list):
            raise CliError("invalid-package", target)
        files = document["files"]
    else:
        raise CliError("invalid-package", f"{target}: expected a package folder, ZIP or store app")
    if not files:
        raise CliError("invalid-package", f"{target}: package is empty")
    return files


def parse_install_args(prog, args):
    options = {"source": None, "file": None, "update": False, "allow_unsigned": False}
    positional = []
    index = 0
    while index < len(args):
        argument = args[index]
        if argument in ("--source", "--file") and index + 1 < len(args):
            key = "source" if argument == "--source" else "file"
            options[key] = args[index + 1]
            index += 2
        elif argument == "--update":
            options["update"] = True
            index += 1
        elif argument == "--allow-unsigned":
            options["allow_unsigned"] = True
            index += 1
        elif argument in ("-h", "--help"):
            print(command_help("install"))
            raise SystemExit(0)
        elif argument.startswith("-"):
            error(f"{prog}: unknown option {argument}")
            raise SystemExit(2)
        else:
            positional.append(argument)
            index += 1
    if options["file"]:
        target = options["file"]
    elif positional:
        target = positional[0]
    else:
        error(f"{prog}: install requires an app id, slug, title or package path")
        raise SystemExit(2)
    return options, target, len(positional)


def cmd_install(prog, args):
    try:
        options, target, count = parse_install_args(prog, args)
    except SystemExit as exc:
        return exc.code or 0
    try:
        if options["file"] or os.path.exists(os.path.expanduser(target)):
            path = options["file"] or target
            files = local_package_files(path)
            app_id = None
            title = None
            try:
                manifest = json.loads(base64.b64decode(next(
                    item["content"] for item in files if item.get("path") in ("package.json", "manifest.json")
                )))
                app = manifest.get("app") if isinstance(manifest, dict) else None
                if isinstance(app, dict):
                    app_id = app.get("appId")
                    title = app.get("displayName")
            except Exception:
                pass
            request = {
                "command": "update" if options["update"] else "install",
                "files": files,
                "allowUnsigned": bool(options["allow_unsigned"]),
            }
            if isinstance(app_id, str):
                request["appId"] = app_id
            if isinstance(title, str):
                request["title"] = title
        else:
            if count > 1:
                error(f"{prog}: install accepts one app target")
                return 2
            source = options["source"] or store_url_from_env()
            index = fetch_store_json(source, 16 * 1024 * 1024)
            entry = find_store_app(index, target)
            package_url = entry.get("packageUrl")
            if not isinstance(package_url, str) or not package_url.strip():
                raise CliError("not-installable", f"{store_app_title(entry)} has no installable package")
            package_url = urllib.parse.urljoin(source, package_url)
            package = fetch_store_json(package_url, 46 * 1024 * 1024)
            if not isinstance(package, dict) or package.get("packageVersion") != 1 or not isinstance(package.get("files"), list):
                raise CliError("invalid-package", package_url)
            files = package["files"]
            request = {
                "command": "update" if options["update"] else "install",
                "appId": store_app_id(entry),
                "title": store_app_title(entry),
                "files": files,
                "allowUnsigned": False,
            }
        result = cli_request(request)
        imported = result.get("result") or {}
        print(f"Installed {imported.get('title') or request.get('title') or target} {imported.get('version') or ''} ({imported.get('id') or request.get('appId') or ''})".replace("  ", " ").strip())
        return 0
    except CliError as exc:
        detail = f": {exc.detail}" if exc.detail else ""
        error(f"{prog}: {exc.code}{detail}")
        return 1


def cmd_list(prog, args):
    if args:
        error(f"{prog}: list takes no arguments")
        return 2
    try:
        result = cli_request({"command": "list"})
    except CliError as exc:
        error(f"{prog}: {exc.code}" + (f": {exc.detail}" if exc.detail else ""))
        return 1
    apps = result.get("apps") or []
    if not apps:
        print("No apps installed.")
        return 0
    print(f"{'ID':<36} {'VERSION':<14} {'RUNTIME':<10} TITLE")
    for app in apps:
        print(f"{str(app.get('id', '')):<36} {str(app.get('version', '')):<14} {str(app.get('runtime', '')):<10} {app.get('title', '')}")
    return 0


def cmd_search(prog, args):
    query = " ".join(args).strip()
    if not query:
        error(f"{prog}: search requires a query")
        return 2
    try:
        index = fetch_store_json(store_url_from_env(), 16 * 1024 * 1024)
    except CliError as exc:
        error(f"{prog}: {exc.code}" + (f": {exc.detail}" if exc.detail else ""))
        return 1
    needle = query.lower()
    apps = index.get("apps") if isinstance(index, dict) else []
    matches = []
    for entry in apps if isinstance(apps, list) else []:
        if not isinstance(entry, dict):
            continue
        haystack = " ".join(str(entry.get(key, "")) for key in ("appId", "id", "slug", "displayName", "title", "summary", "description")).lower()
        if needle in haystack:
            matches.append(entry)
    if not matches:
        print("No matching apps.")
        return 0
    for entry in matches[:48]:
        print(f"{store_app_id(entry):<36} {store_app_title(entry)} - {str(entry.get('summary') or '')[:100]}")
    return 0


def cmd_simple_app_action(prog, command, args):
    cascade = False
    targets = []
    for argument in args:
        if command == "remove" and argument == "--cascade":
            cascade = True
        elif argument.startswith("-"):
            error(f"{prog}: unknown option {argument}")
            return 2
        else:
            targets.append(argument)
    if len(targets) != 1:
        error(f"{prog}: {command} requires one app")
        return 2
    payload = {"command": command, "target": targets[0]}
    if cascade:
        payload["cascade"] = True
    try:
        result = cli_request(payload)
    except CliError as exc:
        error(f"{prog}: {exc.code}" + (f": {exc.detail}" if exc.detail else ""))
        return 1
    if command == "remove":
        print(f"Removed {targets[0]}")
    else:
        state = (result.get("result") or {}).get("state", "")
        print(f"{targets[0]}: {state}".strip())
    return 0


def cmd_update(prog, args):
    if not args:
        try:
            result = cli_request({"command": "list"})
        except CliError as exc:
            error(f"{prog}: {exc.code}" + (f": {exc.detail}" if exc.detail else ""))
            return 1
        apps = result.get("apps") or []
        if not apps:
            print("No apps installed.")
            return 0
        status = 0
        for app in apps:
            app_id = app.get("id")
            if not isinstance(app_id, str) or not app_id:
                continue
            status = max(status, cmd_install(prog, ["--update", app_id, *args]))
        return status
    return cmd_install(prog, ["--update", *args])


def main_cli(prog, args):
    if not args:
        return cmd_help(prog, [])
    command = args[0]
    rest = args[1:]
    if command in ("help", "--help", "-h"):
        return cmd_help(prog, rest)
    if command in ("version", "--version", "-V"):
        print(f"rumahl OS {os_version()}")
        return 0
    if command == "info":
        return cmd_info()
    if command == "whoami":
        print(username())
        return 0
    if command == "cli":
        return cmd_cli()
    if command in ("install", "add"):
        return cmd_install(prog, rest)
    if command in ("list", "apps", "installed"):
        return cmd_list(prog, rest)
    if command == "search":
        return cmd_search(prog, rest)
    if command == "remove":
        return cmd_simple_app_action(prog, "remove", rest)
    if command == "start":
        return cmd_simple_app_action(prog, "start", rest)
    if command == "stop":
        return cmd_simple_app_action(prog, "stop", rest)
    if command == "update":
        return cmd_update(prog, rest)
    if command == "run":
        return cmd_run(prog, rest)
    if command == "shell":
        return main_rsh([])
    print(f"{prog}: unknown command: {command}", file=sys.stderr)
    print(f"Try '{prog} help'.", file=sys.stderr)
    return 2


# ---------------------------------------------------------------------------
# Rumahl Shell (rsh): self-contained commands for systems without coreutils.
# ---------------------------------------------------------------------------

class ShellExit(Exception):
    def __init__(self, code=0):
        self.code = code


previous_directory = None
shell_status = 0


def script_directory():
    return os.path.dirname(os.path.abspath(sys.argv[0]))


def run_tool(name, args):
    path = os.path.join(script_directory(), name)
    if not os.path.exists(path):
        error(f"{name} is not available in this session")
        return 127
    try:
        result = subprocess.run([path, *args])
        return result.returncode or 0
    except OSError as exc:
        error(f"{name}: {exc.strerror or exc}")
        return 126


def shell_help():
    print(paint(f"Rumahl Shell {os_version()}", "1"))
    print("Built-in commands work without external system utilities.\n")
    print(paint("Files and folders", "36"))
    print("  pwd                         Show the current folder")
    print("  cd [folder]                 Change the folder (~, -, .. work)")
    print("  ls [-a] [-l] [path...]      List folder contents")
    print("  cat <file...>               Print files")
    print("  head [-n N] <file...>       Print the first lines")
    print("  tail [-n N] <file...>       Print the last lines")
    print("  mkdir [-p] <folder...>      Create folders")
    print("  rmdir <folder...>           Remove empty folders")
    print("  rm [-r] [-f] <path...>      Remove files or folders")
    print("  touch <file...>             Create empty files or update timestamps")
    print("  cp [-r] <source> <target>   Copy files or folders")
    print("  mv <source> <target>        Move or rename files or folders")
    print("  wc [-l] [-w] [-c] <file...> Count lines, words or bytes")
    print("  find [path]                 List files recursively")
    print(paint("Text and tools", "36"))
    print("  echo [-n] <text...>         Print text")
    print("  grep [-i] [-n] [-v] <pattern> [file...]")
    print("  clear                       Clear the terminal")
    print("  whoami, hostname, date, uname, env, which <command>")
    print(paint("rumahl OS", "36"))
    print(f"  {paint('rumahl', '32')}, {paint('rml', '32')} <command...>  Main rumahl OS command line")
    for command, description in [
        ("help [command]", "Show rumahl OS command help"),
        ("info", "Account and session information"),
        ("version", "Show the rumahl OS version"),
        ("whoami", "Show the signed-in account"),
        ("cli", "List available rumahl OS CLIs"),
        ("install APP|FILE", "Install an app from the Store or a local package"),
        ("list", "List installed apps"),
        ("search QUERY", "Search the rumahl Store"),
        ("remove APP", "Uninstall an app"),
        ("start APP", "Start an installed app"),
        ("stop APP", "Stop an installed app"),
        ("update [APP]", "Update installed apps or one app"),
        ("run FILE.rux [args]", "Run a native rumahl OS program"),
        ("shell", "Open the Rumahl Shell (rsh)"),
    ]:
        print(f"    {paint(('rumahl ' + command).ljust(24), '32')} {description}")
    print(f"  {paint('rsh', '32')}                         Open this Rumahl Shell")
    print(f"  {paint('help', '32')}                        Show this help")
    print(f"  {paint('exit', '32')}, {paint('quit', '32')}                  Close the shell")
    print("\nExternal programs are used when they are installed. Use >, >>, < and ;")
    print("for simple redirection and command sequences.")


def cmd_pwd(args):
    print(os.environ.get("PWD") or os.getcwd())
    return 0


def cmd_cd(args):
    global previous_directory
    if len(args) > 1:
        error("cd: too many arguments")
        return 1
    destination = args[0] if args else "~"
    if destination == "-":
        if previous_directory is None:
            error("cd: no previous folder")
            return 1
        destination = previous_directory
    destination = os.path.expanduser(destination)
    old = os.getcwd()
    try:
        os.chdir(destination)
    except OSError as exc:
        error(f"cd: {destination}: {exc.strerror or exc}")
        return 1
    previous_directory = old
    os.environ["PWD"] = os.getcwd()
    return 0


def entry_color(mode):
    if stat.S_ISDIR(mode):
        return "1;34"
    if stat.S_ISLNK(mode):
        return "1;36"
    if mode & 0o111:
        return "1;32"
    return None


def list_path(path, all_files, long_format):
    if not os.path.isdir(path):
        try:
            info = os.lstat(path)
        except OSError as exc:
            error(f"ls: {path}: {exc.strerror or exc}")
            return 1
        name = paint(path, entry_color(info.st_mode))
        if long_format:
            print(f"{stat.filemode(info.st_mode)} {info.st_size:>10} {name}")
        else:
            print(name)
        return 0
    try:
        names = sorted(os.listdir(path))
    except OSError as exc:
        error(f"ls: {path}: {exc.strerror or exc}")
        return 1
    status = 0
    for name in names:
        if not all_files and name.startswith("."):
            continue
        full = os.path.join(path, name)
        try:
            info = os.lstat(full)
        except OSError as exc:
            error(f"ls: {full}: {exc.strerror or exc}")
            status = 1
            continue
        shown = paint(name, entry_color(info.st_mode))
        if stat.S_ISLNK(info.st_mode):
            try:
                shown += " -> " + paint(os.readlink(full), "36")
            except OSError:
                pass
        if long_format:
            print(f"{stat.filemode(info.st_mode)} {info.st_size:>10} {shown}")
        else:
            print(shown)
    return status


def cmd_ls(args):
    all_files = False
    long_format = False
    paths = []
    for argument in args:
        if argument.startswith("-") and len(argument) > 1:
            for flag in argument[1:]:
                if flag == "a":
                    all_files = True
                elif flag == "l":
                    long_format = True
                else:
                    error(f"ls: unknown option -{flag}")
                    return 2
        else:
            paths.append(argument)
    if not paths:
        return list_path(".", all_files, long_format)
    status = 0
    for index, path in enumerate(paths):
        if len(paths) > 1:
            if index:
                print()
            print(f"{path}:")
        status = max(status, list_path(path, all_files, long_format))
    return status


def read_text(path):
    with open(path, "r", encoding="utf-8", errors="replace") as source:
        return source.read()


def cmd_cat(args):
    if not args:
        error("cat: missing file")
        return 1
    status = 0
    for path in args:
        if path == "-":
            sys.stdout.write(sys.stdin.read())
            continue
        try:
            sys.stdout.write(read_text(path))
        except OSError as exc:
            error(f"cat: {path}: {exc.strerror or exc}")
            status = 1
    return status


def split_line_options(args, default=10):
    count = default
    paths = []
    index = 0
    while index < len(args):
        if args[index] == "-n" and index + 1 < len(args):
            try:
                count = max(0, int(args[index + 1]))
            except ValueError:
                error("invalid line count")
                return None, []
            index += 2
        elif args[index].startswith("-n") and len(args[index]) > 2:
            try:
                count = max(0, int(args[index][2:]))
            except ValueError:
                error("invalid line count")
                return None, []
            index += 1
        else:
            paths.append(args[index])
            index += 1
    return count, paths


def cmd_head(args):
    count, paths = split_line_options(args)
    if count is None:
        return 2
    if not paths:
        path_list = ["-"]
    else:
        path_list = paths
    status = 0
    for index, path in enumerate(path_list):
        try:
            content = sys.stdin.read() if path == "-" else read_text(path)
        except OSError as exc:
            error(f"head: {path}: {exc.strerror or exc}")
            status = 1
            continue
        if len(path_list) > 1:
            print(f"{'==> ' + path + ' <=='}")
        lines = content.splitlines(True)
        sys.stdout.write("".join(lines[:count]))
    return status


def cmd_tail(args):
    count, paths = split_line_options(args)
    if count is None:
        return 2
    path_list = paths or ["-"]
    status = 0
    for path in path_list:
        try:
            content = sys.stdin.read() if path == "-" else read_text(path)
        except OSError as exc:
            error(f"tail: {path}: {exc.strerror or exc}")
            status = 1
            continue
        if len(path_list) > 1:
            print(f"==> {path} <==")
        lines = content.splitlines(True)
        sys.stdout.write("".join(lines[-count:] if count else []))
    return status


def cmd_echo(args):
    newline = True
    if args and args[0] == "-n":
        newline = False
        args = args[1:]
    sys.stdout.write(" ".join(args))
    if newline:
        sys.stdout.write("\n")
    return 0


def cmd_clear(args):
    sys.stdout.write("\033[2J\033[H")
    return 0


def cmd_whoami(args):
    print(username())
    return 0


def cmd_hostname(args):
    print(machine())
    return 0


def cmd_date(args):
    print(datetime.datetime.now().strftime("%a %b %d %H:%M:%S %Y"))
    return 0


def cmd_uname(args):
    try:
        info = os.uname()
        print(" ".join([info.sysname, info.nodename, info.release, info.version, info.machine]))
    except AttributeError:
        print(f"rumahl {machine()}")
    return 0


def cmd_env(args):
    for key, value in sorted(os.environ.items()):
        print(f"{key}={value}")
    return 0


def cmd_which(args):
    status = 0
    for name in args:
        path = shutil.which(name)
        if path:
            print(path)
        else:
            status = 1
    return status


def make_parents(path):
    parent = os.path.dirname(os.path.abspath(path))
    if parent:
        os.makedirs(parent, exist_ok=True)


def cmd_mkdir(args):
    parents = False
    paths = []
    for argument in args:
        if argument == "-p":
            parents = True
        elif argument.startswith("-"):
            error(f"mkdir: unknown option {argument}")
            return 2
        else:
            paths.append(argument)
    if not paths:
        error("mkdir: missing folder")
        return 1
    status = 0
    for path in paths:
        try:
            if parents:
                os.makedirs(path, exist_ok=True)
            else:
                os.mkdir(path)
        except OSError as exc:
            error(f"mkdir: {path}: {exc.strerror or exc}")
            status = 1
    return status


def cmd_rmdir(args):
    if not args:
        error("rmdir: missing folder")
        return 1
    status = 0
    for path in args:
        try:
            os.rmdir(path)
        except OSError as exc:
            error(f"rmdir: {path}: {exc.strerror or exc}")
            status = 1
    return status


def cmd_rm(args):
    recursive = False
    force = False
    paths = []
    for argument in args:
        if argument.startswith("-") and len(argument) > 1:
            for flag in argument[1:]:
                if flag in ("r", "R"):
                    recursive = True
                elif flag == "f":
                    force = True
                else:
                    error(f"rm: unknown option -{flag}")
                    return 2
        else:
            paths.append(argument)
    if not paths:
        if force:
            return 0
        error("rm: missing path")
        return 1
    status = 0
    for path in paths:
        if os.path.abspath(path) == os.sep:
            error("rm: refusing to remove /")
            status = 1
            continue
        try:
            if os.path.islink(path) or not os.path.isdir(path):
                os.unlink(path)
            elif recursive:
                shutil.rmtree(path)
            else:
                error(f"rm: {path}: is a folder (use -r)")
                status = 1
        except FileNotFoundError:
            if not force:
                error(f"rm: {path}: no such file or folder")
                status = 1
        except OSError as exc:
            error(f"rm: {path}: {exc.strerror or exc}")
            status = 1
    return status


def cmd_touch(args):
    if not args:
        error("touch: missing file")
        return 1
    status = 0
    for path in args:
        try:
            make_parents(path)
            if os.path.exists(path):
                os.utime(path, None)
            else:
                with open(path, "a", encoding="utf-8"):
                    pass
        except OSError as exc:
            error(f"touch: {path}: {exc.strerror or exc}")
            status = 1
    return status


def cmd_cp(args):
    recursive = False
    paths = []
    for argument in args:
        if argument in ("-r", "-R", "-a"):
            recursive = True
        elif argument.startswith("-"):
            error(f"cp: unknown option {argument}")
            return 2
        else:
            paths.append(argument)
    if len(paths) != 2:
        error("cp: use cp [-r] <source> <target>")
        return 1
    source, target = paths
    try:
        if os.path.isdir(source) and not os.path.islink(source):
            if not recursive:
                error(f"cp: {source}: is a folder (use -r)")
                return 1
            shutil.copytree(source, target, dirs_exist_ok=True)
        else:
            if os.path.isdir(target) and not os.path.islink(target):
                target = os.path.join(target, os.path.basename(source))
            make_parents(target)
            shutil.copy2(source, target)
    except OSError as exc:
        error(f"cp: {source}: {exc.strerror or exc}")
        return 1
    return 0


def cmd_mv(args):
    if len(args) != 2:
        error("mv: use mv <source> <target>")
        return 1
    source, target = args
    try:
        make_parents(target)
        shutil.move(source, target)
    except OSError as exc:
        error(f"mv: {source}: {exc.strerror or exc}")
        return 1
    return 0


def cmd_wc(args):
    counts = {"l": False, "w": False, "c": False}
    paths = []
    for argument in args:
        if argument.startswith("-") and len(argument) > 1 and all(flag in "lwc" for flag in argument[1:]):
            for flag in argument[1:]:
                counts[flag] = True
        else:
            paths.append(argument)
    if not any(counts.values()):
        counts = {"l": True, "w": True, "c": True}
    path_list = paths or ["-"]
    status = 0
    for path in path_list:
        try:
            content = sys.stdin.read() if path == "-" else read_text(path)
        except OSError as exc:
            error(f"wc: {path}: {exc.strerror or exc}")
            status = 1
            continue
        values = []
        if counts["l"]:
            values.append(str(len(content.splitlines())))
        if counts["w"]:
            values.append(str(len(content.split())))
        if counts["c"]:
            values.append(str(len(content.encode("utf-8"))))
        suffix = "" if path == "-" and not paths else f" {path}"
        print(" ".join(values) + suffix)
    return status


def cmd_grep(args):
    ignore_case = False
    line_numbers = False
    invert = False
    pattern = None
    paths = []
    for argument in args:
        if pattern is None and argument.startswith("-") and len(argument) > 1 and argument != "-":
            for flag in argument[1:]:
                if flag == "i":
                    ignore_case = True
                elif flag == "n":
                    line_numbers = True
                elif flag == "v":
                    invert = True
                else:
                    error(f"grep: unknown option -{flag}")
                    return 2
        elif pattern is None:
            pattern = argument
        else:
            paths.append(argument)
    if pattern is None:
        error("grep: missing pattern")
        return 2
    try:
        expression = re.compile(pattern, re.IGNORECASE if ignore_case else 0)
    except re.error as exc:
        error(f"grep: invalid pattern: {exc}")
        return 2
    path_list = paths or ["-"]
    multiple = len(path_list) > 1
    status = 1
    for path in path_list:
        try:
            content = sys.stdin.read() if path == "-" else read_text(path)
        except OSError as exc:
            error(f"grep: {path}: {exc.strerror or exc}")
            status = 2
            continue
        for number, line in enumerate(content.splitlines(), 1):
            matched = expression.search(line) is not None
            if matched == invert:
                continue
            prefix = ""
            if multiple:
                prefix += f"{path}:"
            if line_numbers:
                prefix += f"{number}:"
            hit = line
            if matched and not invert:
                hit = expression.sub(lambda match: paint(match.group(0), "1;31"), line)
            print(prefix + hit)
            status = 0
    return status


def cmd_find(args):
    root = args[0] if args else "."
    try:
        for directory, folders, files in os.walk(root):
            folders.sort()
            files.sort()
            for name in folders + files:
                path = os.path.normpath(os.path.join(directory, name))
                print(paint(path, entry_color(os.lstat(path).st_mode)))
    except OSError as exc:
        error(f"find: {root}: {exc.strerror or exc}")
        return 1
    return 0


def cmd_true(args):
    return 0


def cmd_false(args):
    return 1


def cmd_exit(args):
    code = 0
    if args:
        try:
            code = int(args[0])
        except ValueError:
            error(f"exit: {args[0]}: not a number")
            code = 2
    raise ShellExit(code)


def cmd_quit(args):
    raise ShellExit(0)


BUILTINS = {
    "help": lambda args: (shell_help(), 0)[1],
    "pwd": cmd_pwd,
    "cd": cmd_cd,
    "ls": cmd_ls,
    "cat": cmd_cat,
    "head": cmd_head,
    "tail": cmd_tail,
    "echo": cmd_echo,
    "clear": cmd_clear,
    "whoami": cmd_whoami,
    "hostname": cmd_hostname,
    "date": cmd_date,
    "uname": cmd_uname,
    "env": cmd_env,
    "which": cmd_which,
    "mkdir": cmd_mkdir,
    "rmdir": cmd_rmdir,
    "rm": cmd_rm,
    "touch": cmd_touch,
    "cp": cmd_cp,
    "mv": cmd_mv,
    "wc": cmd_wc,
    "grep": cmd_grep,
    "find": cmd_find,
    "true": cmd_true,
    "false": cmd_false,
    "exit": cmd_exit,
    "quit": cmd_quit,
}


def tokenize_shell(line):
    lexer = shlex.shlex(line, posix=True, punctuation_chars=True)
    lexer.whitespace_split = True
    lexer.commenters = "#"
    return list(lexer)


def expand_word(word):
    if "$" in word:
        word = os.path.expandvars(word)
    if word.startswith("~"):
        word = os.path.expanduser(word)
    return word


def run_simple(tokens):
    if not tokens:
        return 0
    tokens = [expand_word(token) for token in tokens]
    if any(token in ("|", "||", "&", "&&") for token in tokens):
        error("pipes and background commands are not built into rsh yet")
        return 2
    words = []
    stdin_path = None
    stdout_path = None
    append = False
    index = 0
    while index < len(tokens):
        token = tokens[index]
        if token in (">", ">>", "<") and index + 1 < len(tokens):
            target = tokens[index + 1]
            if token == "<":
                stdin_path = target
            else:
                stdout_path = target
                append = token == ">>"
            index += 2
        else:
            words.append(token)
            index += 1
    if not words:
        return 0
    name = words[0]
    arguments = words[1:]
    if name in BUILTINS:
        input_handle = None
        output_handle = None
        old_stdin = sys.stdin
        try:
            if stdin_path is not None:
                input_handle = open(stdin_path, "r", encoding="utf-8", errors="replace")
                sys.stdin = input_handle
            if stdout_path is not None:
                output_handle = open(stdout_path, "a" if append else "w", encoding="utf-8")
            with contextlib.ExitStack() as stack:
                if output_handle is not None:
                    stack.enter_context(contextlib.redirect_stdout(output_handle))
                return BUILTINS[name](arguments) or 0
        except OSError as exc:
            error(f"{name}: {exc.strerror or exc}")
            return 1
        finally:
            sys.stdin = old_stdin
            if input_handle is not None:
                input_handle.close()
            if output_handle is not None:
                output_handle.close()
    if name in ("rumahl", "rml", "rsh"):
        tool = os.path.join(script_directory(), name)
        if not os.path.exists(tool):
            error(f"{name} is not available in this session")
            return 127
        command = [tool, *arguments]
    else:
        if "/" in name:
            command = [name, *arguments]
        else:
            found = shutil.which(name)
            if not found:
                print(f"rsh: command not found: {name}", file=sys.stderr)
                print("Try 'help' for the commands built into Rumahl Shell.", file=sys.stderr)
                return 127
            command = [found, *arguments]
    input_handle = None
    output_handle = None
    try:
        if stdin_path is not None:
            input_handle = open(stdin_path, "r", encoding="utf-8", errors="replace")
        if stdout_path is not None:
            output_handle = open(stdout_path, "a" if append else "w", encoding="utf-8")
        result = subprocess.run(
            command,
            stdin=input_handle,
            stdout=output_handle,
        )
        return result.returncode or 0
    except OSError as exc:
        error(f"{name}: {exc.strerror or exc}")
        return 126
    except KeyboardInterrupt:
        print()
        return 130
    finally:
        if input_handle is not None:
            input_handle.close()
        if output_handle is not None:
            output_handle.close()


def execute_line(line):
    global shell_status
    try:
        tokens = tokenize_shell(line)
    except ValueError as exc:
        error(f"cannot parse command: {exc}")
        shell_status = 2
        return 2
    if not tokens:
        return shell_status
    commands = []
    current = []
    for token in tokens:
        if token == ";":
            if current:
                commands.append(current)
                current = []
        else:
            current.append(token)
    if current:
        commands.append(current)
    for command in commands:
        shell_status = run_simple(command)
    return shell_status


def shell_prompt():
    try:
        current = os.getcwd()
    except OSError:
        current = "/"
    home = os.environ.get("HOME")
    shown = current
    if home and (current == home or current.startswith(home + os.sep)):
        shown = "~" + current[len(home):]
    return f"{paint(f'{username()}@{machine()}', '1;32')}:{paint(shown, '1;34')}$ "


def interactive_shell():
    global shell_status
    shell_status = 0
    while True:
        try:
            line = input(shell_prompt())
        except EOFError:
            print()
            return shell_status
        except KeyboardInterrupt:
            print()
            shell_status = 130
            continue
        try:
            execute_line(line)
        except ShellExit as stopped:
            return stopped.code
        except KeyboardInterrupt:
            print()
            shell_status = 130


def execute_script(text):
    global shell_status
    shell_status = 0
    try:
        for line in text.splitlines():
            stripped = line.strip()
            if not stripped or stripped.startswith("#"):
                continue
            execute_line(stripped)
    except ShellExit as stopped:
        return stopped.code
    return shell_status


def main_rsh(args):
    if args and args[0] in ("--help", "-h"):
        print(rsh_usage())
        return 0
    if args and args[0] in ("--version", "-V"):
        print(f"Rumahl Shell (rumahl OS {os_version()})")
        return 0
    os.environ["RUMAHL_SHELL"] = "rsh"
    if args and args[0] in ("-c", "-lc"):
        if len(args) < 2:
            error("rsh: -c requires a command")
            return 2
        return execute_script(args[1])
    if args:
        script = args[0]
        try:
            text = read_text(script)
        except OSError as exc:
            error(f"rsh: {script}: {exc.strerror or exc}")
            return 127
        return execute_script(text)
    return interactive_shell()


def main():
    prog = os.path.basename(sys.argv[0])
    if prog == "rsh":
        return main_rsh(sys.argv[1:])
    return main_cli(prog, sys.argv[1:])


if __name__ == "__main__":
    raise SystemExit(main())
