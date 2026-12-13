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

fn bench_eight(root: &Path, current: &Path) {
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
    println!("pnsolve: eight hands, workers={jobs} runs_per_case={runs} warmup=0");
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
            if expected["haipuyo"].as_str().unwrap().len() != 16 {
                continue;
            }
            cases += 1;
            let mut samples = Vec::new();
            for _ in 0..runs {
                let ms = measure_ms(current, param, &expected, jobs);
                slow += usize::from(ms >= 60_000.0);
                worst = worst.max(ms);
                samples.push(ms);
            }
            print!(
                "level{level}/{} {param} searched={} matched={} runs_ms={samples:.3?}",
                index + 1,
                expected["searched"],
                expected["matched"]
            );
            samples.sort_unstable_by(f64::total_cmp);
            println!(
                " median_ms={:.3} max_ms={:.3}",
                samples[runs / 2],
                samples[runs - 1]
            );
        }
    }
    assert!(cases > 0, "no eight-hand fixtures");
    println!(
        "cases={cases} runs={} max_ms={worst:.3} at_least_60s={slow}",
        cases * runs
    );
}

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test/pnsolve");
    let current = Path::new(env!("CARGO_BIN_EXE_pnsolve"));
    if env::args().any(|arg| arg == "--eight") {
        return bench_eight(&root, current);
    }
    let baseline = env::var_os("PUYO2_BENCH_BASELINE").map(PathBuf::from);
    println!("pnsolve: 1 worker, median of {SAMPLES} runs after 1 warm-up");
    for &(level, param) in CASES {
        let path = root
            .join(level)
            .join("results")
            .join(format!("{param}.json"));
        let expected = normalized(&fs::read(path).unwrap());
        let mut runs = vec![("current", current, Vec::new())];
        if let Some(binary) = baseline.as_deref() {
            runs.push(("baseline", binary, Vec::new()));
        }
        for round in 0..=SAMPLES {
            for (_, binary, samples) in &mut runs {
                let elapsed = measure_ms(binary, param, &expected, 1);
                if round > 0 {
                    samples.push(elapsed);
                }
            }
            runs.reverse();
        }
        print!(
            "{param} searched={} matched={}",
            expected["searched"], expected["matched"]
        );
        for (label, _, mut samples) in runs {
            samples.sort_unstable_by(f64::total_cmp);
            print!(" {label}_ms={:.3}", samples[SAMPLES / 2]);
        }
        println!();
    }
}
