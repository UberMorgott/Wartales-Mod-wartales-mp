//! Summarize a local WMP_PROFILER trace with optional coop.ps1 marks.
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Write};
use std::path::Path;

#[derive(Deserialize)]
struct Header {
    pid: u32,
    qpc_hz: u64,
    zones: Vec<String>,
}

// Sparse tuples follow zone_alloc_fields in the trace header.
type ZoneAllocation = (usize, u64, u64, u64, u64);

#[derive(Deserialize)]
struct Frame {
    frame: u64,
    start: i64,
    end: i64,
    valid: bool,
    dropped: u64,
    alloc: Option<[u64; 2]>,
    heap_bytes: Option<u64>,
    zones: Vec<[i64; 3]>,
    zone_alloc: Option<Vec<ZoneAllocation>>,
}

#[derive(Deserialize)]
struct Pause {
    gc: i64,
    end: i64,
    stw_lower: i64,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Row {
    Frame(Frame),
    Gpu {
        gpu: u64,
        ns: u64,
        #[serde(default)]
        passes: Vec<(usize, u64, u32)>,
    },
    Gc(Pause),
    Hooks {
        gc_hook: bool,
        stw_hook: bool,
    },
    Process {
        process: i64,
        private_bytes: Option<u64>,
        working_set: Option<u64>,
        handles: Option<u64>,
        threads: Option<u64>,
    },
}

fn window(marks: &str, tag: &str) -> Result<(i64, i64)> {
    let mut start = None;
    let mut stop = None;
    for line in marks.lines() {
        let mut fields = line.split_whitespace();
        let tick = fields.next().context("missing timestamp")?.parse::<i64>()?;
        let name = fields.next().context("missing tag")?;
        ensure!(fields.next().is_none(), "invalid mark");
        if start.is_some() && stop.is_none() {
            stop = Some(tick);
        }
        if name == tag {
            ensure!(
                start.is_none() && tag != "stop",
                "expected one closed interval for this tag"
            );
            start = Some(tick);
        }
    }
    start
        .zip(stop)
        .context("expected one closed interval for this tag")
}

// Neumaier summation matches the reference even across long runs with large spikes.
fn total(values: impl Iterator<Item = f64>) -> f64 {
    let (mut sum, mut correction) = (0.0_f64, 0.0);
    for v in values {
        let next = sum + v;
        correction += if sum.abs() >= v.abs() {
            (sum - next) + v
        } else {
            (v - next) + sum
        };
        sum = next;
    }
    sum + correction
}

fn distribution(values: &mut [f64]) -> Value {
    if values.is_empty() {
        return Value::Null;
    }
    values.sort_unstable_by(f64::total_cmp);
    let n = values.len() as f64;
    let p = |q: f64| values[(n * q).ceil() as usize - 1];
    json!({"avg": total(values.iter().copied()) / n, "max": values.last(),
           "p50": p(0.5), "p95": p(0.95), "p99": p(0.99), "p99.9": p(0.999)})
}

fn span(mut values: impl Iterator<Item = u64>) -> Value {
    let Some(first) = values.next() else {
        return Value::Null;
    };
    let mut last = first;
    let mut peak = first;
    for v in values {
        peak = peak.max(v);
        last = v;
    }
    json!({"first": first, "last": last, "peak": peak})
}

fn summarize(
    mut input: impl BufRead,
    mut out: impl Write,
    tag: &str,
    (start, stop): (i64, i64),
) -> Result<()> {
    let mut line = String::new();
    input.read_line(&mut line)?;
    let header: Header = serde_json::from_str(&line).context("invalid trace header")?;
    ensure!(header.qpc_hz > 0, "zero QPC frequency");
    let scale = 1000.0 / header.qpc_hz as f64;
    let names = header.zones;
    let root = names
        .iter()
        .position(|n| n == "frame")
        .context("missing frame zone")?;
    let (mut gc_hook, mut stw_hook) = (false, false);
    let mut frames = Vec::new();
    let mut pauses = Vec::new();
    let mut gpu = HashMap::new();
    let mut memory = Vec::new();
    loop {
        line.clear();
        if input.read_line(&mut line)? == 0 {
            break;
        }
        if !line.ends_with('\n') {
            eprintln!("Incomplete final record ignored");
            break;
        }
        match serde_json::from_str(&line)? {
            Row::Hooks {
                gc_hook: collect,
                stw_hook: mark,
            } => (gc_hook, stw_hook) = (collect, mark),
            Row::Gpu {
                gpu: id,
                ns,
                passes,
            } if ns != 0 => {
                gpu.insert(id, (ns as f64 / 1e6, passes));
            }
            Row::Gc(p) if p.end > start && p.gc < stop => pauses.push(p),
            Row::Process {
                process,
                private_bytes,
                working_set,
                handles,
                threads,
            } if (start..stop).contains(&process) => {
                memory.push([private_bytes, working_set, handles, threads])
            }
            Row::Frame(f) if start <= f.start && f.start < f.end && f.end <= stop => {
                ensure!(
                    f.zones.len() == names.len(),
                    "zone count mismatch at frame {}",
                    f.frame
                );
                frames.push(f);
            }
            _ => {}
        }
    }
    let first = frames
        .first()
        .context("no complete frames inside interval")?
        .start;
    let last = frames.last().unwrap().end;
    pauses.retain(|p| p.end > first && p.gc < last);
    pauses.sort_by_key(|p| p.gc);
    for p in &mut pauses {
        // Only the unavoidably overlapping portion of STW is known at the boundaries.
        let clipped = (first - p.gc).max(0) + (p.end - last).max(0);
        if p.stw_lower >= 0 {
            p.stw_lower = (p.stw_lower - clipped).max(0);
        }
        p.gc = p.gc.max(first);
        p.end = p.end.min(last);
    }

    let elapsed = |f: &Frame| (f.end - f.start) as f64 * scale;
    let mut times: Vec<_> = frames.iter().map(elapsed).collect();
    let seconds = total(times.iter().copied()) / 1000.0;
    let frame_stats = distribution(&mut times);
    let slowest = |part: f64| {
        let n = (times.len() as f64 * part).ceil() as usize;
        1000.0 * n as f64 / total(times.iter().rev().take(n).copied())
    };
    let cutoff = (1000.0_f64 / 30.0).min(frame_stats["p99"].as_f64().unwrap());
    let mut worst = times.last().copied();
    let mut totals = vec![[0_i64; 3]; names.len()];
    let mut by_zone = vec![[0_u64; 4]; names.len()];
    let mut pass_ns = vec![0_u64; names.len()];
    let mut alloc_frames = 0;
    let mut pass_frames = 0;
    let mut sampled_gpu_ms = 0.0;
    let mut gpu_ms = Vec::new();
    let (mut invalid, mut dropped) = (0_usize, 0);
    let (mut allocated, mut allocs, mut ticks) = (0, 0, 0);
    let mut pending = pauses.as_slice();
    for f in &frames {
        dropped += f.dropped;
        if let Some([bytes, count]) = f.alloc {
            allocated += bytes;
            allocs += count;
            ticks += f.end - f.start;
        }
        // Keep invalid frames in the histogram but omit their CPU attribution.
        if f.valid {
            if let Some(rows) = &f.zone_alloc {
                alloc_frames += 1;
                for &(i, bytes, count, own_bytes, own_count) in rows {
                    let sum = by_zone.get_mut(i).context("bad allocation zone")?;
                    for (n, value) in sum.iter_mut().zip([bytes, count, own_bytes, own_count]) {
                        *n += value;
                    }
                }
            }
            for (a, b) in totals.iter_mut().zip(&f.zones) {
                for i in 0..3 {
                    a[i] += b[i];
                }
            }
        } else {
            invalid += 1;
        }
        let sample = if let Some((ms, passes)) = gpu.remove(&f.frame) {
            if !passes.is_empty() && f.valid {
                pass_frames += 1;
                sampled_gpu_ms += ms;
                for (i, ns, _) in passes {
                    *pass_ns.get_mut(i).context("bad GPU zone")? += ns;
                }
            }
            Some(ms)
        } else {
            None
        };
        gpu_ms.extend(sample);
        let dt = elapsed(f);
        if dt <= cutoff && Some(dt) != worst {
            continue;
        }
        if Some(dt) == worst {
            worst = None;
        }
        while pending.first().is_some_and(|p| p.end <= f.start) {
            pending = &pending[1..];
        }
        let overlap = pending
            .iter()
            .take_while(|p| p.gc < f.end)
            .map(|p| p.end.min(f.end) - p.gc.max(f.start))
            .sum::<i64>();
        let calls = f.valid.then(|| {
            let mut calls = json!({});
            for (name, &[count, _, own]) in names.iter().zip(&f.zones) {
                if count != 0 {
                    calls[name] = json!([count, own as f64 * scale]);
                }
            }
            calls
        });
        writeln!(
            out,
            "{}",
            json!({
                "spike": f.frame, "qpc": f.start, "ms": dt, "valid": f.valid,
                "gc_overlap_ms": gc_hook.then_some(overlap as f64 * scale),
                "gpu_ms": sample, "alloc": f.alloc,
                "gap_ms": f.valid.then(|| dt - f.zones[root][1] as f64 * scale),
                "calls_and_self_ms": calls,
                "zone_self_alloc": f.zone_alloc.as_ref().filter(|_| f.valid).map(|rows| {
                    rows.iter().filter(|x| x.3!=0 || x.4!=0)
                        .map(|x| (&names[x.0],[x.3,x.4])).collect::<HashMap<_,_>>()
                }),
            })
        )?;
    }
    let good = (frames.len() - invalid) as f64;
    let mut per_frame = json!({});
    let mut per_alloc = json!({});
    let mut per_pass = json!({});
    for (i, name) in names.iter().enumerate() {
        if by_zone[i] != [0; 4] {
            let [bytes, count, own_bytes, own_count] =
                by_zone[i].map(|x| x as f64 / alloc_frames as f64);
            per_alloc[name] = json!({"bytes":bytes, "count":count, "self_bytes":own_bytes, "self_count":own_count});
        }
        if pass_ns[i] > 0 {
            per_pass[name] = json!(pass_ns[i] as f64 / 1e6 / pass_frames as f64);
        }
    }
    for (name, [count, inclusive, own]) in names.iter().zip(totals) {
        if count != 0 && good > 0.0 {
            per_frame[name] = json!({"calls": count as f64 / good,
                "inclusive_ms": inclusive as f64 * scale / good, "self_ms": own as f64 * scale / good});
        }
    }
    let mut process = json!({});
    for (i, k) in ["private_bytes", "working_set", "handles", "threads"]
        .iter()
        .enumerate()
    {
        process[*k] = span(memory.iter().filter_map(|p| p[i]));
    }
    let mut over = json!({});
    for t in [16.67, 33.33, 50.0, 100.0] {
        over[t.to_string()] = json!(times.iter().filter(|&&v| v > t).count());
    }
    let mut duration: Vec<_> = pauses
        .iter()
        .map(|p| (p.end - p.gc) as f64 * scale)
        .collect();
    let mut stopped: Vec<_> = pauses
        .iter()
        .filter(|p| p.stw_lower >= 0)
        .map(|p| p.stw_lower as f64 * scale)
        .collect();
    let alloc_s = ticks as f64 * scale / 1000.0;
    writeln!(
        out,
        "{}",
        json!({
            "summary": tag, "pid": header.pid, "frames": frames.len(), "seconds": seconds,
            "invalid": invalid, "dropped": dropped, "frame_ms": frame_stats,
            "fps": {"avg": slowest(1.0), "1%low": slowest(0.01), "0.1%low": slowest(0.001)},
            "over_ms": over, "gpu_samples": gpu_ms.len(), "gpu_ms": distribution(&mut gpu_ms),
            "gc_hook": gc_hook, "stw_hook": stw_hook, "gc_count": gc_hook.then_some(pauses.len()),
            "gc_per_min": gc_hook.then(|| pauses.len() as f64 * 60.0 / seconds),
            "gc_total_ms": gc_hook.then(|| total(duration.iter().copied())), "gc_ms": distribution(&mut duration),
            "stw_samples": stopped.len(), "stw_lower_ms": distribution(&mut stopped),
            "alloc_mib_s": (ticks > 0).then(|| allocated as f64 / alloc_s / 1048576.0),
            "allocs_s": (ticks > 0).then(|| allocs as f64 / alloc_s),
            "heap_bytes": span(frames.iter().filter_map(|f| f.heap_bytes)),
            "process": process, "per_valid_frame": per_frame,
            "alloc_frames":alloc_frames, "per_alloc_frame":per_alloc,
            "pass_frames":pass_frames,"gpu_self_ms":per_pass,
            "sampled_gpu_ms":(pass_frames>0).then(||sampled_gpu_ms/pass_frames as f64),
        })
    )?;
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let (path, tag) = match args.as_slice() {
        [path] => (path, None),
        [path, option, tag] if option == "--scene" => (path, Some(tag.as_str())),
        [option, tag, path] if option == "--scene" => (path, Some(tag.as_str())),
        _ => bail!("usage: summarize TRACE [--scene TAG]"),
    };
    let bounds = match tag {
        Some(t) => window(
            &fs::read_to_string(Path::new(path).with_extension("marks"))?,
            t,
        )?,
        None => (0, i64::MAX),
    };
    summarize(
        BufReader::new(File::open(path)?),
        io::stdout().lock(),
        tag.unwrap_or("all"),
        bounds,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn capture(trace: &str, marks: &str) -> Vec<Value> {
        let mut out = Vec::new();
        summarize(
            trace.as_bytes(),
            &mut out,
            "S01",
            window(marks, "S01").unwrap(),
        )
        .unwrap();
        serde_json::Deserializer::from_slice(&out)
            .into_iter()
            .map(Result::unwrap)
            .collect()
    }

    #[test]
    fn clipped_gc_delayed_gpu_and_invalid_frame() {
        let mut trace =
            String::from("{\"pid\":42,\"qpc_hz\":1000,\"zones\":[\"frame\",\"update\"]}\n");
        for (frame, start, end) in [
            (1, 0, 100),
            (2, 100, 110),
            (3, 110, 160),
            (4, 160, 200),
            (5, 200, 300),
        ] {
            let dt = end - start;
            trace.push_str(
                &json!({"frame":frame,"start":start,"end":end,
                "zones":[[1,dt-1,1],[3,dt-2,dt-2]],"valid":frame!=4,
                "dropped":0,"alloc":[128,2],"heap_bytes":4096,
                "zone_alloc":[[1,128,2,64,1]]})
                .to_string(),
            );
            trace.push('\n');
        }
        trace.push_str(
            r#"{"gc_hook":true,"stw_hook":true}
{"gc":95,"end":112,"stw_lower":13}
{"gc":155,"end":175,"stw_lower":15}
{"gc":190,"end":210,"stw_lower":16}
{"gc":210,"end":230,"stw_lower":20}
{"gpu":3,"ns":8000000,"passes":[[1,3200000,3]]}
{"gpu":4,"ns":0}
"#,
        );
        let rows = capture(&trace, "100 S01\n200 stop\n");
        assert_eq!(rows.len(), 3);
        let (a, b, s) = (&rows[0], &rows[1], &rows[2]);
        assert_eq!(a["gc_overlap_ms"], 7.0);
        assert_eq!(b["gc_overlap_ms"], 25.0);
        assert_eq!(s["gc_count"], 3);
        assert_eq!(s["gc_total_ms"], 42.0);
        assert_eq!(s["stw_lower_ms"]["p50"], 8.0);
        assert_eq!(s["stw_lower_ms"]["max"], 15.0);
        assert_eq!(a["gpu_ms"], 8.0);
        assert!(b["gpu_ms"].is_null() && b["calls_and_self_ms"].is_null());
        assert_eq!(s["frames"], 3);
        assert_eq!(s["invalid"], 1);
        assert_eq!(s["alloc_frames"], 2);
        assert_eq!(s["per_alloc_frame"]["update"]["self_bytes"], 64.0);
        assert_eq!(s["pass_frames"], 1);
        assert_eq!(s["gpu_self_ms"]["update"], 3.2);
        assert_eq!(s["fps"], json!({"avg":30.0,"1%low":20.0,"0.1%low":20.0}));
        assert_eq!(s["frame_ms"]["p50"], 40.0);
        assert_eq!(s["allocs_s"], 60.0);
        assert_eq!(s["per_valid_frame"]["update"]["calls"], 3.0);
    }

    #[test]
    fn missing_samples_and_unclosed_intervals() {
        let rows = capture(
            r#"{"pid":1,"qpc_hz":1000,"zones":["frame"]}
{"frame":1,"start":0,"end":10,"valid":true,"zones":[[1,9,9]],"dropped":0}
{"process":3,"handles":42}
{"frame":2"#,
            "0 S01\n10 stop\n",
        );
        assert!(rows[0]["gc_overlap_ms"].is_null());
        let s = &rows[1];
        assert_eq!(s["frames"], 1);
        assert_eq!(s["process"]["handles"]["peak"], 42);
        for key in [
            "allocs_s",
            "heap_bytes",
            "gc_count",
            "gpu_ms",
            "stw_lower_ms",
        ] {
            assert!(s[key].is_null());
        }
        for marks in ["0 S01", "0 S02\n1 stop", "0 S01\n1 S01\n2 stop"] {
            assert!(window(marks, "S01").is_err());
        }
    }
}
