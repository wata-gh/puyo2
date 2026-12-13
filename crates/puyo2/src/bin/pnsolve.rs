#[path = "../cli_common.rs"]
mod cli_common;

use std::{
    cell::RefCell,
    process,
    rc::Rc,
    str::FromStr,
    sync::atomic::{AtomicUsize, Ordering},
    thread,
    time::Instant,
};

use serde::Serialize;

use puyo2::{
    BitField, DedupMode, Hand, IPSNazoCondition, PuyoSet, RensaResult, SearchCondition,
    SearchResult, SimulatePolicy, evaluate_ips_nazo_condition, haipuyo_to_puyo_sets,
    parse_ips_nazo_url, to_simple_hands,
};

use crate::cli_common::{
    catch_unwind_silent, collect_args, parse_bool_value, parse_flag_value,
    read_single_non_empty_input_from_stdin,
};

#[derive(Clone, Debug, Default, Serialize)]
struct SolveConditionJson {
    q0: usize,
    q1: usize,
    q2: usize,
    text: String,
}

#[derive(Clone, Debug, Default, Serialize)]
struct SolveSolutionJson {
    hands: String,
    chains: usize,
    score: usize,
    clear: bool,
    #[serde(rename = "initialField")]
    initial_field: String,
    #[serde(rename = "finalField")]
    final_field: String,
}

#[derive(Clone, Debug, Default, Serialize)]
struct SolveOutputJson {
    input: String,
    #[serde(rename = "initialField")]
    initial_field: String,
    haipuyo: String,
    condition: SolveConditionJson,
    status: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    error: String,
    searched: usize,
    matched: usize,
    #[serde(rename = "elapsedMs")]
    elapsed_ms: u64,
    solutions: Vec<SolveSolutionJson>,
}

#[derive(Clone, Debug, Default)]
struct SearchAccum {
    searched: usize,
    solutions: Vec<SolveSolutionJson>,
}

#[derive(Clone, Debug)]
struct SearchOptions {
    disable_chigiri: bool,
    dedup_mode: DedupMode,
    simulate_policy: SimulatePolicy,
    expand_equivalent_hands: bool,
}

impl SearchOptions {
    fn enumerates_all_paths(&self) -> bool {
        self.expand_equivalent_hands
            || matches!(self.dedup_mode, DedupMode::Off | DedupMode::SamePairOrder)
    }

    fn search(&self, field: BitField, pairs: &[PuyoSet]) -> SearchCondition {
        let mut search = SearchCondition::with_bit_field_and_puyo_sets(field, pairs.to_vec());
        search.disable_chigiri = self.disable_chigiri;
        search.dedup_mode = if self.expand_equivalent_hands {
            DedupMode::Off
        } else {
            self.dedup_mode
        };
        search.simulate_policy = self.simulate_policy;
        search.stop_on_chain = false;
        search
    }
}

fn new_solution(
    prefix: &str,
    hands: &[Hand],
    before: &BitField,
    result: &RensaResult,
) -> SolveSolutionJson {
    let after = result
        .bit_field
        .as_ref()
        .expect("simulation must include the final field");
    SolveSolutionJson {
        hands: format!(
            "{prefix}{}",
            to_simple_hands(hands).expect("hands must be serializable")
        ),
        chains: result.chains,
        score: result.score,
        clear: after.is_empty(),
        initial_field: before.mattulwan_editor_param(),
        final_field: after.mattulwan_editor_param(),
    }
}

fn condition_json(condition: &IPSNazoCondition) -> SolveConditionJson {
    SolveConditionJson {
        q0: condition.q0,
        q1: condition.q1,
        q2: condition.q2,
        text: condition.text.clone(),
    }
}

fn resolve_parallel_jobs() -> usize {
    std::env::var("PUYO2_PNSOLVE_JOBS")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|value| *value > 0)
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |count| count.get()))
}

fn record_if_matched(
    out: &mut SearchAccum,
    prefix: &str,
    sr: &SearchResult,
    condition: &IPSNazoCondition,
) {
    out.searched += 1;
    let before = sr.before_simulate.as_ref().expect("before_simulate");
    let result = sr.rensa_result.as_ref().expect("rensa_result");
    if condition.matches_simulation(before, result) {
        out.solutions
            .push(new_solution(prefix, &sr.hands, before, result));
    }
}

fn search_job(
    field: BitField,
    prefix: &[Hand],
    pairs: &[PuyoSet],
    condition: &IPSNazoCondition,
    options: &SearchOptions,
) -> SearchAccum {
    let prefix = to_simple_hands(prefix).expect("hands must be serializable");
    let mut solutions = Vec::new();
    if !options.disable_chigiri
        && options.simulate_policy != SimulatePolicy::DetailAlways
        && options.enumerates_all_paths()
        && let Some(searched) = condition.try_search_chains(
            field,
            pairs,
            options.expand_equivalent_hands,
            |hands, before, result| solutions.push(new_solution(&prefix, hands, before, result)),
        )
    {
        return SearchAccum {
            searched,
            solutions,
        };
    }

    let mut search = options.search(field, pairs);
    let output = Rc::new(RefCell::new(SearchAccum::default()));
    let handle = Rc::clone(&output);
    let condition = condition.clone();
    let record = move |sr: &SearchResult| {
        record_if_matched(&mut handle.borrow_mut(), &prefix, sr, &condition);
    };
    if options.expand_equivalent_hands {
        search.each_hand_callback = Some(Box::new(move |sr| {
            record(sr);
            true
        }));
    } else {
        search.last_callback = Some(Box::new(record));
    }
    search.search_with_puyo_sets_v2();
    output.take()
}

fn run_search(
    initial: BitField,
    pairs: &[PuyoSet],
    condition: &IPSNazoCondition,
    options: &SearchOptions,
    jobs: usize,
) -> SearchAccum {
    if pairs.len() == 1 || jobs <= 1 {
        return search_job(initial, &[], pairs, condition, options);
    }

    // A first move can leave much more work than another. Split large searches
    // again, except when state deduplication needs a single set per first move.
    let split = if pairs.len() >= 7 && options.enumerates_all_paths() {
        2
    } else {
        1
    };
    let (prefix, remaining) = pairs.split_at(split);
    let mut search = options.search(initial, prefix);
    let roots = Rc::new(RefCell::new(Vec::new()));
    let handle = Rc::clone(&roots);
    let expand = options.expand_equivalent_hands;
    search.each_hand_callback = Some(Box::new(move |sr| {
        if expand || sr.depth == split {
            handle.borrow_mut().push(sr.clone());
        }
        true
    }));
    search.search_with_puyo_sets_v2();
    let roots = roots.take();

    // At most 22 + 22² prefixes. Workers only claim an index. Keep each
    // subtree together so merging in traversal order also preserves early hits.
    let next = AtomicUsize::new(0);
    let mut subtrees = vec![SearchAccum::default(); roots.len()];
    thread::scope(|scope| {
        let mut handles = Vec::new();
        for _ in 0..jobs.min(roots.len()) {
            handles.push(scope.spawn(|| {
                let mut completed = Vec::new();
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(root) = roots.get(index) else { break };
                    if root.depth == split {
                        let field = root
                            .rensa_result
                            .as_ref()
                            .and_then(|r| r.bit_field)
                            .expect("root search must have a final field");
                        let output = search_job(field, &root.hands, remaining, condition, options);
                        completed.push((index, output));
                    }
                }
                completed
            }));
        }
        for handle in handles {
            let completed = handle
                .join()
                .unwrap_or_else(|err| std::panic::resume_unwind(err));
            for (index, output) in completed {
                subtrees[index] = output;
            }
        }
    });

    let mut out = SearchAccum::default();
    for (root, subtree) in roots.iter().zip(subtrees) {
        if expand {
            record_if_matched(&mut out, "", root, condition);
        }
        out.searched += subtree.searched;
        out.solutions.extend(subtree.solutions);
    }
    out
}

fn main() {
    let mut url_input = String::new();
    let mut param_input = String::new();
    let mut disable_chigiri = false;
    let mut pretty = true;
    let mut dedup_mode = DedupMode::SamePairOrder.to_string();
    let mut simulate_policy = SimulatePolicy::FastIntermediate.to_string();
    let mut expand_equivalent_hands = false;

    let mut args = collect_args().into_iter();
    while let Some(arg) = args.next() {
        if let Some(value) =
            parse_flag_value(&arg, &mut args, "-url", "--url").unwrap_or_else(|err| {
                eprintln!("{err}");
                process::exit(1);
            })
        {
            url_input = value;
            continue;
        }
        if let Some(value) =
            parse_flag_value(&arg, &mut args, "-param", "--param").unwrap_or_else(|err| {
                eprintln!("{err}");
                process::exit(1);
            })
        {
            param_input = value;
            continue;
        }
        if let Some(value) =
            parse_flag_value(&arg, &mut args, "-dedup", "--dedup").unwrap_or_else(|err| {
                eprintln!("{err}");
                process::exit(1);
            })
        {
            dedup_mode = value;
            continue;
        }
        if let Some(value) = parse_flag_value(&arg, &mut args, "-simulate", "--simulate")
            .unwrap_or_else(|err| {
                eprintln!("{err}");
                process::exit(1);
            })
        {
            simulate_policy = value;
            continue;
        }
        if let Some(value) = parse_flag_value(&arg, &mut args, "-pretty", "--pretty")
            .unwrap_or_else(|err| {
                eprintln!("{err}");
                process::exit(1);
            })
        {
            pretty = parse_bool_value(&value, "-pretty").unwrap_or_else(|err| {
                eprintln!("{err}");
                process::exit(1);
            });
            continue;
        }
        if arg == "-disablechigiri" || arg == "--disablechigiri" {
            disable_chigiri = true;
            continue;
        }
        if arg == "-expand-equivalent-hands" || arg == "--expand-equivalent-hands" {
            expand_equivalent_hands = true;
            continue;
        }
        eprintln!("unknown argument: {arg}");
        process::exit(1);
    }

    let input = if !url_input.trim().is_empty() {
        url_input.trim().to_string()
    } else if !param_input.trim().is_empty() {
        param_input.trim().to_string()
    } else {
        match read_single_non_empty_input_from_stdin() {
            Ok(value) => value,
            Err(err) => {
                eprintln!("stdin error: {err}");
                process::exit(1);
            }
        }
    };

    let decoded = match parse_ips_nazo_url(&input) {
        Ok(decoded) => decoded,
        Err(err) => {
            eprintln!("parse error: {err}");
            process::exit(1);
        }
    };
    let parsed_dedup_mode = DedupMode::from_str(&dedup_mode).unwrap_or_else(|err| {
        eprintln!("{err}");
        process::exit(1);
    });
    let parsed_simulate_policy = SimulatePolicy::from_str(&simulate_policy).unwrap_or_else(|err| {
        eprintln!("{err}");
        process::exit(1);
    });

    let mut out = SolveOutputJson {
        input,
        initial_field: decoded.initial_field.clone(),
        haipuyo: decoded.haipuyo.clone(),
        condition: condition_json(&decoded.condition),
        status: "ok".to_string(),
        error: String::new(),
        searched: 0,
        matched: 0,
        elapsed_ms: 0,
        solutions: Vec::new(),
    };

    let puyo_sets = haipuyo_to_puyo_sets(&decoded.haipuyo).unwrap_or_else(|err| {
        eprintln!("parse error: {err}");
        process::exit(1);
    });
    let jobs = resolve_parallel_jobs();
    let initial = match catch_unwind_silent(|| {
        if decoded.haipuyo.is_empty() {
            BitField::from_mattulwan(&decoded.initial_field)
        } else {
            BitField::from_mattulwan_and_haipuyo(&decoded.initial_field, &decoded.haipuyo)
                .unwrap_or_else(|err| panic!("{err}"))
        }
    }) {
        Ok(initial) => initial,
        Err(err) => {
            out.status = "search_failed".to_string();
            out.error = err;
            let json = if pretty {
                serde_json::to_string_pretty(&out)
            } else {
                serde_json::to_string(&out)
            }
            .unwrap_or_else(|encode_err| {
                eprintln!("json encode error: {encode_err}");
                process::exit(1);
            });
            println!("{json}");
            return;
        }
    };

    let search_started_at = Instant::now();

    if puyo_sets.is_empty() {
        out.searched = 1;
        let (matched, _) = evaluate_ips_nazo_condition(&initial, &decoded.condition);
        if matched {
            let mut simulation = initial.clone_for_simulation();
            let result = simulation.simulate_detail();
            out.solutions.push(new_solution("", &[], &initial, &result));
            out.matched = 1;
        }
    } else {
        let search_result = catch_unwind_silent(|| {
            run_search(
                initial,
                &puyo_sets,
                &decoded.condition,
                &SearchOptions {
                    disable_chigiri,
                    dedup_mode: parsed_dedup_mode,
                    simulate_policy: parsed_simulate_policy,
                    expand_equivalent_hands,
                },
                jobs,
            )
        });

        match search_result {
            Err(err) => {
                out.status = "search_failed".to_string();
                out.error = err;
                out.solutions.clear();
                out.matched = 0;
            }
            Ok(accum) => {
                out.searched = accum.searched;
                out.solutions = accum.solutions;
                out.matched = out.solutions.len();
            }
        }
    }

    let elapsed_ms = search_started_at.elapsed().as_millis();
    out.elapsed_ms = elapsed_ms.min(u128::from(u64::MAX)) as u64;

    if out.status == "ok" && out.matched == 0 {
        out.status = "no_solution".to_string();
    }

    let json_result = if pretty {
        serde_json::to_string_pretty(&out)
    } else {
        serde_json::to_string(&out)
    };
    match json_result {
        Ok(json) => println!("{json}"),
        Err(err) => {
            eprintln!("json encode error: {err}");
            process::exit(1);
        }
    }
}
