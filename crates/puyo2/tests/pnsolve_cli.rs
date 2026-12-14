mod common;

use serde::Deserialize;

use puyo2::{BitField, parse_ips_nazo_url, parse_simple_hands};

use crate::common::{output_strings, run_bin, run_bin_with_env};

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
struct SolveConditionJson {
    q0: usize,
    q1: usize,
    q2: usize,
    text: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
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

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
struct SolveOutputJson {
    input: String,
    #[serde(rename = "initialField")]
    initial_field: String,
    haipuyo: String,
    status: String,
    #[serde(default)]
    error: String,
    condition: SolveConditionJson,
    searched: usize,
    matched: usize,
    #[serde(rename = "elapsedMs")]
    elapsed_ms: u64,
    solutions: Vec<SolveSolutionJson>,
}

fn decode_output(stdout: &str) -> SolveOutputJson {
    serde_json::from_str(stdout).unwrap_or_else(|err| panic!("invalid json: {err}\n{stdout}"))
}

fn is_all_clear_field(field: &str) -> bool {
    field.chars().all(|ch| ch == 'a')
}

fn normalized_output(mut out: SolveOutputJson) -> SolveOutputJson {
    out.elapsed_ms = 0;
    out
}

fn assert_outputs_equal_ignoring_elapsed(left: &str, right: &str) {
    let left = normalized_output(decode_output(left));
    let right = normalized_output(decode_output(right));
    assert_eq!(left, right);
}

fn assert_elapsed_ms_present(out: &SolveOutputJson) {
    assert!(
        out.elapsed_ms < 60_000,
        "elapsedMs looks unreasonable: {}",
        out.elapsed_ms
    );
}

fn assert_solution_replays_with_last_hand_chain(param: &str, solution: &SolveSolutionJson) {
    let decoded = parse_ips_nazo_url(param).unwrap();
    let hands = parse_simple_hands(&solution.hands).unwrap();
    let mut field =
        BitField::from_mattulwan_and_haipuyo(&decoded.initial_field, &decoded.haipuyo).unwrap();

    for (index, hand) in hands.iter().enumerate() {
        let (placed, _) = field.place_puyo(hand.puyo_set, hand.position);
        assert!(placed, "hand must be placeable: {}", solution.hands);

        let before_simulate = field.mattulwan_editor_param();
        let mut simulation = field.clone_for_simulation();
        let result = simulation.simulate_detail();
        let after_simulate = result.bit_field.as_ref().unwrap().mattulwan_editor_param();

        if index + 1 == hands.len() {
            assert!(result.chains > 0, "last hand must trigger a chain");
            assert_eq!(before_simulate, solution.initial_field);
            assert_eq!(after_simulate, solution.final_field);
            assert_eq!(result.chains, solution.chains);
            assert_eq!(result.score, solution.score);
        } else {
            assert_eq!(result.chains, 0, "prefix must not chain before last hand");
            field = result.bit_field.unwrap();
        }
    }
}

fn assert_solution_replays_allowing_intermediate_chains(param: &str, solution: &SolveSolutionJson) {
    let decoded = parse_ips_nazo_url(param).unwrap();
    let hands = parse_simple_hands(&solution.hands).unwrap();
    let mut field =
        BitField::from_mattulwan_and_haipuyo(&decoded.initial_field, &decoded.haipuyo).unwrap();

    for (index, hand) in hands.iter().enumerate() {
        let (placed, _) = field.place_puyo(hand.puyo_set, hand.position);
        assert!(placed, "hand must be placeable: {}", solution.hands);

        let before_simulate = field.mattulwan_editor_param();
        let mut simulation = field.clone_for_simulation();
        let result = simulation.simulate_detail();
        let after_simulate = result.bit_field.as_ref().unwrap().mattulwan_editor_param();

        if index + 1 == hands.len() {
            assert_eq!(before_simulate, solution.initial_field);
            assert_eq!(after_simulate, solution.final_field);
            assert_eq!(result.chains, solution.chains);
            assert_eq!(result.score, solution.score);
        }

        field = result.bit_field.unwrap();
    }
}

#[test]
fn pnsolve_pretty_json_matches_go_contract() {
    let param = "800F08J08A0EB_8161__270";
    let decoded = parse_ips_nazo_url(param).unwrap();
    let output = run_bin("pnsolve", &["-param", param], None);
    let (stdout, stderr) = output_strings(&output);

    assert!(output.status.success(), "stderr={stderr}");
    assert!(stderr.is_empty());

    let out = decode_output(&stdout);
    assert_eq!(out.initial_field, decoded.initial_field);
    assert_eq!(out.haipuyo, decoded.haipuyo);
    assert_eq!(out.condition.q0, decoded.condition.q0);
    assert_eq!(out.condition.q1, decoded.condition.q1);
    assert_eq!(out.condition.q2, decoded.condition.q2);
    assert_eq!(out.condition.text, decoded.condition.text);
    assert_eq!(out.matched, out.solutions.len());
    assert_eq!(out.status, "ok");
    assert!(out.searched >= out.matched);
    assert_elapsed_ms_present(&out);
    assert!(stdout.contains("\n  \"status\": \"ok\""));

    for solution in out.solutions {
        assert_eq!(solution.initial_field.len(), 78);
        assert_eq!(solution.final_field.len(), 78);
        assert_eq!(solution.clear, is_all_clear_field(&solution.final_field));
    }
}

#[test]
fn pnsolve_compact_json_matches_go_contract() {
    let param = "80080080oM0oM098_4141__u03";
    let output = run_bin("pnsolve", &["-param", param, "-pretty=false"], None);
    let (stdout, stderr) = output_strings(&output);

    assert!(output.status.success(), "stderr={stderr}");
    assert!(stderr.is_empty());
    assert!(!stdout.contains("\n  \""));

    let out = decode_output(&stdout);
    assert_eq!(out.input, param);
    assert_elapsed_ms_present(&out);
    assert!(matches!(out.status.as_str(), "ok" | "no_solution"));
}

#[test]
fn pnsolve_default_matches_explicit_optimization_flags() {
    let param = "800F08J08A0EB_8161__270";
    let default_output = run_bin("pnsolve", &["-param", param, "-pretty=false"], None);
    let explicit_output = run_bin(
        "pnsolve",
        &[
            "-param",
            param,
            "-pretty=false",
            "-dedup",
            "same_pair_order",
            "-simulate",
            "fast_intermediate",
        ],
        None,
    );

    assert_eq!(output_strings(&default_output).1, "");
    assert_eq!(output_strings(&explicit_output).1, "");
    assert_outputs_equal_ignoring_elapsed(
        &output_strings(&default_output).0,
        &output_strings(&explicit_output).0,
    );
}

#[test]
fn pnsolve_same_pair_order_is_noop_without_stop_on_chain() {
    let param = "jjgqqqqqqqqq_q1q1q1__u06";
    let same_pair_output = run_bin(
        "pnsolve",
        &[
            "-param",
            param,
            "-pretty=false",
            "-dedup",
            "same_pair_order",
            "-simulate",
            "detail_always",
        ],
        None,
    );
    let off_output = run_bin(
        "pnsolve",
        &[
            "-param",
            param,
            "-pretty=false",
            "-dedup",
            "off",
            "-simulate",
            "detail_always",
        ],
        None,
    );

    assert_eq!(output_strings(&same_pair_output).1, "");
    assert_eq!(output_strings(&off_output).1, "");
    assert_outputs_equal_ignoring_elapsed(
        &output_strings(&same_pair_output).0,
        &output_strings(&off_output).0,
    );

    let out = decode_output(&output_strings(&same_pair_output).0);
    assert_eq!(out.matched, out.solutions.len());
    assert_eq!(out.matched, 4);
    assert_elapsed_ms_present(&out);
}

#[test]
fn pnsolve_invalid_flags_and_input_match_go_failures() {
    let invalid_dedup = run_bin(
        "pnsolve",
        &["-param", "800F08J08A0EB_8161__270", "-dedup", "x"],
        None,
    );
    let invalid_simulate = run_bin(
        "pnsolve",
        &["-param", "800F08J08A0EB_8161__270", "-simulate", "x"],
        None,
    );
    let invalid_input = run_bin("pnsolve", &["-param", "!"], None);

    assert!(!invalid_dedup.status.success());
    assert!(
        output_strings(&invalid_dedup)
            .1
            .contains("unknown dedup mode")
    );

    assert!(!invalid_simulate.status.success());
    assert!(
        output_strings(&invalid_simulate)
            .1
            .contains("unknown simulate policy")
    );

    assert!(!invalid_input.status.success());
    assert!(output_strings(&invalid_input).1.contains("parse error"));
}

#[test]
fn pnsolve_search_failed_json_matches_go_contract() {
    let param = "o00800c00b00j00z35xx4yxiqr9aticBIbrA_G1A1__u0b";
    let output = run_bin("pnsolve", &["-param", param, "-pretty=false"], None);
    let (stdout, stderr) = output_strings(&output);

    assert!(output.status.success(), "stderr={stderr}");
    assert!(stderr.is_empty());

    let out = decode_output(&stdout);
    assert_eq!(out.status, "search_failed");
    assert!(!out.error.is_empty());
    assert_eq!(out.matched, 0);
    assert_elapsed_ms_present(&out);
    assert!(out.solutions.is_empty());
}

#[test]
fn pnsolve_no_index_13_panic_regression() {
    let param = "4r06P06904S04y03903N03Q02Q02k_A101o1E1__u07";
    let output = run_bin("pnsolve", &["-param", param, "-pretty=false"], None);
    let (stdout, stderr) = output_strings(&output);

    assert!(output.status.success(), "stderr={stderr}");
    assert!(stderr.is_empty());

    let out = decode_output(&stdout);
    assert_ne!(out.status, "search_failed");
    assert_elapsed_ms_present(&out);
    assert!(!out.error.contains("index out of range [13]"));
}

#[test]
fn pnsolve_non_all_clear_no_hands_regression_matches_go() {
    let param =
        "~000000000000000000000000000000000000000000000000000000000000000000000000111101___a01";
    let output = run_bin("pnsolve", &["-param", param, "-pretty=false"], None);
    let (stdout, stderr) = output_strings(&output);

    assert!(output.status.success(), "stderr={stderr}");
    assert!(stderr.is_empty());

    let out = decode_output(&stdout);
    assert_eq!(out.haipuyo, "");
    assert_eq!(out.searched, 1);
    assert_eq!(out.matched, 1);
    assert_eq!(out.solutions.len(), 1);
    assert!(!out.solutions[0].clear);
    assert!(!is_all_clear_field(&out.solutions[0].final_field));
    assert_eq!(out.status, "ok");
    assert_eq!(out.solutions[0].hands, "");
    assert!(out.solutions[0].chains > 0);
    assert!(out.solutions[0].score > 0);
    assert_elapsed_ms_present(&out);
}

#[test]
fn pnsolve_parallel_matches_single_worker_output() {
    let param = "jjgqqqqqqqqq_q1q1q1__u06";
    let single = run_bin_with_env(
        "pnsolve",
        &["-param", param, "-pretty=false"],
        None,
        &[("PUYO2_PNSOLVE_JOBS", "1")],
    );
    let parallel = run_bin_with_env(
        "pnsolve",
        &["-param", param, "-pretty=false"],
        None,
        &[("PUYO2_PNSOLVE_JOBS", "4")],
    );

    assert_eq!(output_strings(&single).1, "");
    assert_eq!(output_strings(&parallel).1, "");
    assert_outputs_equal_ignoring_elapsed(&output_strings(&single).0, &output_strings(&parallel).0);
}

#[test]
fn pnsolve_parallel_solution_order_is_stable() {
    let param = "jjgqqqqqqqqq_q1q1q1__u06";
    let jobs_2 = run_bin_with_env(
        "pnsolve",
        &["-param", param, "-pretty=false"],
        None,
        &[("PUYO2_PNSOLVE_JOBS", "2")],
    );
    let jobs_4 = run_bin_with_env(
        "pnsolve",
        &["-param", param, "-pretty=false"],
        None,
        &[("PUYO2_PNSOLVE_JOBS", "4")],
    );
    let jobs_8 = run_bin_with_env(
        "pnsolve",
        &["-param", param, "-pretty=false"],
        None,
        &[("PUYO2_PNSOLVE_JOBS", "8")],
    );

    let out_2 = decode_output(&output_strings(&jobs_2).0);
    let out_4 = decode_output(&output_strings(&jobs_4).0);
    let out_8 = decode_output(&output_strings(&jobs_8).0);

    let hands_2 = out_2
        .solutions
        .iter()
        .map(|solution| solution.hands.clone())
        .collect::<Vec<_>>();
    let hands_4 = out_4
        .solutions
        .iter()
        .map(|solution| solution.hands.clone())
        .collect::<Vec<_>>();
    let hands_8 = out_8
        .solutions
        .iter()
        .map(|solution| solution.hands.clone())
        .collect::<Vec<_>>();

    assert_eq!(hands_2, hands_4);
    assert_eq!(hands_2, hands_8);
    assert_eq!(out_2.searched, out_4.searched);
    assert_eq!(out_2.searched, out_8.searched);
    assert_elapsed_ms_present(&out_2);
    assert_elapsed_ms_present(&out_4);
    assert_elapsed_ms_present(&out_8);
}

#[test]
fn pnsolve_parallel_search_failed_json_matches_go_contract() {
    let param = "o00800c00b00j00z35xx4yxiqr9aticBIbrA_G1A1__u0b";
    let output = run_bin_with_env(
        "pnsolve",
        &["-param", param, "-pretty=false"],
        None,
        &[("PUYO2_PNSOLVE_JOBS", "4")],
    );
    let (stdout, stderr) = output_strings(&output);

    assert!(output.status.success(), "stderr={stderr}");
    assert!(stderr.is_empty());

    let out = decode_output(&stdout);
    assert_eq!(out.status, "search_failed");
    assert!(!out.error.is_empty());
    assert_eq!(out.matched, 0);
    assert_elapsed_ms_present(&out);
    assert!(out.solutions.is_empty());
}

#[test]
fn pnsolve_expand_equivalent_hands_is_not_noop() {
    let param = "3k03k03k01903k03k03k0190_G1s101__278";
    let normal = run_bin("pnsolve", &["-param", param, "-pretty=false"], None);
    let expanded = run_bin(
        "pnsolve",
        &["-param", param, "-pretty=false", "-expand-equivalent-hands"],
        None,
    );

    let normal_out = decode_output(&output_strings(&normal).0);
    let expanded_out = decode_output(&output_strings(&expanded).0);

    assert_eq!(normal_out.status, "ok");
    assert_eq!(normal_out.matched, 2);
    assert_elapsed_ms_present(&normal_out);
    assert_eq!(expanded_out.status, "ok");
    assert_eq!(expanded_out.matched, 2);
    assert_elapsed_ms_present(&expanded_out);
    assert_eq!(
        expanded_out
            .solutions
            .iter()
            .map(|solution| solution.hands.clone())
            .collect::<Vec<_>>(),
        vec!["yy31bb01rr11".to_string(), "yy31bb01rr21".to_string()]
    );

    for solution in &expanded_out.solutions {
        assert_solution_replays_allowing_intermediate_chains(param, solution);
    }
}

#[test]
fn pnsolve_expand_equivalent_hands_returns_expected_solutions() {
    let param = "1hgaaaaaaaaa_c1c1c1__u06";
    let output = run_bin(
        "pnsolve",
        &["-param", param, "-pretty=false", "-expand-equivalent-hands"],
        None,
    );
    let (stdout, stderr) = output_strings(&output);

    assert!(output.status.success(), "stderr={stderr}");
    assert!(stderr.is_empty());

    let out = decode_output(&stdout);
    assert_eq!(out.status, "ok");
    assert_eq!(out.matched, 4);
    assert_elapsed_ms_present(&out);
    assert_eq!(
        out.solutions
            .iter()
            .map(|solution| solution.hands.clone())
            .collect::<Vec<_>>(),
        vec![
            "rg12rg21rg41".to_string(),
            "rg21rg12rg41".to_string(),
            "rg21rg40rg01".to_string(),
            "rg40rg21rg01".to_string(),
        ]
    );

    for solution in &out.solutions {
        assert_solution_replays_with_last_hand_chain(param, solution);
    }
}

#[test]
fn pnsolve_expand_equivalent_hands_parallel_matches_single_worker() {
    let param = "1hgaaaaaaaaa_c1c1c1__u06";
    let single = run_bin_with_env(
        "pnsolve",
        &["-param", param, "-pretty=false", "-expand-equivalent-hands"],
        None,
        &[("PUYO2_PNSOLVE_JOBS", "1")],
    );
    let parallel = run_bin_with_env(
        "pnsolve",
        &["-param", param, "-pretty=false", "-expand-equivalent-hands"],
        None,
        &[("PUYO2_PNSOLVE_JOBS", "4")],
    );

    assert_eq!(output_strings(&single).1, "");
    assert_eq!(output_strings(&parallel).1, "");
    assert_outputs_equal_ignoring_elapsed(&output_strings(&single).0, &output_strings(&parallel).0);
}

#[test]
fn pnsolve_expand_equivalent_hands_parallel_matches_single_worker_with_intermediate_chains() {
    let param = "3k03k03k01903k03k03k0190_G1s101__278";
    let single = run_bin_with_env(
        "pnsolve",
        &["-param", param, "-pretty=false", "-expand-equivalent-hands"],
        None,
        &[("PUYO2_PNSOLVE_JOBS", "1")],
    );
    let parallel = run_bin_with_env(
        "pnsolve",
        &["-param", param, "-pretty=false", "-expand-equivalent-hands"],
        None,
        &[("PUYO2_PNSOLVE_JOBS", "4")],
    );

    assert_eq!(output_strings(&single).1, "");
    assert_eq!(output_strings(&parallel).1, "");
    assert_outputs_equal_ignoring_elapsed(&output_strings(&single).0, &output_strings(&parallel).0);

    let out = decode_output(&output_strings(&single).0);
    assert_eq!(out.status, "ok");
    assert_eq!(out.matched, 2);
    assert_elapsed_ms_present(&out);
}

#[test]
fn pnsolve_expand_equivalent_hands_search_failed_stays_json() {
    let param = "o00800c00b00j00z35xx4yxiqr9aticBIbrA_G1A1__u0b";
    let output = run_bin_with_env(
        "pnsolve",
        &["-param", param, "-pretty=false", "-expand-equivalent-hands"],
        None,
        &[("PUYO2_PNSOLVE_JOBS", "4")],
    );
    let (stdout, stderr) = output_strings(&output);

    assert!(output.status.success(), "stderr={stderr}");
    assert!(stderr.is_empty());

    let out = decode_output(&stdout);
    assert_eq!(out.status, "search_failed");
    assert!(!out.error.is_empty());
    assert_eq!(out.matched, 0);
    assert_elapsed_ms_present(&out);
    assert!(out.solutions.is_empty());
}

#[test]
fn chain_search_preserves_every_path_and_solution_in_order() {
    for param in [
        "1hgaaaaaaaaa_c1c1c1__u06", // Equivalent prefixes with solutions.
        "~rrr_01e1e1__v01",         // Matches both before and after an earlier chain.
        "~ppp_U1e1__w51",           // Purple with a targeted clear.
        "~ppp_k1w1__250",           // Every axis is the target color.
        "~ppp_U1e1__250",           // Matches without a chain on the last move.
        "~rrgg_01e1__u02",          // Exactly four pieces per link.
        "~rrgg_c1c1__u02",          // Same exact bound with shared colors.
        "~rrrbbb_c1E1__u02",        // Red falls into a second link after blue clears.
        "~rrrbbb_o1E1__x12",        // Both pairs can contribute blue to the first link.
        "~orrgg_01e1e101__x12",     // Intermediate matches and equivalent subtrees.
        "~ggg_010101e1__w02",       // Matching subtrees must be reported again.
        "~rr_01e1__200",            // All clear.
        "~r0000r_0101__200",        // Just enough pieces to bridge a gap.
        "~r0000r.r0000r_0101__200", // Two groups need no bridge.
        "~rrr_01e101__G04",         // Simultaneous erasure.
        "~orrggo_c1c1__E02",        // Two colors at once.
        "~orrggo_c1c1__I02",        // Two groups at once.
        "~orrggo_c1c1__G0a",        // Ten including two garbage pieces.
        "~rrr_01__Q05",             // Five connected pieces.
        "~rrrr_01e1__u01",          // Unsettled initial field.
        "0_c1c1__u00",              // A zero-chain target can match without firing.
        "0_0101e1e1__u03",          // Impossible even with every piece.
        // Eight pairs split across workers, with an early clear at the ceiling.
        "S6SS6SS6SSeSSeSSeSSSSSSSSSSSSSSSSSSSSSS_01e1G1s10101G1e1__u01",
    ] {
        for expand in [false, true] {
            let mut args = vec!["-param", param, "-pretty=false"];
            if expand {
                args.push("-expand-equivalent-hands");
            }
            let run = |args: &[&str], jobs| {
                let output =
                    run_bin_with_env("pnsolve", args, None, &[("PUYO2_PNSOLVE_JOBS", jobs)]);
                let (stdout, stderr) = output_strings(&output);
                assert!(output.status.success(), "{param} {stderr}");
                let out = normalized_output(decode_output(&stdout));
                assert_ne!(out.status, "search_failed");
                out
            };
            let single = run(&args, "1");
            let parallel = run(&args, "4");
            args.extend(["-simulate", "detail_always"]);
            let reference = run(&args, "1");
            assert_eq!(single, reference, "{param} expand={expand}");
            assert_eq!(parallel, reference, "{param} expand={expand}");
        }
    }
}
