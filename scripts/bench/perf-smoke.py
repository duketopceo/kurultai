#!/usr/bin/env python3
"""Local reproducibility harness for Kurultai performance and search limits.

The harness always builds its own temporary store from a deterministic fixture.
It never reads or writes a configured Kurultai store.

Examples:
    python3 scripts/bench/perf-smoke.py --size
    python3 scripts/bench/perf-smoke.py --binary target/release/kurultai \
        --baseline /path/to/kurultai-f3b3e80 --json /tmp/perf.json
    python3 scripts/bench/perf-smoke.py --binary target/release/kurultai \
        --correctness-only
"""
from __future__ import annotations

import argparse
import concurrent.futures
import hashlib
import json
import math
import os
import random
import re
import select
import shutil
import signal
import socket
import sqlite3
import statistics
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request
from pathlib import Path
from typing import Callable

DEFAULT_SEED = 20261228
DEFAULT_FILES = 800
DEFAULT_PARAGRAPHS = 10
DEFAULT_WORDS = 110
DEFAULT_NOISY_FILES = 30
DEFAULT_QUERY = "memory"
CLEAN_KEYS = {
    "OPENROUTER_API_KEY",
    "KURULTAI_API_KEY",
    "PERPLEXITY_API_KEY",
    "KURULTAI_AGENT_KEY",
}
WORDS = (
    "memory search pipeline knowledge agent index vault sqlite retrieval vector token board "
    "thread workspace context source citation document archive system latency storage query "
    "ranking hybrid filter cache write read update sync corpus benchmark meet project report "
    "service local remote health status metrics graph ontology person note task calendar email "
    "message gateway route policy schema migration backup restore export import pack record "
    "quality trust lane quarantine promote audit score rank result excerpt chunk field type "
    "table row column key value file folder markdown json code repo branch commit review test "
    "build deploy server client interface socket protocol request response timeout retry error "
    "warning info debug trace span counter histogram sample median limit offset cursor page"
).split()


class HarnessError(RuntimeError):
    """A clear, user-facing harness failure."""


def load_avg() -> list[float] | None:
    try:
        return [round(x, 2) for x in os.getloadavg()]
    except OSError:
        return None


def summary(values: list[float]) -> dict:
    if not values:
        return {"n": 0, "min_ms": 0.0, "p50_ms": 0.0, "p95_ms": 0.0, "max_ms": 0.0, "mean_ms": 0.0}
    ordered = sorted(values)

    def pct(p: float) -> float:
        i = min(len(ordered) - 1, max(0, int((len(ordered) - 1) * p)))
        return ordered[i]

    return {
        "n": len(ordered),
        "min_ms": round(ordered[0], 2),
        "p50_ms": round(pct(0.5), 2),
        "p95_ms": round(pct(0.95), 2),
        "max_ms": round(ordered[-1], 2),
        "mean_ms": round(statistics.mean(ordered), 2),
    }


def clean_env(home: Path, config: Path) -> dict[str, str]:
    env = {
        k: v
        for k, v in os.environ.items()
        if k not in CLEAN_KEYS and not k.startswith("KURULTAI_")
    }
    env.update(
        {
            "HOME": str(home),
            "KURULTAI_CONFIG": str(config),
            "KURULTAI_PLAIN": "1",
            "NO_COLOR": "1",
            "RUST_LOG": "error",
        }
    )
    return env


def make_doc(rng: random.Random, doc_id: int, paragraphs: int, words_per_para: int) -> str:
    lines = [
        "---",
        f"title: Benchmark Document {doc_id:04d}",
        "tags: [bench, memory, engineering]",
        "---",
        "",
        "#bench #memory #engineering",
        "",
        f"# Benchmark Document {doc_id:04d}",
        "",
    ]
    for p in range(paragraphs):
        body = " ".join(rng.choice(WORDS) for _ in range(words_per_para))
        lines.append(f"Paragraph {p + 1} document {doc_id:04d}. {body}.")
        lines.append("")
    return "\n".join(lines)


def make_noise_doc(doc_id: int) -> str:
    repeated = " ".join(["memory"] * 24)
    return "\n".join(
        [
            "---",
            f"title: memory memory memory pond noise {doc_id:04d}",
            "tags: [pond, memory, noise]",
            "---",
            "",
            f"# Pond noise {doc_id:04d}",
            "",
            f"memory memory memory {repeated}",
            "",
        ]
    )


def expected_note_atoms(paragraphs: int, words: int, files: int) -> int:
    # The generator emits one 400-word-chunked markdown body per note:
    # 3 tag words, 4 title words, then 4 lead-in words + body words per paragraph.
    words_per_doc = 3 + 4 + paragraphs * (4 + words)
    chunks = math.ceil(words_per_doc / 400)
    return files * chunks


def generate_fixture(
    fixture_root: Path,
    files: int,
    paragraphs: int,
    words: int,
    noisy_files: int,
    seed: int,
) -> dict:
    notes = fixture_root / "notes"
    pond = fixture_root / "pond"
    notes.mkdir(parents=True)
    pond.mkdir(parents=True)
    rng = random.Random(seed)
    for i in range(1, files + 1):
        (notes / f"bench-doc-{i:04d}.md").write_text(
            make_doc(rng, i, paragraphs, words), encoding="utf-8"
        )
    for i in range(1, noisy_files + 1):
        (pond / f"pond-noise-{i:04d}.md").write_text(make_noise_doc(i), encoding="utf-8")

    digest = hashlib.sha256()
    total_bytes = 0
    for path in sorted(fixture_root.rglob("*.md")):
        rel = path.relative_to(fixture_root).as_posix().encode()
        data = path.read_bytes()
        total_bytes += len(data)
        digest.update(rel)
        digest.update(b"\0")
        digest.update(data)
        digest.update(b"\0")
    expected_atoms = expected_note_atoms(paragraphs, words, files) + noisy_files
    return {
        "seed": seed,
        "files": files,
        "noisy_files": noisy_files,
        "paragraphs": paragraphs,
        "words": words,
        "bytes": total_bytes,
        "sha256": digest.hexdigest(),
        "expected_atoms": expected_atoms,
    }


def normalize_fixture_store(
    store: Path, expected_atoms: int | None, expected_noisy: int
) -> dict:
    """Make the fixture match the documented store shape.

    The markdown quality gate quarantines repeated-noise pond documents during a
    normal index. The benchmark fixture represents trusted pond noise from an
    existing store, so promote only that generated source and verify the counts.
    """
    try:
        conn = sqlite3.connect(str(store))
        try:
            total = conn.execute("SELECT COUNT(*) FROM knowledge_atoms").fetchone()[0]
            pond = conn.execute(
                "SELECT COUNT(*) FROM knowledge_atoms WHERE source = 'pond'"
            ).fetchone()[0]
            if (expected_atoms is not None and total != expected_atoms) or pond != expected_noisy:
                raise HarnessError(
                    "fixture store shape mismatch: "
                    f"atoms={total} expected={expected_atoms}, "
                    f"pond={pond} expected={expected_noisy}"
                )
            conn.execute("UPDATE knowledge_atoms SET trust_lane = 'trusted' WHERE source = 'pond'")
            conn.commit()
            remaining = conn.execute(
                "SELECT COUNT(*) FROM knowledge_atoms WHERE source = 'pond' "
                "AND trust_lane != 'trusted'"
            ).fetchone()[0]
            if remaining:
                raise HarnessError(f"fixture pond promotion left {remaining} untrusted atoms")
        finally:
            conn.close()
    except sqlite3.Error as exc:
        raise HarnessError(f"fixture store normalization failed: {exc}") from exc
    return {"atoms": total, "trusted_pond": pond}


def write_config(path: Path, store: Path, corpus: Path) -> None:
    path.write_text(
        'environment = "dev"\n\n'
        "[storage]\n"
        f'path = "{store}"\n\n'
        "[sources.notes]\n"
        "enabled = true\n"
        'kind = "markdown"\n'
        f'root_path = "{corpus / "notes"}"\n'
        "poll_interval_secs = 3600\n\n"
        "[sources.pond]\n"
        "enabled = true\n"
        'kind = "markdown"\n'
        f'root_path = "{corpus / "pond"}"\n'
        "poll_interval_secs = 3600\n\n"
        "[embed]\n"
        'model = "openai/text-embedding-3-large"\n'
        "dimension = 3072\n",
        encoding="utf-8",
    )


def parse_rss_time(path: Path) -> dict:
    try:
        text = path.read_text(encoding="utf-8")
    except OSError:
        return {}
    out: dict = {}
    m = re.search(r"([\d.]+)\s+real", text)
    if m:
        out["time_real_s"] = float(m.group(1))
    m = re.search(r"(\d+)\s+maximum resident set size", text)
    if m:
        out["max_rss_mb"] = round(int(m.group(1)) / (1024 * 1024), 1)
    return out


def binary_info(path: Path, version_output: str) -> dict:
    return {
        "path": str(path),
        "version": version_output.strip(),
        "size_bytes": path.stat().st_size,
        "sha256": hashlib.sha256(path.read_bytes()).hexdigest(),
    }


def parse_index_output(stdout: str) -> dict:
    lines = []
    for m in re.finditer(r"(.+?)\s+— fetched (\d+), indexed (\d+) \((\d+)ms\)", stdout):
        lines.append(
            {
                "source": m.group(1),
                "fetched": int(m.group(2)),
                "indexed": int(m.group(3)),
                "internal_ms": int(m.group(4)),
            }
        )
    return {
        "sources": lines,
        "fetched": sum(x["fetched"] for x in lines),
        "indexed": sum(x["indexed"] for x in lines),
        "internal_ms": sum(x["internal_ms"] for x in lines),
    }


def count_results(stdout: str) -> int:
    if "No results." in stdout:
        return 0
    return len(re.findall(r"^\s{2}\[[0-9.]+\]", stdout, re.M))


def status_atom_count(stdout: str) -> int | None:
    m = re.search(r"Atoms:\s+(\d+)", stdout)
    return int(m.group(1)) if m else None


def coerce_int(value: object) -> int | None:
    if isinstance(value, bool):
        return None
    if isinstance(value, int):
        return value
    if isinstance(value, str):
        try:
            return int(value.strip())
        except ValueError:
            return None
    return None


def status_atom_count_json(payload: object) -> int | None:
    if not isinstance(payload, dict):
        return None
    for key in ("atoms", "atom_count"):
        value = payload.get(key)
        n = coerce_int(value)
        if n is not None:
            return n
        if isinstance(value, dict):
            for inner in ("total", "count"):
                n = coerce_int(value.get(inner))
                if n is not None:
                    return n
    return None


class Session:
    def __init__(self, tag: str, binary: Path, version: str, base: Path, fixture: Path):
        self.tag = tag
        self.binary = binary
        self.info = binary_info(binary, version)
        self.base = base
        self.base.mkdir(parents=True)
        self.corpus = self.base / "corpus"
        shutil.copytree(fixture, self.corpus)
        self.home = self.base / "home"
        self.home.mkdir()
        self.out = self.base / "out"
        self.out.mkdir()
        self.store = self.base / "main-store.db"
        self.config = self.base / "main-config.toml"
        self.env = clean_env(self.home, self.config)

    def config_for(self, store: Path, name: str) -> Path:
        path = self.base / f"{name}.toml"
        write_config(path, store, self.corpus)
        return path

    def run(
        self,
        args: list[str],
        *,
        config: Path | None = None,
        timeout: float = 300.0,
        timed: bool = False,
        allow_failure: bool = False,
    ) -> dict:
        cfg = config or self.config
        env = dict(self.env)
        env["KURULTAI_CONFIG"] = str(cfg)
        cmd = [str(self.binary), "--config", str(cfg), *args]
        tfile: Path | None = None
        if timed and Path("/usr/bin/time").exists():
            tfile = self.out / f"time-{time.time_ns()}.txt"
            cmd = ["/usr/bin/time", "-l", "-o", str(tfile), *cmd]
        t0 = time.perf_counter()
        try:
            proc = subprocess.run(
                cmd,
                env=env,
                capture_output=True,
                text=True,
                timeout=timeout,
            )
            wall_ms = (time.perf_counter() - t0) * 1000.0
            result = {
                "rc": proc.returncode,
                "wall_ms": round(wall_ms, 2),
                "stdout": proc.stdout,
                "stderr": proc.stderr,
                "timed_out": False,
            }
        except subprocess.TimeoutExpired as exc:
            wall_ms = (time.perf_counter() - t0) * 1000.0
            result = {
                "rc": 124,
                "wall_ms": round(wall_ms, 2),
                "stdout": exc.stdout or "",
                "stderr": exc.stderr or "",
                "timed_out": True,
                "error": f"timeout after {timeout}s",
            }
        extra = parse_rss_time(tfile) if tfile else {}
        if tfile and tfile.exists():
            tfile.unlink()
        result.update(extra)
        if not allow_failure and result["rc"] != 0:
            raise HarnessError(
                f"{self.tag} {' '.join(args)} exited {result['rc']}: {result['stderr'][-500:]}"
            )
        return result


def validate_binary(path: Path) -> str:
    if not path.is_file():
        raise HarnessError(f"binary not found: {path}")
    if not os.access(path, os.X_OK):
        raise HarnessError(f"binary is not executable: {path}")
    try:
        proc = subprocess.run(
            [str(path), "--version"], capture_output=True, text=True, timeout=10
        )
    except (OSError, subprocess.TimeoutExpired) as exc:
        raise HarnessError(f"binary failed to run: {path}: {exc}") from exc
    if proc.returncode != 0:
        raise HarnessError(
            f"binary --version exited {proc.returncode}: {proc.stderr.strip() or proc.stdout.strip()}"
        )
    return proc.stdout


def default_release_binary() -> Path:
    name = "kurultai.exe" if os.name == "nt" else "kurultai"
    return Path(os.environ.get("CARGO_TARGET_DIR", "target")) / "release" / name


def kill_process_tree(proc: subprocess.Popen[str]) -> None:
    if os.name == "nt":
        try:
            subprocess.run(
                ["taskkill", "/F", "/T", "/PID", str(proc.pid)],
                capture_output=True,
                timeout=10,
                check=False,
            )
        except (OSError, subprocess.TimeoutExpired):
            pass
        try:
            proc.kill()
        except OSError:
            pass
        return
    try:
        os.killpg(proc.pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
    except OSError:
        try:
            proc.kill()
        except OSError:
            pass


def run_in_process_tree(command: list[str], timeout: float) -> subprocess.CompletedProcess[str]:
    kwargs = (
        {"creationflags": subprocess.CREATE_NEW_PROCESS_GROUP}
        if os.name == "nt"
        else {"start_new_session": True}
    )
    proc = subprocess.Popen(
        command,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        **kwargs,
    )
    try:
        stdout, stderr = proc.communicate(timeout=timeout)
    except BaseException:
        # cargo-bloat spawns cargo build; restore only after the whole tree exits.
        kill_process_tree(proc)
        try:
            proc.communicate(timeout=5)
        except (OSError, subprocess.SubprocessError):
            pass
        raise
    return subprocess.CompletedProcess(command, proc.returncode, stdout, stderr)


def write_json_result(path: Path, payload: dict) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(payload, indent=2), encoding="utf-8")
    print(f"json: {path}")


def fail(message: str) -> int:
    print(f"error: {message}", file=sys.stderr)
    return 2


def mib(byte_count: int) -> float:
    return round(byte_count / (1024 * 1024), 2)


def run_size(args: argparse.Namespace) -> int:
    if not shutil.which("cargo-bloat"):
        return fail(
            "cargo-bloat not found on PATH; install with `cargo install cargo-bloat --locked`"
        )
    try:
        version = validate_binary(args.binary).strip()
    except HarnessError as exc:
        return fail(str(exc))

    workspace_binary = default_release_binary()
    if args.binary.resolve() != workspace_binary.resolve():
        return fail(
            f"--binary must resolve to the workspace release binary: {workspace_binary}"
        )
    size_bytes = args.binary.stat().st_size
    # cargo bloat forces CARGO_PROFILE_RELEASE_STRIP=false and overwrites the
    # workspace release binary. Preserve it so the release artifact stays intact.
    had_workspace_binary = workspace_binary.is_file()
    backup = (
        tempfile.TemporaryDirectory(
            prefix=".kurultai-size-backup-",
            dir=workspace_binary.parent,
            ignore_cleanup_errors=True,
        )
        if had_workspace_binary
        else None
    )
    backup_path = Path(backup.name) / workspace_binary.name if backup else None
    backup_ready = False
    command = [
        "cargo",
        "bloat",
        "--release",
        "--locked",
        "--crates",
        "--message-format",
        "json",
        "-n",
        "0",
    ]
    try:
        if backup_path is not None:
            shutil.copy2(workspace_binary, backup_path)
            backup_ready = True
        proc = run_in_process_tree(command, args.timeout)
    except (OSError, subprocess.TimeoutExpired) as exc:
        if backup_path is not None and not backup_ready:
            return fail(f"could not back up {workspace_binary}: {exc}")
        return fail(f"cargo bloat failed to run: {exc}")
    finally:
        if backup_ready:
            os.replace(backup_path, workspace_binary)
        elif not had_workspace_binary and workspace_binary.exists():
            workspace_binary.unlink()
        if backup is not None:
            backup.cleanup()
    if proc.returncode != 0:
        detail = (proc.stderr or proc.stdout).strip()[-2000:]
        return fail(f"cargo bloat exited {proc.returncode}: {detail}")
    try:
        bloat = json.loads(proc.stdout)
        raw_crates = bloat["crates"]
        if not isinstance(raw_crates, list):
            raise ValueError("crates is not a list")
        crates = []
        for crate in raw_crates:
            crate_bytes = int(crate["size"])
            crates.append(
                {
                    "name": str(crate["name"]),
                    "bytes": crate_bytes,
                    "mib": mib(crate_bytes),
                }
            )
        crates.sort(key=lambda crate: crate["bytes"], reverse=True)
        bloat_file_size = int(bloat["file-size"])
        text_section_size = int(bloat["text-section-size"])
    except (KeyError, TypeError, ValueError) as exc:
        return fail(f"cargo bloat returned unexpected JSON: {exc}")

    result = {
        "harness": "kurultai-perf-smoke",
        "mode": "size",
        "started_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "binary": {
            "path": str(args.binary.resolve()),
            "version": version,
            "bytes": size_bytes,
            "mib": mib(size_bytes),
        },
        "host": {
            "platform": sys.platform,
            "cpu_count": os.cpu_count(),
            "load_avg": load_avg(),
        },
        "cargo_bloat": {
            "command": command,
            "analysis_file_size_bytes": bloat_file_size,
            "analysis_file_size_mib": mib(bloat_file_size),
            "text_section_size_bytes": text_section_size,
            "text_section_size_mib": mib(text_section_size),
            "crates": crates,
        },
        "ok": True,
    }
    print(f"binary: {args.binary}")
    print(f"binary size: {size_bytes} bytes ({mib(size_bytes):.2f} MiB)")
    print(
        f"cargo bloat analysis (unstripped): file-size={bloat_file_size} bytes "
        f"({mib(bloat_file_size):.2f} MiB); "
        f"text-section={text_section_size} bytes ({mib(text_section_size):.2f} MiB)"
    )
    top = crates[:12]
    print(f"top crates ({len(top)} of {len(crates)}):")
    for crate in top:
        print(f"  {crate['name']}: {crate['bytes']} bytes ({crate['mib']:.2f} MiB)")
    if args.json:
        write_json_result(args.json, result)
    return 0


def free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.bind(("127.0.0.1", 0))
        return int(sock.getsockname()[1])


def port_closed(port: int) -> bool:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.settimeout(0.1)
        return sock.connect_ex(("127.0.0.1", port)) != 0


def rss_mb(pid: int) -> float | None:
    try:
        out = subprocess.check_output(
            ["ps", "-o", "rss=", "-p", str(pid)], text=True, timeout=2
        ).strip()
        return round(int(out) / 1024, 1) if out else None
    except (OSError, subprocess.SubprocessError, ValueError):
        return None


def http_json(url: str, timeout: float = 15.0) -> tuple[float, int, object, bytes]:
    t0 = time.perf_counter()
    try:
        with urllib.request.urlopen(url, timeout=timeout) as resp:
            data = resp.read()
            status = resp.status
    except urllib.error.HTTPError as exc:
        data = exc.read()
        return (time.perf_counter() - t0) * 1000.0, exc.code, None, data
    except Exception as exc:  # connection failures are recorded as errors
        return (time.perf_counter() - t0) * 1000.0, 0, None, str(exc).encode()
    ms = (time.perf_counter() - t0) * 1000.0
    try:
        payload = json.loads(data)
    except json.JSONDecodeError:
        payload = None
    return ms, status, payload, data


def wait_http_status(port: int, timeout: float = 20.0) -> tuple[float, int, int]:
    t0 = time.perf_counter()
    url = f"http://127.0.0.1:{port}/api/status"
    last_error = "not attempted"
    while time.perf_counter() - t0 < timeout:
        try:
            with urllib.request.urlopen(url, timeout=1.0) as resp:
                body = resp.read()
                return (time.perf_counter() - t0) * 1000.0, resp.status, len(body)
        except Exception as exc:
            last_error = str(exc)
            time.sleep(0.01)
    raise HarnessError(f"daemon on port {port} not ready in {timeout}s: {last_error}")


class Daemon:
    def __init__(self, session: Session, port: int, tag: str):
        self.session = session
        self.port = port
        self.tag = tag
        self.log_path = session.out / f"{tag}-daemon.log"
        self.log = None
        self.proc: subprocess.Popen | None = None
        self.spawn_t0 = 0.0

    def start(self) -> None:
        self.log = self.log_path.open("w", encoding="utf-8")
        cmd = [
            str(self.session.binary),
            "--config",
            str(self.session.config),
            "daemon",
            "--port",
            str(self.port),
            "--no-poll",
            "--no-watch",
            "--bind",
            "127.0.0.1",
        ]
        self.spawn_t0 = time.perf_counter()
        self.proc = subprocess.Popen(
            cmd,
            env=self.session.env,
            stdout=self.log,
            stderr=subprocess.STDOUT,
            text=True,
        )

    def stop(self) -> None:
        if self.proc is not None:
            try:
                self.proc.send_signal(signal.SIGTERM)
                self.proc.wait(timeout=5)
            except Exception:
                try:
                    self.proc.kill()
                    self.proc.wait(timeout=3)
                except Exception:
                    pass
        if self.log is not None:
            try:
                self.log.close()
            except OSError:
                pass
        deadline = time.time() + 5
        while time.time() < deadline and not port_closed(self.port):
            time.sleep(0.05)


class McpServer:
    def __init__(self, session: Session, tag: str):
        self.session = session
        self.log_path = session.out / f"{tag}-mcp-stderr.log"
        self.stderr = self.log_path.open("w", encoding="utf-8")
        cmd = [str(session.binary), "--config", str(session.config), "mcp"]
        self.proc = subprocess.Popen(
            cmd,
            env=session.env,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=self.stderr,
            text=True,
            bufsize=1,
        )
        self.next_id = 1
        self.buffer = ""

    def _read_message(self, deadline: float) -> dict:
        assert self.proc.stdout is not None
        fd = self.proc.stdout.fileno()
        while True:
            while "\n" in self.buffer:
                line, self.buffer = self.buffer.split("\n", 1)
                line = line.strip()
                if not line:
                    continue
                try:
                    msg = json.loads(line)
                except json.JSONDecodeError:
                    continue
                if isinstance(msg, dict):
                    return msg
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise HarnessError(f"{self.session.tag} MCP response timeout")
            ready, _, _ = select.select([fd], [], [], min(remaining, 0.5))
            if not ready:
                if self.proc.poll() is not None:
                    raise HarnessError(
                        f"{self.session.tag} MCP exited {self.proc.returncode}"
                    )
                continue
            chunk = os.read(fd, 65536).decode("utf-8", errors="replace")
            if not chunk:
                raise HarnessError(f"{self.session.tag} MCP closed stdout")
            self.buffer += chunk

    def rpc(self, method: str, params: dict, timeout: float = 30.0) -> tuple[dict, float]:
        assert self.proc.stdin is not None
        msg_id = self.next_id
        self.next_id += 1
        payload = {"jsonrpc": "2.0", "id": msg_id, "method": method, "params": params}
        t0 = time.perf_counter()
        self.proc.stdin.write(json.dumps(payload) + "\n")
        self.proc.stdin.flush()
        deadline = time.monotonic() + timeout
        while True:
            msg = self._read_message(deadline)
            if msg.get("id") == msg_id:
                return msg, (time.perf_counter() - t0) * 1000.0

    def notify(self, method: str, params: dict | None = None) -> None:
        assert self.proc.stdin is not None
        payload: dict = {"jsonrpc": "2.0", "method": method}
        if params is not None:
            payload["params"] = params
        self.proc.stdin.write(json.dumps(payload) + "\n")
        self.proc.stdin.flush()

    def close(self) -> None:
        try:
            if self.proc.stdin is not None:
                self.proc.stdin.close()
        except OSError:
            pass
        try:
            self.proc.send_signal(signal.SIGTERM)
            self.proc.wait(timeout=3)
        except Exception:
            try:
                self.proc.kill()
                self.proc.wait(timeout=2)
            except Exception:
                pass
        try:
            self.stderr.close()
        except OSError:
            pass


def mcp_first_search(session: Session, run_index: int, timeout: float, query: str) -> dict:
    server = McpServer(session, f"mcp-{run_index}")
    try:
        init_msg, init_ms = server.rpc(
            "initialize",
            {
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": {"name": "kurultai-perf-smoke", "version": "1.0.0"},
            },
            timeout=timeout,
        )
        server.notify("notifications/initialized")
        list_msg, list_ms = server.rpc("tools/list", {}, timeout=timeout)
        tools = list_msg.get("result", {}).get("tools", [])
        search_msg, first_ms = server.rpc(
            "tools/call",
            {"name": "search", "arguments": {"query": query, "limit": 10}},
            timeout=timeout,
        )
        content = search_msg.get("result", {}).get("content", [])
        text = "".join(
            c.get("text", "") for c in content if isinstance(c, dict)
        )
        try:
            parsed = json.loads(text)
            result_count = len(parsed) if isinstance(parsed, list) else None
            search_valid = isinstance(parsed, list)
        except json.JSONDecodeError:
            result_count = None
            search_valid = False
        is_error = bool(search_msg.get("result", {}).get("isError"))
        errors = []
        if init_msg.get("error"):
            errors.append(f"initialize: {init_msg['error']}")
        if list_msg.get("error"):
            errors.append(f"tools/list: {list_msg['error']}")
        if search_msg.get("error"):
            errors.append(f"search: {search_msg['error']}")
        if is_error:
            errors.append(f"search tool error: {text[:200]}")
        return {
            "run": run_index,
            "init_ms": round(init_ms, 2),
            "tools_list_ms": round(list_ms, 2),
            "ready_ms": round(init_ms + list_ms, 2),
            "tool_count": len(tools),
            "first_search_ms": round(first_ms, 2),
            "result_count": result_count,
            "first_search_ok": search_valid and not is_error and not errors,
            "rss_mb": rss_mb(server.proc.pid),
            "errors": errors,
        }
    finally:
        server.close()


class Harness:
    def __init__(self, args: argparse.Namespace, tmp: Path, sessions: list[Session], fixture: dict):
        self.args = args
        self.tmp = tmp
        self.sessions = sessions
        self.by_tag = {s.tag: s for s in sessions}
        self.primary = sessions[0].tag
        self.fixture = fixture
        self.result: dict = {
            "harness": "kurultai-perf-smoke",
            "started_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
            "fixture": fixture,
            "query": args.query,
            "host": {
                "platform": sys.platform,
                "cpu_count": os.cpu_count(),
                "load_avg_start": load_avg(),
                "max_load": args.max_load,
            },
            "binaries": {s.tag: s.info for s in sessions},
            "phases": {},
            "correctness": {},
        }

    def ordered_sessions(self, index: int) -> list[Session]:
        return self.sessions if index % 2 == 0 else list(reversed(self.sessions))

    def timing_allowed(self) -> bool:
        la = load_avg()
        if la is None or self.args.max_load is None:
            return True
        return la[0] <= self.args.max_load

    def prepopulate(self, timed: bool = False) -> dict:
        phase: dict = {"runs": {}, "errors": {}}
        for session in self.sessions:
            config = session.config_for(session.store, "main-config")
            session.config = config
            run = session.run(["index", "--full"], config=config, timed=timed)
            parsed = parse_index_output(run["stdout"])
            normalize_fixture_store(
                session.store,
                self.fixture["expected_atoms"],
                self.fixture["noisy_files"],
            )
            status = session.run(["status"], config=config)
            atoms = status_atom_count(status["stdout"])
            expected = self.fixture["expected_atoms"]
            ok = (
                run["rc"] == 0
                and parsed["indexed"] == expected
                and atoms == expected
            )
            phase["runs"][session.tag] = {
                "rc": run["rc"],
                "wall_ms": run["wall_ms"],
                "max_rss_mb": run.get("max_rss_mb"),
                "indexed": parsed["indexed"],
                "status_atoms": atoms,
                "expected_atoms": expected,
                "ok": ok,
            }
            self.result["correctness"].setdefault(session.tag, {})["fixture_atoms"] = ok
            if not ok:
                phase["errors"][session.tag] = (
                    f"expected indexed/status atoms={expected}, got "
                    f"indexed={parsed['indexed']} status={atoms}"
                )
        self.result["phases"]["prepopulate"] = phase
        return phase

    def phase_cold_index(self) -> None:
        runs: dict[str, list[dict]] = {s.tag: [] for s in self.sessions}
        cold_data: dict[str, list[Path]] = {s.tag: [] for s in self.sessions}
        expected = self.fixture["expected_atoms"]
        for rep in range(self.args.cold_runs):
            for session in self.ordered_sessions(rep):
                store = session.base / f"cold-{rep}.db"
                config = session.config_for(store, f"cold-{rep}")
                run = session.run(
                    ["index", "--full"], config=config, timed=True, timeout=self.args.timeout
                )
                parsed = parse_index_output(run["stdout"])
                normalize_fixture_store(
                    store, expected, self.fixture["noisy_files"]
                )
                runs[session.tag].append(
                    {
                        "run": rep + 1,
                        "rc": run["rc"],
                        "wall_ms": run["wall_ms"],
                        "max_rss_mb": run.get("max_rss_mb"),
                        "indexed": parsed["indexed"],
                        "internal_ms": parsed["internal_ms"],
                        "ok": run["rc"] == 0 and parsed["indexed"] == expected,
                    }
                )
                cold_data[session.tag].append(store)
        for session in self.sessions:
            # Keep the first cold store for the later phases.
            if cold_data[session.tag]:
                session.store = cold_data[session.tag][0]
                session.config = session.config_for(session.store, "main-config")
                status = session.run(["status"], config=session.config)
                atoms = status_atom_count(status["stdout"])
                ok = status["rc"] == 0 and atoms == expected
                self.result["correctness"].setdefault(session.tag, {})["fixture_atoms"] = ok
                if not ok:
                    self.result["phases"].setdefault("cold_full_index", {}).setdefault(
                        session.tag, {"errors": 0}
                    )["fixture_error"] = f"expected status atoms={expected}, got {atoms}"
        self.result["phases"]["cold_full_index"] = {
            tag: {
                "runs": items,
                "wall_ms": summary([r["wall_ms"] for r in items if r["ok"]]),
                "errors": sum(1 for r in items if not r["ok"]),
            }
            for tag, items in runs.items()
        }

    def phase_noop_index(self) -> None:
        before: dict[str, int | None] = {}
        for session in self.sessions:
            status = session.run(["status"])
            before[session.tag] = status_atom_count(status["stdout"])
        runs: dict[str, list[dict]] = {s.tag: [] for s in self.sessions}
        for rep in range(self.args.noop_runs):
            for session in self.ordered_sessions(rep):
                run = session.run(["index"], timed=True, timeout=self.args.timeout)
                parsed = parse_index_output(run["stdout"])
                normalize_fixture_store(session.store, None, self.fixture["noisy_files"])
                runs[session.tag].append(
                    {
                        "run": rep + 1,
                        "rc": run["rc"],
                        "wall_ms": run["wall_ms"],
                        "max_rss_mb": run.get("max_rss_mb"),
                        "fetched": parsed["fetched"],
                        "indexed": parsed["indexed"],
                        "internal_ms": parsed["internal_ms"],
                        "ok": run["rc"] == 0 and parsed["indexed"] == 0,
                    }
                )
        after: dict[str, int | None] = {}
        for session in self.sessions:
            status = session.run(["status"])
            after[session.tag] = status_atom_count(status["stdout"])
            self.result["correctness"].setdefault(session.tag, {})["noop_atoms_unchanged"] = (
                before[session.tag] is not None and before[session.tag] == after[session.tag]
            )
            self.result["correctness"][session.tag]["noop_zero_writes"] = all(
                r["ok"] for r in runs[session.tag]
            )
        self.result["phases"]["noop_index"] = {
            tag: {
                "atoms_before": before[tag],
                "atoms_after": after[tag],
                "runs": items,
                "wall_ms": summary([r["wall_ms"] for r in items if r["ok"]]),
                "errors": sum(1 for r in items if not r["ok"]),
            }
            for tag, items in runs.items()
        }

    def phase_one_file_incremental(self) -> None:
        runs: dict[str, list[dict]] = {s.tag: [] for s in self.sessions}
        expected = expected_note_atoms(self.args.paragraphs, self.args.words, 1)
        for rep in range(self.args.incremental_runs):
            for session in self.ordered_sessions(rep):
                doc = session.corpus / "notes" / f"bench-doc-{rep + 10:04d}.md"
                text = doc.read_text(encoding="utf-8")
                doc.write_text(
                    text.replace(
                        "Paragraph 1 document", "Paragraph 9 document", 1
                    ),
                    encoding="utf-8",
                )
                run = session.run(["index"], timed=True, timeout=self.args.timeout)
                parsed = parse_index_output(run["stdout"])
                normalize_fixture_store(session.store, None, self.fixture["noisy_files"])
                runs[session.tag].append(
                    {
                        "run": rep + 1,
                        "rc": run["rc"],
                        "wall_ms": run["wall_ms"],
                        "max_rss_mb": run.get("max_rss_mb"),
                        "fetched": parsed["fetched"],
                        "indexed": parsed["indexed"],
                        "internal_ms": parsed["internal_ms"],
                        "ok": (
                            run["rc"] == 0
                            and parsed["fetched"] == expected
                            and parsed["indexed"] == expected
                        ),
                    }
                )
        for tag in self.by_tag:
            self.result["correctness"].setdefault(tag, {})["incremental_one_file"] = all(
                r["ok"] for r in runs[tag]
            )
        self.result["phases"]["one_file_incremental_index"] = {
            tag: {
                "runs": items,
                "wall_ms": summary([r["wall_ms"] for r in items if r["ok"]]),
                "errors": sum(1 for r in items if not r["ok"]),
            }
            for tag, items in runs.items()
        }

    def phase_cli_reads(self) -> None:
        status_runs: dict[str, list[dict]] = {s.tag: [] for s in self.sessions}
        search_runs: dict[str, list[dict]] = {s.tag: [] for s in self.sessions}
        for rep in range(self.args.status_runs):
            for session in self.ordered_sessions(rep):
                run = session.run(["status"], timeout=self.args.timeout)
                status_runs[session.tag].append(
                    {
                        "run": rep + 1,
                        "rc": run["rc"],
                        "wall_ms": run["wall_ms"],
                        "ok": run["rc"] == 0 and "Kurultai status" in run["stdout"],
                    }
                )
        for rep in range(self.args.search_runs):
            for session in self.ordered_sessions(rep):
                run = session.run(
                    ["search", self.args.query, "--limit", "10"],
                    timeout=self.args.timeout,
                )
                count = count_results(run["stdout"])
                search_runs[session.tag].append(
                    {
                        "run": rep + 1,
                        "rc": run["rc"],
                        "wall_ms": run["wall_ms"],
                        "result_count": count,
                        "ok": run["rc"] == 0 and count == 10,
                    }
                )
        for tag in self.by_tag:
            self.result["correctness"].setdefault(tag, {})["cli_status"] = all(
                r["ok"] for r in status_runs[tag]
            )
            self.result["correctness"][tag]["cli_search_limit10"] = all(
                r["ok"] for r in search_runs[tag]
            )
        self.result["phases"]["cli_status"] = {
            tag: {
                "runs": items,
                "wall_ms": summary([r["wall_ms"] for r in items if r["ok"]]),
                "errors": sum(1 for r in items if not r["ok"]),
            }
            for tag, items in status_runs.items()
        }
        self.result["phases"]["cli_search_limit10"] = {
            tag: {
                "runs": items,
                "wall_ms": summary([r["wall_ms"] for r in items if r["ok"]]),
                "errors": sum(1 for r in items if not r["ok"]),
            }
            for tag, items in search_runs.items()
        }

    def phase_limit_sweep(self, runs_per_limit: int, with_timing: bool) -> None:
        out: dict = {"runs_per_limit": runs_per_limit, "by_binary": {}}
        for session in self.sessions:
            rows = []
            all_ok = True
            for limit in range(1, 13):
                counts: list[int] = []
                latencies: list[float] = []
                for _ in range(runs_per_limit):
                    run = session.run(
                        ["search", self.args.query, "--limit", str(limit)],
                        timeout=self.args.timeout,
                    )
                    count = count_results(run["stdout"])
                    counts.append(count)
                    latencies.append(run["wall_ms"])
                    if run["rc"] != 0 or count != limit:
                        all_ok = False
                row = {
                    "limit": limit,
                    "expected": limit,
                    "results": counts,
                    "ok": all(c == limit for c in counts),
                }
                if with_timing:
                    row["wall_ms"] = summary(latencies)
                rows.append(row)
            out["by_binary"][session.tag] = {
                "runs": rows,
                "ok": all_ok,
                "failures": [
                    {"limit": row["limit"], "results": row["results"]}
                    for row in rows
                    if not row["ok"]
                ],
            }
            self.result["correctness"].setdefault(session.tag, {})[
                f"limit_sweep_1_12"
            ] = all_ok
        self.result["phases"]["limit_sweep"] = out

    def phase_mcp(self) -> None:
        runs: dict[str, list[dict]] = {s.tag: [] for s in self.sessions}
        for rep in range(self.args.mcp_runs):
            for session in self.ordered_sessions(rep):
                try:
                    item = mcp_first_search(session, rep + 1, self.args.timeout, self.args.query)
                except HarnessError as exc:
                    item = {
                        "run": rep + 1,
                        "first_search_ok": False,
                        "result_count": None,
                        "errors": [str(exc)],
                    }
                runs[session.tag].append(item)
        for tag in self.by_tag:
            items = runs[tag]
            self.result["correctness"].setdefault(tag, {})["mcp_first_search"] = all(
                r.get("first_search_ok") and r.get("result_count") == 10 for r in items
            )
        self.result["phases"]["mcp_first_search"] = {
            tag: {
                "runs": items,
                "ready_ms": summary([r.get("ready_ms", 0.0) for r in items if r.get("first_search_ok")]),
                "first_search_ms": summary(
                    [r.get("first_search_ms", 0.0) for r in items if r.get("first_search_ok")]
                ),
                "max_rss_mb": max(
                    (r.get("rss_mb") or 0.0) for r in items
                )
                if items
                else None,
                "errors": sum(1 for r in items if not r.get("first_search_ok")),
            }
            for tag, items in runs.items()
        }

    def phase_http_startup(self) -> None:
        runs: dict[str, list[dict]] = {s.tag: [] for s in self.sessions}
        daemons: dict[tuple[str, int], Daemon] = {}
        for rep in range(self.args.http_startup_runs):
            for session in self.ordered_sessions(rep):
                port = free_port()
                daemon = Daemon(session, port, f"startup-{rep + 1}")
                daemon.start()
                item: dict = {"run": rep + 1, "port": port}
                try:
                    _wait_ms, status_code, body_bytes = wait_http_status(
                        port, timeout=self.args.timeout
                    )
                    spawn_to_status = (time.perf_counter() - daemon.spawn_t0) * 1000.0
                    first_ms, first_status, first_payload, _ = http_json(
                        f"http://127.0.0.1:{port}/api/search?q={self.args.query}&limit=10"
                    )
                    first_count = (
                        len(first_payload)
                        if isinstance(first_payload, list)
                        else None
                    )
                    item.update(
                        {
                            "rc_alive": daemon.proc is not None and daemon.proc.poll() is None,
                            "status_code": status_code,
                            "status_body_bytes": body_bytes,
                            "spawn_to_status_ms": round(spawn_to_status, 2),
                            "first_search_ms": round(first_ms, 2),
                            "first_search_count": first_count,
                            "rss_mb": rss_mb(daemon.proc.pid) if daemon.proc else None,
                            "ok": status_code == 200
                            and first_status == 200
                            and first_count == 10,
                        }
                    )
                except Exception as exc:
                    item.update({"ok": False, "error": str(exc)})
                finally:
                    daemon.stop()
                runs[session.tag].append(item)
        for tag in self.by_tag:
            items = runs[tag]
            self.result["correctness"].setdefault(tag, {})["http_startup"] = all(
                r.get("ok") for r in items
            )
        self.result["phases"]["http_startup"] = {
            tag: {
                "runs": items,
                "spawn_to_status_ms": summary(
                    [r["spawn_to_status_ms"] for r in items if r.get("ok")]
                ),
                "first_search_ms": summary(
                    [r["first_search_ms"] for r in items if r.get("ok")]
                ),
                "errors": sum(1 for r in items if not r.get("ok")),
            }
            for tag, items in runs.items()
        }

    def phase_http_load(self) -> None:
        daemons: dict[str, Daemon] = {}
        initial_rss_mb: dict[str, float | None] = {}
        samplers: dict[str, list[float]] = {}
        stop_flags: dict[str, threading.Event] = {}
        threads: list[threading.Thread] = []
        for session in self.sessions:
            port = free_port()
            daemon = Daemon(session, port, "load")
            daemon.start()
            wait_http_status(port, timeout=self.args.timeout)
            daemons[session.tag] = daemon
            samples = samplers.setdefault(session.tag, [])
            stop = threading.Event()
            stop_flags[session.tag] = stop
            pid = daemon.proc.pid if daemon.proc else 0
            initial_rss = rss_mb(pid)
            initial_rss_mb[session.tag] = initial_rss
            if initial_rss is not None:
                samples.append(initial_rss)

            def sample(tag: str = session.tag, pid: int = daemon.proc.pid if daemon.proc else 0, ev: threading.Event = stop) -> None:
                while not ev.is_set():
                    value = rss_mb(pid)
                    if value is not None:
                        samplers[tag].append(value)
                    ev.wait(0.1)

            thread = threading.Thread(target=sample, daemon=True)
            thread.start()
            threads.append(thread)

        phases = {
            "search_c1": {
                "kind": "search",
                "concurrency": 1,
                "calls": 10,
            },
            "search_c4": {
                "kind": "search",
                "concurrency": 4,
                "calls": 16,
            },
            "search_c8": {
                "kind": "search",
                "concurrency": 8,
                "calls": 32,
            },
            "status_c1": {
                "kind": "status",
                "concurrency": 1,
                "calls": 10,
            },
        }
        out: dict = {}
        try:
            for phase_name, spec in phases.items():
                per_tag: dict[str, dict] = {
                    s.tag: {"latencies": [], "errors": 0, "invalid": 0, "counts": []}
                    for s in self.sessions
                }
                for batch in range(self.args.http_batches):
                    for session in self.ordered_sessions(batch):
                        daemon = daemons[session.tag]

                        def call_one(index: int) -> tuple[float, int, bool]:
                            if spec["kind"] == "search":
                                query = [self.args.query, "search", "pipeline", "knowledge"][
                                    index % 4
                                ]
                                path = f"/api/search?q={query}&limit=10"
                            else:
                                path = "/api/status"
                            ms, status, payload, _ = http_json(
                                f"http://127.0.0.1:{daemon.port}{path}"
                            )
                            if status != 200:
                                valid = False
                            elif spec["kind"] == "search":
                                valid = isinstance(payload, list) and len(payload) == 10
                            else:
                                valid = (
                                    status_atom_count_json(payload)
                                    == self.fixture["expected_atoms"]
                                )
                            return ms, status, valid

                        with concurrent.futures.ThreadPoolExecutor(
                            max_workers=spec["concurrency"]
                        ) as pool:
                            results = list(pool.map(call_one, range(spec["calls"])))
                        bucket = per_tag[session.tag]
                        for ms, status, valid in results:
                            bucket["latencies"].append(ms)
                            if status == 0 or status < 200 or status >= 300:
                                bucket["errors"] += 1
                            elif not valid:
                                bucket["invalid"] += 1
                            else:
                                bucket["counts"].append(1)
                out[phase_name] = {}
                for tag, bucket in per_tag.items():
                    latencies = bucket["latencies"]
                    out[phase_name][tag] = {
                        "calls": len(latencies),
                        "errors": bucket["errors"],
                        "invalid": bucket["invalid"],
                        "accepted": len(bucket["counts"]),
                        "latency": summary(latencies),
                    }
                # Keep correctness evidence from the c1 search phase.
                if phase_name == "search_c1":
                    for tag, bucket in per_tag.items():
                        self.result["correctness"].setdefault(tag, {})["http_search_c1"] = (
                            bucket["errors"] == 0 and bucket["invalid"] == 0
                        )

            # Pinned-source check against the same prepared store.
            pinned = {}
            for session in self.sessions:
                daemon = daemons[session.tag]
                ms, status, payload, _ = http_json(
                    f"http://127.0.0.1:{daemon.port}/api/search?q={self.args.query}&limit=3&source=pond"
                )
                count = len(payload) if isinstance(payload, list) else None
                pinned[session.tag] = {
                    "rc_status": status,
                    "result_count": count,
                    "ok": status == 200 and count == 3,
                    "wall_ms": round(ms, 2),
                }
                self.result["correctness"].setdefault(session.tag, {})[
                    "http_pinned_pond_limit3"
                ] = status == 200 and count == 3
            out["pinned_pond_limit3"] = pinned

            for tag, daemon in daemons.items():
                pid = daemon.proc.pid if daemon.proc else 0
                before = rss_mb(pid)
                after_samples = list(samplers.get(tag, []))
                out.setdefault("rss_mb", {})[tag] = {
                    "initial": initial_rss_mb.get(tag),
                    "after": before,
                    "sampled_max": max(after_samples) if after_samples else None,
                    "sampled_mean": round(statistics.mean(after_samples), 1)
                    if after_samples
                    else None,
                }
        finally:
            for stop in stop_flags.values():
                stop.set()
            for thread in threads:
                thread.join(timeout=1)
            for daemon in daemons.values():
                daemon.stop()
        self.result["phases"]["http_load"] = out

    def run_correctness(self, sweep_runs: int, with_timing: bool) -> None:
        self.phase_limit_sweep(sweep_runs, with_timing=with_timing)

    def run_full(self) -> None:
        timings = self.timing_allowed()
        self.result["timings_skipped"] = None
        if not timings:
            self.result["timings_skipped"] = {
                "reason": "load_avg_1m exceeds max_load",
                "load_avg": load_avg(),
                "max_load": self.args.max_load,
            }
        self.phase_cold_index()
        self.phase_noop_index()
        self.phase_one_file_incremental()
        if not timings:
            self.phase_limit_sweep(self.args.sweep_runs, with_timing=False)
            return
        self.phase_cli_reads()
        self.phase_limit_sweep(self.args.sweep_runs, with_timing=True)
        self.phase_mcp()
        self.phase_http_startup()
        self.phase_http_load()

    def finish(self) -> int:
        self.result["host"]["load_avg_end"] = load_avg()
        primary = self.result["correctness"].get(self.primary, {})
        primary_ok = all(primary.values()) if primary else False
        for tag, checks in self.result["correctness"].items():
            self.result["correctness"][tag] = {
                "ok": all(checks.values()),
                "checks": checks,
            }
        self.result["ok"] = primary_ok
        print_summary(self.result, self.primary, self.by_tag.keys())
        if self.args.json:
            write_json_result(self.args.json, self.result)
        return 0 if primary_ok else 1


def print_summary(result: dict, primary: str, tags) -> None:
    print(f"fixture: files={result['fixture']['files']} noisy={result['fixture']['noisy_files']} "
          f"atoms={result['fixture']['expected_atoms']} sha256={result['fixture']['sha256'][:12]}")
    print(f"host load: {result['host'].get('load_avg_start')} -> {result['host'].get('load_avg_end')}")
    if result.get("timings_skipped"):
        print(f"timings skipped: {result['timings_skipped']['reason']} "
              f"(load={result['timings_skipped']['load_avg']} max={result['timings_skipped']['max_load']})")
    for tag in tags:
        checks = result["correctness"].get(tag, {})
        status = "PASS" if checks.get("ok") else "FAIL"
        print(f"correctness[{tag}]: {status}")
        for name, passed in checks.get("checks", {}).items():
            if not passed:
                print(f"  failed: {name}")
        sweep = result["phases"].get("limit_sweep", {}).get("by_binary", {}).get(tag)
        if sweep:
            counts = " ".join(
                f"{row['limit']}:{row['results']}" for row in sweep["runs"]
            )
            print(f"  limits: {counts}")
    for phase_name, phase in result["phases"].items():
        if phase_name in ("prepopulate", "limit_sweep"):
            continue
        print(f"\nphase {phase_name}")
        for tag in tags:
            data = phase.get(tag)
            if not isinstance(data, dict):
                continue
            wall = data.get("wall_ms")
            errors = data.get("errors")
            suffix = f" errors={errors}" if errors is not None else ""
            if wall:
                print(
                    f"  {tag}: n={wall['n']} p50={wall['p50_ms']}ms "
                    f"range={wall['min_ms']}-{wall['max_ms']}ms{suffix}"
                )
            else:
                print(f"  {tag}:{suffix or ' recorded'}")


def parse_args(argv: list[str]) -> argparse.Namespace:
    default_max_load = float(os.cpu_count() or 1)
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument(
        "--binary",
        type=Path,
        default=default_release_binary(),
        help="candidate release binary (default: $CARGO_TARGET_DIR or target / release/kurultai)",
    )
    ap.add_argument("--baseline", type=Path, help="optional baseline binary")
    ap.add_argument("--json", type=Path, help="write full results to this JSON path")
    ap.add_argument(
        "--size",
        action="store_true",
        help="report release binary size and cargo bloat per-crate breakdown; no fixture",
    )
    ap.add_argument(
        "--correctness-only",
        action="store_true",
        help="prepopulate once and check fixture atom count and limits 1-12; no timing phases",
    )
    ap.add_argument(
        "--limit-sweep",
        action="store_true",
        help="prepopulate once and report the limit sweep only",
    )
    ap.add_argument("--keep-work", action="store_true", help="keep the temporary work directory")
    ap.add_argument("--seed", type=int, default=DEFAULT_SEED)
    ap.add_argument("--files", type=int, default=DEFAULT_FILES)
    ap.add_argument("--paragraphs", type=int, default=DEFAULT_PARAGRAPHS)
    ap.add_argument("--words", type=int, default=DEFAULT_WORDS)
    ap.add_argument("--noisy-files", type=int, default=DEFAULT_NOISY_FILES)
    ap.add_argument("--query", default=DEFAULT_QUERY)
    ap.add_argument("--cold-runs", type=int, default=3)
    ap.add_argument("--noop-runs", type=int, default=5)
    ap.add_argument("--incremental-runs", type=int, default=3)
    ap.add_argument("--status-runs", type=int, default=10)
    ap.add_argument("--search-runs", type=int, default=15)
    ap.add_argument("--sweep-runs", type=int, default=3)
    ap.add_argument("--mcp-runs", type=int, default=3)
    ap.add_argument("--http-startup-runs", type=int, default=3)
    ap.add_argument("--http-batches", type=int, default=2)
    ap.add_argument("--timeout", type=float, default=300.0)
    ap.add_argument(
        "--max-load",
        type=float,
        default=default_max_load,
        help="skip timing phases when 1-minute load average exceeds this",
    )
    ap.add_argument(
        "--allow-high-load",
        action="store_true",
        help="run timing phases regardless of host load (recorded in JSON)",
    )
    args = ap.parse_args(argv)
    if args.allow_high_load:
        args.max_load = None
    if args.correctness_only and args.limit_sweep:
        ap.error("--correctness-only and --limit-sweep are mutually exclusive")
    if args.size and (args.correctness_only or args.limit_sweep or args.baseline):
        ap.error("--size is mutually exclusive with --correctness-only, --limit-sweep, and --baseline")
    for name in (
        "files",
        "paragraphs",
        "words",
        "noisy_files",
        "cold_runs",
        "noop_runs",
        "incremental_runs",
        "status_runs",
        "search_runs",
        "sweep_runs",
        "mcp_runs",
        "http_startup_runs",
        "http_batches",
    ):
        if getattr(args, name) < 1:
            ap.error(f"--{name.replace('_', '-')} must be at least 1")
    if args.noisy_files < 12:
        ap.error("--noisy-files must be at least 12 so the 1-12 sweep exercises the noisy source")
    return args


def main(argv: list[str]) -> int:
    args = parse_args(argv)
    if args.size:
        return run_size(args)
    try:
        primary_version = validate_binary(args.binary)
        baseline_version = validate_binary(args.baseline) if args.baseline else None
    except HarnessError as exc:
        return fail(str(exc))

    if args.binary.resolve() == args.baseline.resolve() if args.baseline else False:
        return fail("--binary and --baseline point to the same file")

    tmp = Path(tempfile.mkdtemp(prefix="kurultai-perf-smoke-"))
    try:
        fixture_root = tmp / "fixture"
        fixture = generate_fixture(
            fixture_root,
            args.files,
            args.paragraphs,
            args.words,
            args.noisy_files,
            args.seed,
        )
        versions = {"candidate": primary_version}
        if baseline_version is not None:
            versions["baseline"] = baseline_version
        sessions = [
            Session("candidate", args.binary, primary_version, tmp / "candidate", fixture_root)
        ]
        if args.baseline:
            sessions.append(
                Session(
                    "baseline",
                    args.baseline,
                    baseline_version or "",
                    tmp / "baseline",
                    fixture_root,
                )
            )
        harness = Harness(args, tmp, sessions, fixture)
        if args.correctness_only:
            harness.prepopulate(timed=False)
            harness.run_correctness(1, with_timing=False)
        elif args.limit_sweep:
            harness.prepopulate(timed=False)
            harness.run_correctness(args.sweep_runs, with_timing=True)
        else:
            if not harness.timing_allowed():
                # Populate once without timing so correctness still runs; phase_cold_index
                # would otherwise repeat expensive cold indexes under high load.
                harness.prepopulate(timed=False)
                harness.result["timings_skipped"] = {
                    "reason": "load_avg_1m exceeds max_load",
                    "load_avg": load_avg(),
                    "max_load": args.max_load,
                }
                harness.run_correctness(args.sweep_runs, with_timing=False)
            else:
                harness.run_full()
        code = harness.finish()
        if args.keep_work:
            print(f"work: {tmp}")
        return code
    except HarnessError as exc:
        return fail(str(exc))
    finally:
        if not args.keep_work:
            shutil.rmtree(tmp, ignore_errors=True)


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
