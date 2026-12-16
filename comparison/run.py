"""Build a separate comparison executable without adding dependencies to the crate."""
import hashlib
import json
import os
from pathlib import Path
import platform
import socket
import subprocess
import sys
from statistics import median
from tempfile import TemporaryDirectory

ROOT = Path(__file__).resolve().parents[1]
SAP = (ROOT.parent / "sapflow").resolve()
TARGET = ROOT / "target"
BINARY = TARGET / "compare"


def run(*args, cwd=ROOT, timeout=120):
    return subprocess.run(args, cwd=cwd, check=True, stdout=subprocess.PIPE,
                          timeout=timeout).stdout


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def build(folder, package):
    output = run("cargo", "build", "-j", "2", "--locked", "--offline",
                 "--release", "-p", package, "--message-format=json-render-diagnostics",
                 cwd=folder, timeout=300)
    libs = {}
    for line in output.splitlines():
        msg = json.loads(line)
        if msg.get("reason") == "compiler-artifact":
            for file in msg["filenames"]:
                if file.endswith(".rlib"):
                    name = msg["target"]["name"]
                    if name in libs and libs[name] != file:
                        raise ValueError(f"ambiguous build output for {name}")
                    libs[name] = file
    return libs


def compile_comparison():
    print("Sapflow", run("git", "rev-parse", "HEAD", cwd=SAP).decode().strip(),
          "writer", digest(SAP/"crates/sapflow-hls/src/fmp4.rs"),
          "lock", digest(SAP/"Cargo.lock"))
    print("compiler", run("rustc", "-V").decode().strip(), platform.machine())
    files = [ROOT/"Cargo.toml", ROOT/"Cargo.lock", *sorted((ROOT/"src").glob("*.rs")),
             *sorted((ROOT/"comparison").glob("*.rs")), ROOT/"examples/support/vectored.rs", Path(__file__)]
    print("prototype + harness", hashlib.sha256(b"".join(p.read_bytes() for p in files)).hexdigest())
    kit = build(ROOT, "fmp4-kit")
    sap = build(SAP, "sapflow-hls")
    run("rustc", "--edition=2024", "-Dwarnings", "-Copt-level=3", "-Ccodegen-units=1",
        "-Clto=thin", "-Cstrip=symbols", "-Cembed-bitcode=yes",
        "-L", f"dependency={SAP/'target/release/deps'}",
        "--extern", f"sapflow_hls={sap['sapflow_hls']}",
        "--extern", f"bytes={sap['bytes']}", "--extern", f"fmp4_kit={kit['fmp4_kit']}",
        "comparison/main.rs", "-o", BINARY, timeout=240)
    print("comparison binary", digest(BINARY))


def media():
    ff = ["ffmpeg", "-nostdin", "-hide_banner", "-loglevel", "error", "-xerror", "-threads", "1"]
    print(run("ffmpeg", "-version").decode().splitlines()[0])
    with TemporaryDirectory(dir=TARGET) as name:
        tmp = Path(name)
        v, a, mux = tmp/"fixture.h264", tmp/"fixture.aac", tmp/"out.mp4"
        run(*ff, "-f", "lavfi", "-i", "testsrc2=size=320x180:rate=5", "-frames:v", "5",
            "-c:v", "libx264", "-threads", "1", "-bf", "0", "-g", "5", "-f", "h264", v)
        run(*ff, "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000", "-frames:a",
            "47", "-c:a", "aac", "-ac", "1", "-f", "adts", a)
        packets = json.loads(run("ffprobe", "-v", "error", "-show_packets",
                                  "-show_entries", "packet=pos,size", "-of", "json", v))["packets"]
        if len(packets) != 5:
            raise ValueError("expected five video packets")
        data = v.read_bytes()
        for i, packet in enumerate(packets):
            pos, length = int(packet["pos"]), int(packet["size"])
            (tmp / f"v{i}").write_bytes(data[pos:pos+length])
        print(run(BINARY, "media", tmp).decode().strip())
        for source, kind in [(v, "v"), (a, "a")]:
            def frame_count(path):
                return int(run("ffprobe", "-v", "error", "-select_streams", kind, "-count_frames",
                               "-show_entries", "stream=nb_read_frames", "-of", "csv=p=0", path))
            count = frame_count(source)
            if count < 5 or frame_count(mux) != count:
                raise ValueError(f"decoded {kind} frame count does not match source")
            def decoded(path):
                return run(*ff, "-i", path, "-map", f"0:{kind}:0", "-f", "hash", "-").strip()
            expected = decoded(source)
            if not expected.startswith(b"SHA256=") or decoded(mux) != expected:
                raise ValueError(f"decoded {kind} mismatch")
            print(f"decoded {kind} frames {count}", expected.decode())


def report(output):
    rows = {}
    for line in output.decode().splitlines():
        case, size, pair, writer, mean, p99 = line.split()
        trials = rows.setdefault((case, size), {})
        key = (int(pair), writer)
        if key in trials:
            raise ValueError(f"duplicate trial {line}")
        trials[key] = (int(mean), int(p99))
    if len(rows) != 5:
        raise ValueError("incomplete comparison")
    print("Nanoseconds per part, eight paired rounds. Summary is median [min, max].")
    for (case, size), trials in rows.items():
        print(case, size, "bytes")
        for i, metric in enumerate(["batch mean", "per-call p99"]):
            def column(writer):
                return [trials[pair, writer][i] for pair in range(8)]
            sap, kit = column("sap"), column("kit")
            def summary(series):
                return f"{median(series):.1f} [{min(series)}, {max(series)}]"
            wins = sum(k < s for s, k in zip(sap, kit))
            print(metric, "Sapflow", summary(sap), "kit", summary(kit), "lower", wins, "/ 8")
            print("pairs", " ".join(f"{s}/{k}" for s, k in zip(sap, kit)))


def delivery(output):
    rows = {}
    for line in output.decode().splitlines():
        case, size, count, pair, writer, ns = line.split()
        trials = rows.setdefault((case, size, count), {})
        key = (int(pair), writer)
        if key in trials:
            raise ValueError(f"duplicate delivery trial {line}")
        trials[key] = int(ns)
    if len(rows) != 5:
        raise ValueError("incomplete delivery comparison")
    print("Local socket, including full receipt and batch acknowledgement. Mean ns per part.")
    for (case, size, count), trials in rows.items():
        if len(trials) != 18:
            raise ValueError(f"incomplete set of rounds for {case}")
        print(case, size, "bytes", count, "parts per batch")
        for name in ("Sapflow", "Reused", "Vectored"):
            means = [trials[i, name] for i in range(6)]
            print(name, "median", median(means), "rounds", *means)


def mixed_summary(rows, names, rounds, comparable):
    if len(rows) != rounds * len(names):
        raise ValueError("incomplete mixed comparison")
    for name in names:
        values = [rows[i, name] for i in range(rounds)]
        wins = ""
        if name in comparable:
            lower = sum(v < rows[i, "Sapflow"] for i, v in enumerate(values))
            wins = f"lower than Sapflow in {lower}/{rounds}"
        print(name, "median", median(values), "range", min(values), max(values),
              wins, "rounds", *values)


def mixed_socket(command, capacity, writer=None):
    sender, receiver = socket.socketpair()
    with sender, receiver:
        if capacity:
            sender.setsockopt(socket.SOL_SOCKET, socket.SO_SNDBUF, capacity)
            receiver.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, capacity)
        buffers = (sender.getsockopt(socket.SOL_SOCKET, socket.SO_SNDBUF),
                   receiver.getsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF))
        # Drain one untimed probe before handing both endpoints to Rust.
        size = 66116
        sender.setblocking(False)
        accepted = sender.send(bytes(size))
        sender.setblocking(True)
        receiver.settimeout(5)
        left = accepted
        while left:
            data = receiver.recv(left)
            if not data:
                raise ValueError("socket closed during probe")
            left -= len(data)
        receiver.settimeout(None)
        if writer is None:
            print(command, "request", capacity or "default", "actual buffers", buffers,
                  "first write", accepted, "/", size, flush=True)
        if command == "serial" and accepted != size:
            raise ValueError("serial send needs space for one mixed part")
        args = [BINARY, command] if writer is None else [BINARY, command, writer]
        trial = subprocess.run(args, cwd=ROOT, stdin=sender, stdout=receiver,
                               stderr=subprocess.PIPE, text=True, timeout=90)
        if trial.returncode:
            raise RuntimeError(trial.stderr)
        if writer is not None:
            fields = trial.stderr.split()
            if len(fields) != 8 or fields[:5] != ["cost", str(size), "128", "4096", writer]:
                raise ValueError(f"unexpected receipt {trial.stderr}")
            p50, p99, worst = map(int, fields[5:])
            if not 0 < p50 <= p99 <= worst:
                raise ValueError(f"invalid latency {trial.stderr}")
            return (buffers, accepted), (p50, p99, worst)
        rows = {}
        for line in trial.stderr.splitlines():
            case, length, n, i, name, ns = line.split()
            key = int(i), name
            if case != "mixed" or int(length) != size or n != "128" or key in rows:
                raise ValueError(f"invalid mixed socket trial {line}")
            rows[key] = int(ns)
        return rows


def mixed():
    print("Mixed stage timings, batch means in ns per part")
    rows = {}
    for line in run(BINARY, "mixed").decode().splitlines():
        i, name, ns = line.split()
        if (int(i), name) in rows:
            raise ValueError(f"duplicate stage {line}")
        rows[int(i), name] = int(ns)
    mixed_summary(rows, ["Sapflow", "Owned", "Reused", "Packed", "Header", "Copy"],
                  12, {"Owned", "Reused"})
    if os.name != "posix":
        print("Skipping Unix sockets on this host")
        return
    print("Mixed socket timings, batch means in ns per verified part")
    profiles = [("socket", None), ("socket", 128 * 1024), ("serial", 128 * 1024)]
    results = {p: {} for p in profiles}
    for profile in profiles + profiles[::-1]:
        rows = results[profile]
        offset = 10 if rows else 0
        for (i, name), ns in mixed_socket(*profile).items():
            rows[i + offset, name] = ns
    for profile, rows in results.items():
        print("Profile", *profile)
        names = ["Sapflow", "Owned", "Reused", "Vectored", "Packed"]
        mixed_summary(rows, names, 20, names[1:])


def mixed_cost():
    """Measure one writer per child, including its verification thread."""
    if os.name != "posix":
        raise SystemExit("mixed cost requires Unix sockets and child CPU accounting")
    import resource

    def cpu():
        usage = resource.getrusage(resource.RUSAGE_CHILDREN)
        return usage.ru_utime + usage.ru_stime

    names = ["Sapflow", "Owned", "Reused", "Vectored", "Packed"]
    rows = {}
    profile = None
    for i in range(2 * len(names)):
        start = i % len(names)
        order = names[start:] + names[:start]
        if i >= len(names):
            order.reverse()
        for name in order:
            before = cpu()
            observed, latency = mixed_socket("cost", 128 * 1024, name)
            # Child CPU includes startup, 128 warm-ups, 4096 measured parts,
            # both threads, byte checks, timing, sorting and teardown.
            ns = round((cpu() - before) * 1e9 / (128 + 4096))
            if profile is None:
                profile = observed
                print("cost actual buffers and first write", profile, flush=True)
            if profile != observed or ns <= 0:
                raise ValueError(f"invalid CPU or socket profile {ns}, {observed}")
            rows[i, name] = (ns, *latency)
    for j, metric in enumerate(("CPU", "p50", "p99", "maximum")):
        print("Cost metric in ns per part", metric)
        trials = {key: value[j] for key, value in rows.items()}
        mixed_summary(trials, names, 10, names[1:])


def main():
    options = sys.argv[1:]
    if any(s not in {"--media", "--bench", "--delivery", "--mixed", "--mixed-cost"} for s in options):
        sys.exit("usage: python3 comparison/run.py [--media] [--bench] [--delivery] [--mixed] [--mixed-cost]")
    compile_comparison()
    print(run(BINARY, "check").decode().strip())
    if "--media" in options:
        media()
    if "--mixed" in options:
        if hasattr(os, "getloadavg"):
            print("load averages", os.getloadavg(), flush=True)
        mixed()
        if hasattr(os, "getloadavg"):
            print("load averages", os.getloadavg())
    if "--mixed-cost" in options:
        mixed_cost()
    if "--delivery" in options:
        print("load averages", os.getloadavg(), flush=True)
        delivery(run(BINARY, "delivery"))
        print("load averages", os.getloadavg())
    if "--bench" in options:
        print("load averages", os.getloadavg(), flush=True)
        report(run(BINARY, "bench"))
        print("load averages", os.getloadavg())


if __name__ == "__main__":
    main()
