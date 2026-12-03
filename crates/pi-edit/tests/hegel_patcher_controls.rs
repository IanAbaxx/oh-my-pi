//! CLET-92 — NEGATIVE CONTROLS for the stage-2 hegel properties: proof that
//! each property is NOT VACUOUS.
//!
//! Each control plants a known-bad observation into the SAME checker the
//! property uses (./hegel_patcher_checkers.rs) and asserts the checker
//! panics on exactly its own check — deterministically, with no reliance on
//! a random draw. The plants are the regressions the shapes exist to stop:
//! the stale edit applied at the old number, the unseen anchor applied at
//! the authored number, the echo kept where it must be dropped, the no-op
//! echo written silently. A real-engine sanity pass on an un-planted
//! scenario follows each plant (the checker must stay green on truth).
//!
//! Run: cargo test -p pi-edit --test hegel_patcher_controls

mod common;

#[path = "hegel_patcher_checkers.rs"]
mod checkers;

use std::{
	collections::BTreeSet,
	panic::{AssertUnwindSafe, catch_unwind},
};

use checkers::{
	P1_PATH, P1Intervention, P2_PATH, P2Observed, P3Branch, P3Observed, P3Scenario, P4_PATH,
	P4Observed, check_p1, check_p2, check_p3, check_p4, file_line, p1_scenario_only, splice,
};
use pi_edit::{
	EditMode,
	modes::hashline::{
		apply::{ApplyOptions, EmptyPaste, apply_edits},
		messages::RECOVERY_LINE_REMAP_WARNING,
		types::{Anchor, Cursor, Edit},
	},
};
use serde_json::json;

fn assert_panics_with(check: &str, message_contains: &str, run: impl FnOnce()) {
	let outcome = catch_unwind(AssertUnwindSafe(run));
	let Err(payload) = outcome else {
		panic!("{check}: the planted defect was NOT caught — the property is vacuous");
	};
	let message = payload
		.downcast_ref::<String>()
		.cloned()
		.or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()))
		.unwrap_or_default();
	assert!(
		message.contains(message_contains),
		"{check}: the checker failed on the wrong assertion:\n  expected: {message_contains}\n  \
		 actual:   {message}"
	);
}

// ---------------------------------------------------------------------------
// Drive helpers (real engine; identical copies of the properties' helpers)
// ---------------------------------------------------------------------------

fn put_input(path: &str, tag: &str, a: u32, b: u32, payload: &[String]) -> String {
	let mut s = format!("[{path}#{tag}]\nPUT {a}.={b}:\n");
	for row in payload {
		s.push('+');
		s.push_str(row);
		s.push('\n');
	}
	s
}

fn put_edits(a: u32, b: u32, body: &[String]) -> Vec<Edit> {
	let mut edits: Vec<Edit> = body
		.iter()
		.map(|text| Edit::Insert {
			cursor:      Cursor::BeforeAnchor(Anchor { line: a }),
			text:        text.clone(),
			line_num:    1,
			index:       0,
			replacement: true,
			block_start: None,
		})
		.collect();
	edits.extend((a..=b).map(|line| Edit::Delete {
		anchor:        Anchor { line },
		line_num:      1,
		index:         0,
		old_assertion: None,
	}));
	edits
}

fn p2_scenario_only(
	n: u32,
	k: u32,
	a: u32,
	b: u32,
	seen: &BTreeSet<u32>,
	echo_body: bool,
) -> checkers::P2Scenario {
	let original: Vec<String> = (1..=n).map(file_line).collect();
	let mut current: Vec<String> = (0..k).map(|i| format!("ins_top_{i}")).collect();
	current.extend(original);
	let has_unseen = (a..=b).any(|line| !seen.contains(&line));
	let body: Vec<String> = if echo_body && has_unseen {
		std::iter::once(current[(a - 2) as usize].clone())
			.chain(current[(a - 1) as usize..b as usize].iter().cloned())
			.collect()
	} else {
		(a..=b)
			.map(|line| format!("{} edited", current[(line - 1) as usize]))
			.collect()
	};
	checkers::P2Scenario {
		path: checkers::P2_PATH.into(),
		tag: String::new(),
		current_lines: current,
		a,
		b,
		seen: seen.clone(),
		body,
	}
}

async fn drive_p1(
	n: u32,
	a: u32,
	b: u32,
	payload: &[String],
	intervention: &P1Intervention,
	unknown_tag: bool,
) -> (checkers::P1Scenario, checkers::P1Observed) {
	let mut sc = checkers::p1_scenario_only(n, a, b, payload, intervention, unknown_tag);
	let ws = common::Workspace::new(EditMode::Hashline);
	let original: Vec<String> = (1..=n).map(file_line).collect();
	ws.write(P1_PATH, &original.join("\n"));
	if unknown_tag {
		sc.tag = "FFFF".to_string();
	} else {
		sc.tag = ws.snapshot(P1_PATH, &original.join("\n"), None);
	}
	ws.write(P1_PATH, &sc.current_lines.join("\n"));
	let input = put_input(&sc.path, &sc.tag, sc.a, sc.b, &sc.payload);
	let writer = common::DiskWriter::default();
	let outcome = ws.apply_json(&json!({ "input": input }), &writer).await;
	let obs = checkers::P1Observed {
		outcome:    outcome.map(|o| o.text).map_err(|e| e.to_string()),
		file_after: ws.read(P1_PATH).unwrap_or_default(),
	};
	(sc, obs)
}

async fn drive_p2(
	n: u32,
	k: u32,
	a: u32,
	b: u32,
	seen: &BTreeSet<u32>,
	echo_body: bool,
) -> (checkers::P2Scenario, checkers::P2Observed) {
	let mut sc = p2_scenario_only(n, k, a, b, seen, echo_body);
	let mut ws = common::Workspace::new(EditMode::Hashline);
	ws.config.enforce_seen_lines = true;
	let original: Vec<String> = (1..=n).map(file_line).collect();
	let seen1: Vec<u32> = (a..=b).collect();
	ws.write(P2_PATH, &original.join("\n"));
	ws.snapshot(P2_PATH, &original.join("\n"), Some(&seen1));
	ws.write(P2_PATH, &sc.current_lines.join("\n"));
	let seen_vec: Vec<u32> = sc.seen.iter().copied().collect();
	sc.tag = ws.snapshot(P2_PATH, &sc.current_lines.join("\n"), Some(&seen_vec));
	let input = put_input(&sc.path, &sc.tag, sc.a, sc.b, &sc.body);
	let writer = common::DiskWriter::default();
	let outcome = ws.apply_json(&json!({ "input": input }), &writer).await;
	let obs = P2Observed {
		outcome:    outcome.map(|o| o.text).map_err(|e| e.to_string()),
		file_after: ws.read(P2_PATH).unwrap_or_default(),
	};
	(sc, obs)
}

fn drive_p3_sync(sc: &P3Scenario) -> P3Observed {
	let edits = put_edits(sc.a, sc.b, &sc.body);
	let result = apply_edits(&sc.lines.join("\n"), &edits, ApplyOptions {
		clipboard:      None,
		path:           Some(checkers::P3_PATH),
		on_empty_paste: EmptyPaste::Throw,
	});
	P3Observed {
		outcome: result
			.map(|r| (r.text, r.warnings))
			.map_err(|e| e.to_string()),
	}
}

async fn drive_p4(n: u32, a: u32, b: u32, body: &[String]) -> P4Observed {
	let ws = common::Workspace::new(EditMode::Hashline);
	let lines: Vec<String> = (1..=n).map(file_line).collect();
	let before = lines.join("\n");
	ws.write(P4_PATH, &before);
	let tag = ws.snapshot(P4_PATH, &before, None);
	let input = put_input(P4_PATH, &tag, a, b, body);
	let args = json!({ "input": input });
	let writer = common::DiskWriter::default();
	let mut outcomes = [(); 3].map(|_| Err("not run".to_string()));
	for slot in outcomes.iter_mut() {
		let outcome = ws.apply_json(&args, &writer).await;
		*slot = outcome.map(|o| o.text).map_err(|e| e.to_string());
	}
	P4Observed { outcomes, file_before: before, file_after: ws.read(P4_PATH).unwrap_or_default() }
}

// ---------------------------------------------------------------------------
// Controls
// ---------------------------------------------------------------------------

// --- C1 (P1-S5): a "recovery" that applies the stale edit at the old number -

/// The plant: an anchored line was rewritten by an external writer, so the
/// stale tag must reject — but the observation says the edit was applied at
/// the AUTHORED numbers, overwriting the unrelated row that now holds them.
#[tokio::test]
async fn c1_stale_edit_reapplied_at_the_old_number_is_caught() {
	let (n, a, b) = (12u32, 8u32, 9u32);
	let payload = vec!["pl1".to_string()];
	let intervention = P1Intervention::Rewrite { line: 9 };
	let sc = p1_scenario_only(n, a, b, &payload, &intervention, false);
	assert!(
		matches!(sc.expectation, checkers::P1Expectation::RejectStale),
		"control setup: the scenario must be the reject side"
	);
	let current_text = sc.current_lines.join("\n");
	let planted_file = splice(&sc.current_lines, a, b, &payload);
	assert_ne!(
		planted_file, current_text,
		"control setup: the plant must diverge from the untouched file"
	);
	let obs = checkers::P1Observed {
		outcome:    Ok(format!(
			"[{P1_PATH}#1234]\n8:pl1\n\nWarnings:\n{RECOVERY_LINE_REMAP_WARNING}"
		)),
		file_after: planted_file,
	};
	assert_panics_with("C1", "P1-S5", || check_p1(&sc, &obs));
	// Sanity: the real engine rejects the same scenario and the checker passes.
	let (real_sc, real_obs) = drive_p1(n, a, b, &payload, &intervention, false).await;
	check_p1(&real_sc, &real_obs);
}

// --- C2 (P2-S1): a disabled seen guard on a shifted range -------------------

/// The plant: the authored span's tail is the only line seen under the live
/// tag, so the unseen head must reject — but the observation says the edit
/// was applied at the authored numbers anyway.
#[tokio::test]
async fn c2_seen_guard_bypass_on_a_shifted_range_is_caught() {
	let (n, k, a, b) = (12u32, 1u32, 6u32, 8u32);
	let mut seen = BTreeSet::new();
	seen.insert(1);
	seen.insert(b);
	let sc = p2_scenario_only(n, k, a, b, &seen, true);
	let unseen: Vec<u32> = (a..=b).filter(|line| !seen.contains(line)).collect();
	assert!(!unseen.is_empty(), "control setup: the scenario must have unseen anchors");
	let planted_file = splice(&sc.current_lines, a, b, &sc.body);
	assert_ne!(
		planted_file,
		sc.current_lines.join("\n"),
		"control setup: the plant must diverge from the untouched file"
	);
	let obs =
		P2Observed { outcome: Ok(format!("[{P2_PATH}#1234]\n6:x\n")), file_after: planted_file };
	assert_panics_with("C2", "P2-S1", || check_p2(&sc, &obs));
	// Sanity: the real engine rejects the same scenario and the checker passes.
	let (real_sc, real_obs) = drive_p2(n, k, a, b, &seen, true).await;
	check_p2(&real_sc, &real_obs);
}

// --- C3 (P3-S3): an echo kept where it must be dropped -----------------------

/// The plant: a leading boundary echo whose remainder covers the range must
/// be dropped with the exact warning — but the observation says the echo was
/// kept and the literal body applied (the range grows by one row).
#[test]
fn c3_echo_kept_where_it_must_be_dropped_is_caught() {
	let (n, a, b) = (10u32, 4u32, 6u32); // range length 3
	let lines: Vec<String> = (1..=n).map(file_line).collect();
	let mut body = vec![lines[(a - 2) as usize].clone()]; // leading echo
	body.extend((1..=3).map(|i| format!("n{i}"))); // remainder covers the range
	let sc = P3Scenario {
		lines: lines.clone(),
		a,
		b,
		body: body.clone(),
		branch: P3Branch::Drop { lead: 1, trail: 0, no_op: false },
	};
	let obs = P3Observed { outcome: Ok((splice(&lines, a, b, &body), vec![])) };
	assert_panics_with("C3", "P3-S3", || check_p3(&sc, &obs));
	// Sanity: the real applier drops the echo and the checker passes.
	let real_obs = drive_p3_sync(&sc);
	check_p3(&sc, &real_obs);
}

// --- C4 (P4-S1): a silent no-op write (the pre-fix #3 regression) -----------

/// The plant: the no-op echo body (echo + the range's own rows) must surface
/// as the no-change diagnostic with the file untouched — but the observation
/// says all three attempts "succeeded" and the literal copy was written.
#[tokio::test]
async fn c4_silent_no_op_write_is_caught() {
	let (n, a, b) = (10u32, 4u32, 6u32);
	let lines: Vec<String> = (1..=n).map(file_line).collect();
	let mut body = vec![lines[(a - 2) as usize].clone()]; // leading echo
	body.extend_from_slice(&lines[(a - 1) as usize..b as usize]); // no-op remainder
	let before = lines.join("\n");
	let planted_file = splice(&lines, a, b, &body); // the literal copy, written
	assert_ne!(
		planted_file, before,
		"control setup: the plant must diverge from the untouched file"
	);
	let ok: Result<String, String> = Ok("preview".to_string());
	let obs = P4Observed {
		outcomes:    [ok.clone(), ok.clone(), ok.clone()],
		file_before: before,
		file_after:  planted_file,
	};
	assert_panics_with("C4", "P4-S1", || check_p4(P4_PATH, &obs));
	// Sanity: the real engine surfaces the diagnostic twice and escalates.
	let real_obs = drive_p4(n, a, b, &body).await;
	check_p4(P4_PATH, &real_obs);
}
