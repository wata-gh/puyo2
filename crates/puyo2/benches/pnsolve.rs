use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
    time::Instant,
};

use serde_json::Value;

const SAMPLES: usize = 5;
const CASES: &[(&str, &str)] = &[
    ("level4", "100q00j00i00p10rb09r0_01s1e1g1g1__u07"),
    ("level3", "403x0br0Ab9x_s1E1E1G1E1__200"),
    ("level3", "r0rpMbiSiG9l_k1w1k1w1__250"),
    ("level5", "5085F8ilJSSSSSSNSm_21e101M1O1__w66"),
    ("level5", "q02joqzip9qqirbr9aiacAi_c1o1s1c1__E04"),
    ("level4", "r00z00A00j9riqq9ri_c1E1g1g1__G0h"),
];

fn normalized(bytes: &[u8]) -> Value {
    let mut value: Value = serde_json::from_slice(bytes).unwrap();
    value.as_object_mut().unwrap().remove("elapsedMs").unwrap();
    value
}

fn measure_ms(binary: &Path, param: &str, expected: &Value, jobs: usize) -> f64 {
    let start = Instant::now();
    let output = Command::new(binary)
        .env("PUYO2_PNSOLVE_JOBS", jobs.to_string())
        .args(["-param", param, "-pretty=false", "-expand-equivalent-hands"])
        .output()
        .unwrap();
    let elapsed = start.elapsed();
    assert!(
        output.status.success(),
        "{param}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(&normalized(&output.stdout), expected, "{binary:?} {param}");
    elapsed.as_secs_f64() * 1000.0
}

#[derive(Default)]
struct Benchmark {
    baseline: Option<PathBuf>,
    current_ms: f64,
    baseline_ms: f64,
}

fn median(samples: &mut [f64]) -> f64 {
    samples.sort_unstable_by(f64::total_cmp);
    samples[samples.len() / 2]
}

impl Benchmark {
    fn run(
        &mut self,
        param: &str,
        expected: &Value,
        jobs: usize,
        runs: usize,
        warmup: usize,
    ) -> Vec<f64> {
        let current = Path::new(env!("CARGO_BIN_EXE_pnsolve"));
        let mut samples = Vec::with_capacity(runs);
        let mut before = Vec::with_capacity(runs);
        let mut binaries = vec![(current, &mut samples)];
        if let Some(binary) = self.baseline.as_deref() {
            binaries.push((binary, &mut before));
        }
        for round in 0..warmup + runs {
            for (binary, times) in &mut binaries {
                let ms = measure_ms(binary, param, expected, jobs);
                if round >= warmup {
                    times.push(ms);
                }
            }
            binaries.reverse();
        }
        print!(
            "{param} searched={} matched={}",
            expected["searched"], expected["matched"]
        );
        if warmup == 0 {
            print!(" runs_ms={samples:.3?}");
        }
        let ms = median(&mut samples);
        self.current_ms += ms;
        if warmup == 0 {
            print!(" median_ms={ms:.3} max_ms={:.3}", samples[runs - 1]);
        } else {
            print!(" current_ms={ms:.3}");
        }
        if !before.is_empty() {
            if warmup == 0 {
                print!(" baseline_runs_ms={before:.3?}");
            }
            let base = median(&mut before);
            self.baseline_ms += base;
            print!(" baseline_ms={base:.3} speedup={:.2}x", base / ms);
        }
        println!();
        samples
    }

    fn summary(&self) {
        print!("current_total_ms={:.3}", self.current_ms);
        if self.baseline.is_some() {
            print!(
                " baseline_total_ms={:.3} speedup={:.2}x",
                self.baseline_ms,
                self.baseline_ms / self.current_ms
            );
        }
        println!();
    }
}

fn bench_fixtures(root: &Path, bench: &mut Benchmark, eight_only: bool) {
    let jobs = env::var("PUYO2_PNSOLVE_JOBS")
        .ok()
        .and_then(|s| s.parse().ok())
        .filter(|&n| n > 0)
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, usize::from));
    let runs = if env::args().any(|arg| arg == "--once") {
        1
    } else {
        3
    };
    let suite = if eight_only {
        "eight hands"
    } else {
        "all fixtures"
    };
    println!("pnsolve: {suite}, workers={jobs} runs_per_case={runs} warmup=0");
    let mut cases = 0;
    let mut slow = 0;
    let mut worst = 0.0_f64;
    for level in 1..=9 {
        let dir = root.join(format!("level{level}"));
        for (index, param) in fs::read_to_string(dir.join("list"))
            .unwrap()
            .lines()
            .enumerate()
        {
            let path = dir.join("results").join(format!("{param}.json"));
            let expected = normalized(&fs::read(path).unwrap());
            if eight_only && expected["haipuyo"].as_str().unwrap().len() != 16 {
                continue;
            }
            cases += 1;
            print!("level{level}/{} ", index + 1);
            for ms in bench.run(param, &expected, jobs, runs, 0) {
                slow += usize::from(ms >= 60_000.0);
                worst = worst.max(ms);
            }
        }
    }
    assert!(cases > 0, "no fixtures for {suite}");
    println!(
        "cases={cases} runs={} max_ms={worst:.3} at_least_60s={slow}",
        cases * runs
    );
}

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test/pnsolve");
    let mut bench = Benchmark {
        baseline: env::var_os("PUYO2_BENCH_BASELINE").map(PathBuf::from),
        ..Benchmark::default()
    };
    let eight_only = env::args().any(|arg| arg == "--eight");
    if eight_only || env::args().any(|arg| arg == "--all") {
        bench_fixtures(&root, &mut bench, eight_only);
    } else {
        println!("pnsolve: 1 worker, median of {SAMPLES} runs after 1 warm-up");
        for &(level, param) in CASES {
            let path = root
                .join(level)
                .join("results")
                .join(format!("{param}.json"));
            let expected = normalized(&fs::read(path).unwrap());
            bench.run(param, &expected, 1, SAMPLES, 1);
        }
    }
    bench.summary();
}
