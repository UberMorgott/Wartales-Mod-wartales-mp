"""Summarize a completed local WMP_PROFILER trace, with optional coop.ps1 marks."""
import argparse
import json
import math
import sys
from pathlib import Path


def distribution(values):
    if not values:
        return None
    v = sorted(values)
    n = len(v)
    return dict(avg=sum(v) / n, max=v[-1], **{
        name: v[math.ceil(n * p) - 1]
        for name, p in (("p50", .5), ("p95", .95), ("p99", .99), ("p99.9", .999))
    })


def fps(times):
    v = sorted(times, reverse=True)

    def slowest(part):
        count = math.ceil(len(v) * part)
        return 1000 * count / sum(v[:count])

    return {"avg": slowest(1), "1%low": slowest(.01), "0.1%low": slowest(.001)}


def window(path, tag):
    if tag is None:
        return 0, math.inf
    entries = [line.split() for line in path.with_suffix(".marks").read_text().splitlines()]
    hits = [i for i, (_, name) in enumerate(entries) if name == tag]
    if len(hits) != 1 or hits[0] + 1 == len(entries) or tag == "stop":
        raise ValueError("expected one closed interval for this tag")
    i = hits[0]
    return int(entries[i][0]), int(entries[i + 1][0])


def rows(path):
    with path.open("rb") as f:
        for line in f:
            if not line.endswith(b"\n"):
                print("Incomplete final record ignored", file=sys.stderr)
                return
            yield json.loads(line)


def summarize(path, tag):
    start, stop = window(path, tag)
    header = next(rows(path))
    scale = 1000 / header["qpc_hz"]
    names = header["zones"]
    times, gpu, pauses, memory, heaps = [], {}, [], [], []
    totals = [[0, 0, 0] for _ in names]
    invalid = dropped = allocated = allocs = alloc_ticks = 0
    first = last = None
    gc_hook = stw_hook = False
    for r in rows(path):
        if "gc_hook" in r:
            gc_hook, stw_hook = r["gc_hook"], r["stw_hook"]
        elif "gpu" in r and r["ns"]:
            gpu[r["gpu"]] = r["ns"] / 1e6
        elif "gc" in r:
            pauses.append(r)
        elif "process" in r and start <= r["process"] < stop:
            memory.append(r)
        elif "frame" in r and start <= r["start"] < r["end"] <= stop:
            if first is None:
                first = r["start"]
            last = r["end"]
            dropped += r["dropped"]
            # Keep a slow frame with an exception in the histogram. Its zones are unreliable.
            if not r["valid"]:
                invalid += 1
            else:
                for a, b in zip(totals, r["zones"], strict=True):
                    for i in range(3):
                        a[i] += b[i]
            dt = r["end"] - r["start"]
            times.append(dt * scale)
            if r["heap_bytes"] is not None:
                heaps.append(r["heap_bytes"])
            if r["alloc"] is not None:
                allocated += r["alloc"][0]
                allocs += r["alloc"][1]
                alloc_ticks += dt
    if not times:
        raise ValueError("no complete frames inside interval")
    pauses = sorted((r for r in pauses if r["end"] > first and r["gc"] < last),
                    key=lambda r: r["gc"])
    for p in pauses:
        # Without exact mark timestamps, only the unavoidably overlapping STW is known.
        clipped = max(0, first - p["gc"]) + max(0, p["end"] - last)
        if p["stw_lower"] >= 0:
            p["stw_lower"] = max(0, p["stw_lower"] - clipped)
        p["gc"], p["end"] = max(first, p["gc"]), min(last, p["end"])
    seconds = sum(times) / 1000
    good = len(times) - invalid
    frame_stats = distribution(times)
    gpu_ms = []
    # Report every frame over 33.33 ms or p99, plus one worst case even on ties.
    cutoff = min(1000 / 30, frame_stats["p99"])
    worst = frame_stats["max"]
    j = 0
    for r in rows(path):
        if "frame" not in r or not first <= r["start"] < r["end"] <= last:
            continue
        sample = gpu.pop(r["frame"], None)
        if sample is not None:
            gpu_ms.append(sample)
        dt = (r["end"] - r["start"]) * scale
        if dt <= cutoff and dt != worst:
            continue
        if dt == worst:
            worst = None
        while j < len(pauses) and pauses[j]["end"] <= r["start"]:
            j += 1
        overlap = 0
        for k in range(j, len(pauses)):
            gc = pauses[k]
            if gc["gc"] >= r["end"]:
                break
            overlap += min(gc["end"], r["end"]) - max(gc["gc"], r["start"])
        zones = dict(zip(names, r["zones"], strict=True))
        yield dict(spike=r["frame"], qpc=r["start"], ms=dt, valid=r["valid"],
                   gc_overlap_ms=overlap * scale if gc_hook else None, gpu_ms=sample, alloc=r["alloc"],
                   gap_ms=dt - zones["frame"][1] * scale if r["valid"] else None,
                   calls_and_self_ms={name: [v[0], v[2] * scale] for name, v in zones.items()
                                      if v[0]} if r["valid"] else None)

    def span(values):
        if values:
            return dict(first=values[0], peak=max(values), last=values[-1])

    duration = [(p["end"] - p["gc"]) * scale for p in pauses]
    stopped = [p["stw_lower"] * scale for p in pauses if p["stw_lower"] >= 0]
    yield dict(
        summary=tag or "all", pid=header["pid"], frames=len(times), seconds=seconds,
        invalid=invalid, dropped=dropped, frame_ms=frame_stats, fps=fps(times),
        over_ms={t: sum(v > t for v in times) for t in (16.67, 33.33, 50, 100)},
        gpu_samples=len(gpu_ms), gpu_ms=distribution(gpu_ms),
        gc_hook=gc_hook, stw_hook=stw_hook, gc_count=len(pauses) if gc_hook else None,
        gc_per_min=len(pauses) * 60 / seconds if gc_hook else None,
        gc_total_ms=sum(duration) if gc_hook else None, gc_ms=distribution(duration),
        stw_samples=len(stopped), stw_lower_ms=distribution(stopped),
        alloc_mib_s=allocated / (alloc_ticks * scale / 1000) / 2**20 if alloc_ticks else None,
        allocs_s=allocs / (alloc_ticks * scale / 1000) if alloc_ticks else None,
        heap_bytes=span(heaps),
        process={k: span([p[k] for p in memory if p[k] is not None])
                 for k in ("private_bytes", "working_set", "handles", "threads")},
        per_valid_frame={n: dict(calls=a/good, inclusive_ms=b*scale/good, self_ms=c*scale/good)
                         for n, (a, b, c) in zip(names, totals) if a and good},
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("trace", type=Path)
    parser.add_argument("--scene")
    args = parser.parse_args()
    for item in summarize(args.trace, args.scene):
        print(json.dumps(item, allow_nan=False))
