//! CLET-92 — hegel stage-2 properties for the patcher/repair shapes that
//! stage 1's pure seam (Patch::parse + apply_edits, path: None, unique lines)
//! bypassed. Stage 1 pinned the hashline applier/parser core (H1-H4); this
//! file drives real files, real minted tags, and real external-writer
//! interference through the same session machinery the fleet's runner uses
//! (the tests/common Workspace harness -> Session::apply -> stage_patch).
//!
//! The three shapes are named after the fix cluster (upstream main); the
//! working line (rebase-10519) handles them with its own mechanisms, and the
//! oracles in ./hegel_patcher_checkers.rs pin THOSE documented contracts:
//!   P1 stale tag over moved anchors      (fix 0b5a8d4b39 shape)
//!   P2 shifted range under the live tag  (fix 5eda515b7b shape)
//!   P3 boundary echo drop contract       (fix 3817b44aaf trigger)
//!   P4 no-op echo surfaces + escalates   (fix 3817b44aaf problem, stage half)
//!
//! Engine: hegeltest pinned at 0.51.0 (test-only dev-dependency, hard pin —
//! same workspace table and policy check as stage 1).
//!
//! Run: cargo test -p pi-edit --test hegel_patcher_properties

mod common;

#[path = "hegel_patcher_checkers.rs"]
mod checkers;

use std::collections::BTreeSet;

use checkers::{
	P1Intervention, P3Branch, P3Observed, P3Scenario, P3Side, P4_PATH, check_p1, check_p2, check_p3,
	check_p4, file_line,
};
use hegel::{TestCase, generators as gs};
use pi_edit::{
	EditMode,
	modes::hashline::{
		apply::{ApplyOptions, EmptyPaste, apply_edits},
		types::{Anchor, Cursor, Edit},
	},
};
use serde_json::json;

// ---------------------------------------------------------------------------
// Drive helpers (real engine; the controls carry identical copies)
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

/// The documented PUT lowering: replacement inserts before a + deletes a..=b.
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
	// The echo body (restating the row above the authored span, then the
	// span's current rows) is used only when the range has unseen anchors: on
	// the reject side the body is contractually irrelevant, and on the apply
	// side it would be a no-op echo that the live path legitimately drops.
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
	ws.write(checkers::P1_PATH, &original.join("\n"));
	if unknown_tag {
		sc.tag = "FFFF".to_string();
	} else {
		sc.tag = ws.snapshot(checkers::P1_PATH, &original.join("\n"), None);
	}
	ws.write(checkers::P1_PATH, &sc.current_lines.join("\n"));
	let input = put_input(&sc.path, &sc.tag, sc.a, sc.b, &sc.payload);
	let writer = common::DiskWriter::default();
	let outcome = ws.apply_json(&json!({ "input": input }), &writer).await;
	let obs = checkers::P1Observed {
		outcome:    outcome.map(|o| o.text).map_err(|e| e.to_string()),
		file_after: ws.read(checkers::P1_PATH).unwrap_or_default(),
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
	ws.write(checkers::P2_PATH, &original.join("\n"));
	ws.snapshot(checkers::P2_PATH, &original.join("\n"), Some(&seen1));
	ws.write(checkers::P2_PATH, &sc.current_lines.join("\n"));
	let seen_vec: Vec<u32> = sc.seen.iter().copied().collect();
	sc.tag = ws.snapshot(checkers::P2_PATH, &sc.current_lines.join("\n"), Some(&seen_vec));
	let input = put_input(&sc.path, &sc.tag, sc.a, sc.b, &sc.body);
	let writer = common::DiskWriter::default();
	let outcome = ws.apply_json(&json!({ "input": input }), &writer).await;
	let obs = checkers::P2Observed {
		outcome:    outcome.map(|o| o.text).map_err(|e| e.to_string()),
		file_after: ws.read(checkers::P2_PATH).unwrap_or_default(),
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

async fn drive_p4(n: u32, a: u32, b: u32, body: &[String]) -> checkers::P4Observed {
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
	checkers::P4Observed {
		outcomes,
		file_before: before,
		file_after: ws.read(P4_PATH).unwrap_or_default(),
	}
}

// ---------------------------------------------------------------------------
// Properties
// ---------------------------------------------------------------------------

/// P1 — a stale tag over moved anchors rebases onto the relocated range or
/// refuses with the file untouched (150 cases). Domain: 8..=20 unique inert
/// lines; a PUT A.=B under the tag minted before an external writer changed
/// the file — an insert above the range (uniform shift), an insert below
/// (offset zero), an insert interleaving the anchors (non-uniform, refuse),
/// a delete above/below/an anchored line, a rewrite of an anchored line, or
/// a tag this session never issued. The recover/reject decision is by
/// construction of the drawn intervention; the checker then pins the
/// relocated bytes, the verbatim recovery warning, the new-tag preview, and
/// the exact rejection families. (Recoverable windows stay one line clear of
/// the file's end: pi-diff's line tokens carry the trailing newline except
/// on the last line, so a tail-crossing change re-aligns the end and
/// recovery conservatively refuses — still no unsafe apply.)
#[tokio::test]
#[hegel::test(
	hegel::Settings::new().test_cases(150).database(hegel::Database::Disabled)
)]
async fn p1_stale_tag_moved_anchors_rebase_or_refuse(tc: TestCase) {
	let n: u32 = tc.draw(gs::integers::<u32>().min_value(8).max_value(20));
	let len: u32 = tc.draw(gs::integers::<u32>().min_value(1).max_value(3));
	let a: u32 = tc.draw(gs::integers::<u32>().min_value(2).max_value(n - len));
	let b = a + len - 1;
	let pk: u32 = tc.draw(gs::integers::<u32>().min_value(1).max_value(3));
	let payload: Vec<String> = (1..=pk).map(|i| format!("pl{i}")).collect();
	let mut kind: u32 = tc.draw(gs::integers::<u32>().max_value(7)) as u32;
	if kind == 2 && len == 1 {
		kind = 6; // an interleave needs a two-line-or-wider range; rewrite instead
	}
	if kind == 1 && b + 1 > n - 1 {
		kind = 0; // no below-window; insert above instead
	}
	if kind == 4 && b + 1 > n - 1 {
		kind = 3; // no below-window; delete above instead
	}
	let intervention = match kind {
		0 => {
			let count: u32 = tc.draw(gs::integers::<u32>().min_value(1).max_value(3));
			let after_line: u32 = tc.draw(gs::integers::<u32>().min_value(0).max_value(a - 2));
			P1Intervention::Insert { after_line, count }
		},
		1 => {
			let count: u32 = tc.draw(gs::integers::<u32>().min_value(1).max_value(3));
			let after_line: u32 = tc.draw(gs::integers::<u32>().min_value(b + 1).max_value(n - 1));
			P1Intervention::Insert { after_line, count }
		},
		2 => {
			let count: u32 = tc.draw(gs::integers::<u32>().min_value(1).max_value(2));
			let after_line: u32 = tc.draw(gs::integers::<u32>().min_value(a).max_value(b - 1));
			P1Intervention::Insert { after_line, count }
		},
		3 => {
			let line: u32 = tc.draw(gs::integers::<u32>().min_value(1).max_value(a - 1));
			P1Intervention::Delete { line }
		},
		4 => {
			let line: u32 = tc.draw(gs::integers::<u32>().min_value(b + 1).max_value(n - 1));
			P1Intervention::Delete { line }
		},
		5 => {
			let line: u32 = tc.draw(gs::integers::<u32>().min_value(a).max_value(b));
			P1Intervention::Delete { line }
		},
		6 => {
			let line: u32 = tc.draw(gs::integers::<u32>().min_value(a).max_value(b));
			P1Intervention::Rewrite { line }
		},
		_ => P1Intervention::None,
	};
	let unknown = kind == 7;
	tc.note(&format!("n={n} a={a} b={b} kind={kind} unknown={unknown}"));
	let (sc, obs) = drive_p1(n, a, b, &payload, &intervention, unknown).await;
	check_p1(&sc, &obs);
}

/// P2 — a shifted range under the live tag hits the seen guard (150 cases).
/// Domain: 8..=20 unique lines; k=1..=2 lines inserted at the top after the
/// first read; a second read (live tag) with a drawn seen set — the fix's
/// exact shape (only the authored span's last line seen), all seen, or none
/// of the span seen; the body is an echo of the row above the authored span
/// or a faithful edit of the span. Unseen anchors must reject with the
/// byte-exact reveal of their CURRENT contents, file untouched, whatever the
/// body says (there is no body-evidence rescue on this line); fully-seen
/// ranges apply as written.
#[tokio::test]
#[hegel::test(
	hegel::Settings::new().test_cases(150).database(hegel::Database::Disabled)
)]
async fn p2_shifted_range_under_the_live_tag_hits_the_seen_guard(tc: TestCase) {
	let n: u32 = tc.draw(gs::integers::<u32>().min_value(8).max_value(20));
	let k: u32 = tc.draw(gs::integers::<u32>().min_value(1).max_value(2));
	let len: u32 = tc.draw(gs::integers::<u32>().min_value(1).max_value(3));
	let a: u32 = tc.draw(gs::integers::<u32>().min_value(k + 2).max_value(n - len));
	let b = a + len - 1;
	let sv: u8 = tc.draw(gs::integers::<u8>().max_value(3));
	let mut seen: BTreeSet<u32> = BTreeSet::new();
	seen.insert(1); // an inserted line, always seen in the second read
	match sv {
		0 => {
			seen.insert(b); // the fix's shape: the authored span's last line seen
		},
		1 => {
			for line in a..=b {
				seen.insert(line);
			}
		},
		_ => {}, // none of the authored span seen
	}
	let echo_body: bool = tc.draw(gs::integers::<u8>().max_value(1)) == 0;
	tc.note(&format!("n={n} k={k} a={a} b={b} seen={:?} echo={echo_body}", seen));
	let (sc, obs) = drive_p2(n, k, a, b, &seen, echo_body).await;
	check_p2(&sc, &obs);
}

/// P3 — the boundary echo contract on non-unique (duplicate-boundary) line
/// domains (200 cases) — the trigger stage 1's unique domains excluded.
/// Domain: 6..=16 unique inert lines; a PUT A.=B with a multi-line range on
/// a plain-text path; the body is drawn across the documented branches: no
/// echo (literal), a leading/trailing/both boundary echo whose remainder
/// covers the range (dropped with the exact warning — including the no-op
/// half where the remainder is the range's own rows), a double echo that
/// does not exactly fill (literal), and a too-short echo (rejected with the
/// exact message).
#[hegel::test(
	hegel::Settings::new().test_cases(200).database(hegel::Database::Disabled)
)]
fn p3_boundary_echo_contract_on_duplicate_domains(tc: TestCase) {
	let n: u32 = tc.draw(gs::integers::<u32>().min_value(6).max_value(16));
	let len: u32 = tc.draw(gs::integers::<u32>().min_value(2).max_value(4));
	let a: u32 = tc.draw(gs::integers::<u32>().min_value(2).max_value(n - len));
	let b = a + len - 1;
	let lines: Vec<String> = (1..=n).map(file_line).collect();
	let above = lines[(a - 2) as usize].clone();
	let below = lines[b as usize].clone();
	let range_rows: Vec<String> = lines[(a - 1) as usize..b as usize].to_vec();
	let branch_no: u8 = tc.draw(gs::integers::<u8>().max_value(6));
	let no_op: bool = tc.draw(gs::integers::<u8>().max_value(1)) == 1;
	let (body, branch) = match branch_no {
		0 => {
			let extra: u32 = tc.draw(gs::integers::<u32>().min_value(0).max_value(2));
			let body: Vec<String> = (1..=len + extra).map(|i| format!("n{i}")).collect();
			(body, P3Branch::Literal)
		},
		1 => {
			let rest: Vec<String> = if no_op {
				range_rows.clone()
			} else {
				(1..=len).map(|i| format!("n{i}")).collect()
			};
			let mut body = vec![above.clone()];
			body.extend(rest);
			(body, P3Branch::Drop { lead: 1, trail: 0, no_op })
		},
		2 => {
			let rest: Vec<String> = if no_op {
				range_rows.clone()
			} else {
				(1..=len).map(|i| format!("n{i}")).collect()
			};
			let mut body = rest;
			body.push(below.clone());
			(body, P3Branch::Drop { lead: 0, trail: 1, no_op })
		},
		3 => {
			let rest: Vec<String> = if no_op {
				range_rows.clone()
			} else {
				(1..=len).map(|i| format!("n{i}")).collect()
			};
			let mut body = vec![above.clone()];
			body.extend(rest);
			body.push(below.clone());
			(body, P3Branch::Drop { lead: 1, trail: 1, no_op })
		},
		4 => {
			let mut body = vec![above.clone()];
			body.extend((1..=len + 1).map(|i| format!("n{i}")));
			body.push(below.clone());
			(body, P3Branch::Literal)
		},
		5 => {
			let mut body = vec![above.clone()];
			body.extend((1..len).map(|i| format!("n{i}")));
			(body, P3Branch::Reject { side: P3Side::Leading })
		},
		_ => {
			let mut body: Vec<String> = (1..len).map(|i| format!("n{i}")).collect();
			body.push(below.clone());
			(body, P3Branch::Reject { side: P3Side::Trailing })
		},
	};
	tc.note(&format!("n={n} a={a} b={b} branch={branch_no} no_op={no_op}"));
	let sc = P3Scenario { lines, a, b, body, branch };
	let obs = drive_p3_sync(&sc);
	check_p3(&sc, &obs);
}

/// P4 — a no-op boundary echo surfaces as no-change and escalates (100
/// cases). Domain: 6..=16 unique inert lines; a PUT A.=B whose body is a
/// boundary echo (leading/trailing/both) plus the range's own current rows
/// — the fix-#3 trigger shape, where the echo drop leaves the file exactly
/// as it was. The same raw input is staged three times: the file must never
/// be written, attempts 1-2 must return the no-change diagnostic verbatim,
/// and the third must escalate to the documented hard error.
#[tokio::test]
#[hegel::test(
	hegel::Settings::new().test_cases(100).database(hegel::Database::Disabled)
)]
async fn p4_no_op_boundary_echo_surfaces_and_escalates(tc: TestCase) {
	let n: u32 = tc.draw(gs::integers::<u32>().min_value(6).max_value(16));
	let len: u32 = tc.draw(gs::integers::<u32>().min_value(2).max_value(4));
	let a: u32 = tc.draw(gs::integers::<u32>().min_value(2).max_value(n - len));
	let b = a + len - 1;
	let lines: Vec<String> = (1..=n).map(file_line).collect();
	let side: u8 = tc.draw(gs::integers::<u8>().max_value(2));
	let mut body: Vec<String> = lines[(a - 1) as usize..b as usize].to_vec();
	match side {
		0 => body.insert(0, lines[(a - 2) as usize].clone()),
		1 => body.push(lines[b as usize].clone()),
		_ => {
			body.insert(0, lines[(a - 2) as usize].clone());
			body.push(lines[b as usize].clone());
		},
	}
	tc.note(&format!("n={n} a={a} b={b} side={side}"));
	let obs = drive_p4(n, a, b, &body).await;
	check_p4(P4_PATH, &obs);
}
