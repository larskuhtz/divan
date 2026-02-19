//! JSON benchmark format output.

use serde::Serialize;

use crate::{
    alloc::AllocOp,
    counter::{BytesFormat, KnownCounterKind},
    stats::{Stats, StatsSet},
    time::FineDuration,
};

mod picos {
    pub const NANOS: u128 = 1_000;
}

// ── Serde output structures ──────────────────────────────────────────────

#[derive(Serialize)]
struct JsonOutput<'a> {
    metadata: Metadata,
    results: &'a [BenchResult],
}

#[derive(Serialize)]
struct Metadata {
    date: String,
    compiler: String,
    toolchain: String,
    optimization: String,
    os: String,
    platform: String,
}

#[derive(Serialize)]
struct BenchResult {
    name: String,
    sample_count: u32,
    iter_count: u64,
    time: DurationStats,
    #[serde(skip_serializing_if = "Option::is_none")]
    counters: Option<CounterMap>,
    #[serde(skip_serializing_if = "Option::is_none")]
    alloc: Option<AllocMap>,
}

#[derive(Serialize)]
struct DurationStats {
    fastest_ns: f64,
    slowest_ns: f64,
    median_ns: f64,
    mean_ns: f64,
}

#[derive(Serialize)]
struct ValueStats {
    fastest: f64,
    slowest: f64,
    median: f64,
    mean: f64,
}

#[derive(Serialize)]
struct AllocEntry {
    count: ValueStats,
    size: ValueStats,
}

type CounterMap = serde_json::Map<String, serde_json::Value>;
type AllocMap = serde_json::Map<String, serde_json::Value>;

// ── Conversion helpers ───────────────────────────────────────────────────

impl From<&StatsSet<FineDuration>> for DurationStats {
    fn from(set: &StatsSet<FineDuration>) -> Self {
        Self {
            fastest_ns: set.fastest.picos as f64 / picos::NANOS as f64,
            slowest_ns: set.slowest.picos as f64 / picos::NANOS as f64,
            median_ns: set.median.picos as f64 / picos::NANOS as f64,
            mean_ns: set.mean.picos as f64 / picos::NANOS as f64,
        }
    }
}

impl From<&StatsSet<f64>> for ValueStats {
    fn from(set: &StatsSet<f64>) -> Self {
        Self {
            fastest: set.fastest,
            slowest: set.slowest,
            median: set.median,
            mean: set.mean,
        }
    }
}

fn uint_stats(set: &StatsSet<u64>) -> ValueStats {
    ValueStats {
        fastest: set.fastest as f64,
        slowest: set.slowest as f64,
        median: set.median as f64,
        mean: set.mean as f64,
    }
}

// ── Metadata collection ──────────────────────────────────────────────────

impl Metadata {
    fn collect() -> Self {
        Self {
            date: Self::current_date(),
            compiler: Self::rustc_version(),
            toolchain: Self::toolchain(),
            optimization: Self::opt_level(),
            os: Self::os_info(),
            platform: Self::arch_info(),
        }
    }

    fn current_date() -> String {
        use time::format_description::well_known::Rfc3339;

        time::OffsetDateTime::now_utc()
            .format(&Rfc3339)
            .unwrap_or_else(|_| "unknown".to_string())
    }

    fn rustc_version() -> String {
        Self::run_cmd("rustc", &["--version"])
    }

    fn toolchain() -> String {
        let out = Self::run_cmd("rustup", &["show", "active-toolchain"]);
        // Output may contain " (default)" suffix — take first word.
        out.split_whitespace().next().unwrap_or("unknown").to_string()
    }

    fn opt_level() -> String {
        if cfg!(debug_assertions) { "debug" } else { "release" }.to_string()
    }

    fn os_info() -> String {
        let os = std::env::consts::OS;
        let family = std::env::consts::FAMILY;
        if family.is_empty() || family == os {
            os.to_string()
        } else {
            format!("{os} ({family})")
        }
    }

    fn arch_info() -> String {
        std::env::consts::ARCH.to_string()
    }

    fn run_cmd(program: &str, args: &[&str]) -> String {
        std::process::Command::new(program)
            .args(args)
            .output()
            .ok()
            .and_then(|o| {
                if o.status.success() {
                    String::from_utf8(o.stdout)
                        .ok()
                        .map(|s| s.trim().to_string())
                } else {
                    None
                }
            })
            .unwrap_or_else(|| "unknown".to_string())
    }
}

// ── Painter implementation ───────────────────────────────────────────────

/// Paints output in JSON format.
///
/// Produces a JSON object with:
/// - `metadata`: date, compiler, toolchain, optimization, os, platform
/// - `results`: array of benchmark records with name and stats
pub(crate) struct JsonPainter {
    current_path: Vec<String>,
    results: Vec<BenchResult>,
}

impl JsonPainter {
    pub fn new() -> Self {
        Self { current_path: Vec::new(), results: Vec::new() }
    }

    fn get_benchmark_name(&self) -> String {
        self.current_path.join("::")
    }
}

impl JsonPainter {
    pub fn start_parent(&mut self, name: &str, _is_last: bool) {
        self.current_path.push(name.to_string());
    }

    pub fn finish_parent(&mut self) {
        self.current_path.pop();
    }

    pub fn ignore_leaf(&mut self, _name: &str, _is_last: bool) {}

    pub fn start_leaf(&mut self, name: &str, _is_last: bool) {
        self.current_path.push(name.to_string());
    }

    pub fn finish_empty_leaf(&mut self) {
        self.current_path.pop();
    }

    pub fn finish_leaf(
        &mut self,
        _is_last: bool,
        stats: &Stats,
        _bytes_format: BytesFormat,
    ) {
        let name = self.get_benchmark_name();
        self.current_path.pop();

        let total_iters = stats.sample_count as u64 * stats.iter_count;

        // Counters.
        let counters = {
            let mut map = CounterMap::new();
            for kind in KnownCounterKind::ALL {
                if let Some(count_stats) = stats.get_counts(kind) {
                    let key = match kind {
                        KnownCounterKind::Bytes => "bytes",
                        KnownCounterKind::Chars => "chars",
                        KnownCounterKind::Cycles => "cycles",
                        KnownCounterKind::Items => "items",
                    };
                    map.insert(
                        key.to_string(),
                        serde_json::to_value(uint_stats(count_stats)).unwrap(),
                    );
                }
            }
            if map.is_empty() { None } else { Some(map) }
        };

        // Allocation stats.
        let alloc = {
            let mut map = AllocMap::new();
            for &op in &AllocOp::ALL {
                let tally = stats.alloc_tallies.get(op);
                if !tally.count.is_zero() || !tally.size.is_zero() {
                    let entry = AllocEntry {
                        count: ValueStats::from(&tally.count),
                        size: ValueStats::from(&tally.size),
                    };
                    map.insert(
                        op.name().to_string(),
                        serde_json::to_value(entry).unwrap(),
                    );
                }
            }
            if map.is_empty() { None } else { Some(map) }
        };

        self.results.push(BenchResult {
            name,
            sample_count: stats.sample_count,
            iter_count: total_iters,
            time: DurationStats::from(&stats.time),
            counters,
            alloc,
        });
    }

    /// Flush all collected results as a complete JSON document to stdout.
    pub fn flush(&self) {
        let output = JsonOutput {
            metadata: Metadata::collect(),
            results: &self.results,
        };

        // Pretty-print with 2-space indentation.
        let json = serde_json::to_string_pretty(&output)
            .expect("failed to serialize benchmark results");
        println!("{json}");
    }
}
