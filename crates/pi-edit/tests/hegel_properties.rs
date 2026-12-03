//! CLET-81 — hegel property lane for pi-edit's hashline core (the
//! moved-anchors / stale-tag / hashline-rewrite machinery the fleet's runner
//! applies file edits through — see the fix cluster in the fork history:
//! "show moved anchors in stale-tag hashline rejections", "checked shifted
//! anchors against the full replacement", "keep a hashline boundary repeat
//! when dropping it is a no-op").
//!
//! Engine: hegeltest pinned at 0.51.0 (test-only dev-dependency, hard pin —
//! see the workspace Cargo.toml note; published 2026-10-29, clears the
//! one-month floor). 0.51.0 API ground truth (read from the installed
//! crate, not the docs site):
//!   #[`hegel::test(hegel::Settings::new().test_cases(N)`.
//! `database(hegel::Database::Disabled)`)]   tc.draw(gen) / tc.assume(cond) /
//! tc.note(msg)   `gs::text()/integers()/one_of()/just()/samples()`
//!
//! The property STATEMENTS are the edit-core invariants (CLET-81): edit-then-
//! revert is the identity; out-of-range anchors reject with the exact
//! model-facing message; strict grammar input lowers to the documented edit
//! list; multi-anchor application honors the original numbering. Each
//! assertion lives in ./`hegel_checkers.rs` so the negative controls in
//! ./`hegel_controls.rs` drive the SAME checker with a planted defect — the
//! proof the property is not vacuous.
//!
//! Run: cargo test -p pi-edit --test `hegel_properties`
//! (The crate's pre-existing tests run as usual: cargo test -p pi-edit.)

#[path = "hegel_checkers.rs"]
mod checkers;

use checkers::{
	HunkSpec, Op, OpKind, assemble_section, check_bounds, check_multi_anchor, check_parse_lowering,
	check_revert_identity, ops_to_edits, parse_strict, real_apply,
};
use hegel::{TestCase, generators as gs};
use pi_edit::modes::hashline::{
	apply::{ApplyOptions, EmptyPaste, apply_edits},
	types::{Anchor, Cursor, Edit},
};

/// Unique, unindented, repair-inert line content.
fn file_line(i: u32) -> String {
	format!("f{i}{}", if i.is_multiple_of(2) { 'a' } else { 'b' })
}

fn payload_line(tag: &str, i: u32) -> String {
	format!("{tag}{i}{}", if i.is_multiple_of(2) { 'a' } else { 'b' })
}

/// H1 — edit-then-revert = identity (150 cases, the lane's flagship).
/// Domain: 1..=25 unique lines; a replacement range A.=B (A<=B); payload
/// 0..=6 unique lines (0 = the strict CUT form). The forward patch is the
/// agent's edit; the strict inverse patch must restore the original bytes.
#[hegel::test(
	hegel::Settings::new().test_cases(150).database(hegel::Database::Disabled)
)]
fn h1_edit_then_revert_is_the_identity(tc: TestCase) {
	let n: u32 = tc.draw(gs::integers::<u32>().min_value(1).max_value(25));
	let a: u32 = tc.draw(gs::integers::<u32>().min_value(1).max_value(n));
	let b: u32 = a + tc.draw(gs::integers::<u32>().min_value(0).max_value(n - a));
	let k: u32 = tc.draw(gs::integers::<u32>().min_value(0).max_value(6));
	let lines: Vec<String> = (1..=n).map(file_line).collect();
	let payload: Vec<String> = (0..k).map(|i| payload_line("p", i + 1)).collect();
	tc.note(&format!("n={n} a={a} b={b} k={k}"));
	let apply = real_apply;
	check_revert_identity(&lines, a, b, &payload, &apply);
}

/// H2 — out-of-range anchor rejection (150 cases). Domain: 0..=12 lines
/// (0 = the empty file), one edit of each kind, anchor drawn mostly
/// in-range and sometimes 0 or past the end.
#[hegel::test(
	hegel::Settings::new().test_cases(150).database(hegel::Database::Disabled)
)]
fn h2_out_of_range_anchors_reject_with_the_documented_message(tc: TestCase) {
	let n: u32 = tc.draw(gs::integers::<u32>().min_value(0).max_value(12));
	let kind = match tc.draw(gs::integers::<u8>().max_value(2)) {
		0 => OpKind::Delete,
		1 => OpKind::InsertBefore,
		_ => OpKind::InsertAfter,
	};
	// ~1 in 10 cases carries the trailing newline (a phantom last line the
	// line model documents: deletes skip it, bounds count it).
	let trailing_nl: bool = tc.draw(gs::integers::<u8>().max_value(9)) == 0 && n > 0;
	let text: String =
		(1..=n).map(file_line).collect::<Vec<_>>().join("\n") + if trailing_nl { "\n" } else { "" };
	let payload = "x01";
	let addr_count = if text.is_empty() {
		1
	} else {
		n + trailing_nl as u32
	};
	let in_range_draw: bool = tc.draw(gs::integers::<u8>().max_value(99)) < 40;
	let anchor: u32 = if in_range_draw {
		// In-range: 1..=addr_count (the empty file has one addressable line).
		tc.draw(gs::integers::<u32>().min_value(1).max_value(addr_count))
	} else {
		// Out-of-range: 0 or comfortably past the end.
		tc.draw(gs::one_of([
			gs::just(0u32),
			gs::just(addr_count + 1),
			gs::just(addr_count + 2),
			gs::just(addr_count + 4),
		]))
	};
	let edit = match kind {
		OpKind::Delete => Edit::Delete {
			anchor:        Anchor { line: anchor },
			line_num:      1,
			index:         0,
			old_assertion: None,
		},
		OpKind::InsertBefore => Edit::Insert {
			cursor:      Cursor::BeforeAnchor(Anchor { line: anchor }),
			text:        payload.into(),
			line_num:    1,
			index:       0,
			replacement: false,
			block_start: None,
		},
		OpKind::InsertAfter => Edit::Insert {
			cursor:      Cursor::AfterAnchor(Anchor { line: anchor }),
			text:        payload.into(),
			line_num:    1,
			index:       0,
			replacement: false,
			block_start: None,
		},
	};
	tc.note(&format!("n={n} kind={kind:?} anchor={anchor}"));
	let outcome = checkers::apply_public(&text, &[edit]);
	check_bounds(kind, &text, anchor, payload, outcome);
}

/// H3 — strict grammar lowering (200 cases). Domain: 1..=3 strict hunks of
/// each documented form. The parse must lower them to exactly the documented
/// edit list (order, cursors, anchors, payloads, indices) with no leniency
/// warnings — a divergence here means an agent's patch silently edits the
/// wrong lines.
#[hegel::test(
	hegel::Settings::new().test_cases(200).database(hegel::Database::Disabled)
)]
fn h3_strict_grammar_lowers_to_the_documented_edit_list(tc: TestCase) {
	let count: usize = tc.draw(gs::integers::<u32>().min_value(1).max_value(3)) as usize;
	let mut hunks: Vec<HunkSpec> = Vec::new();
	for h in 0..count {
		let kind: u8 = tc.draw(gs::integers::<u8>().max_value(4));
		let row = |r: u32| payload_line(&format!("h{h}r"), r);
		let rows = |k: u32| -> Vec<String> { (1..=k).map(row).collect() };
		hunks.push(match kind {
			0 => {
				let a: u32 = tc.draw(gs::integers::<u32>().min_value(1).max_value(10));
				let b: u32 = a + tc.draw(gs::integers::<u32>().min_value(0).max_value(3));
				HunkSpec::Replace {
					a,
					b,
					payload: rows(tc.draw(gs::integers::<u32>().min_value(1).max_value(4))),
				}
			},
			1 => HunkSpec::InsertBefore {
				at:      tc.draw(gs::integers::<u32>().min_value(1).max_value(12)),
				payload: rows(tc.draw(gs::integers::<u32>().min_value(1).max_value(4))),
			},
			2 => HunkSpec::InsertAfter {
				at:      tc.draw(gs::integers::<u32>().min_value(1).max_value(12)),
				payload: rows(tc.draw(gs::integers::<u32>().min_value(1).max_value(4))),
			},
			3 => HunkSpec::InsertEof {
				payload: rows(tc.draw(gs::integers::<u32>().min_value(1).max_value(4))),
			},
			_ => {
				let a: u32 = tc.draw(gs::integers::<u32>().min_value(1).max_value(10));
				let b: u32 = a + tc.draw(gs::integers::<u32>().min_value(0).max_value(3));
				HunkSpec::Cut { a, b }
			},
		});
	}
	let (section, expected, hunk_lines) = assemble_section(&hunks);
	tc.note(&format!("section={section:?}"));
	check_parse_lowering(&parse_strict(&section), &hunks, &hunk_lines, &expected);
}

/// H4 — multi-anchor application honors the original numbering (150 cases).
/// Domain: 3..=12 unique lines, 2..=5 edits at DISTINCT anchors, each a
/// delete or an insert (before/after) with unique payload. The result must
/// equal the simultaneous original-numbering semantics — the regression the
/// reverse-order bucketing exists to prevent.
#[hegel::test(
	hegel::Settings::new().test_cases(150).database(hegel::Database::Disabled)
)]
fn h4_multi_anchor_apply_honors_the_original_numbering(tc: TestCase) {
	let n: u32 = tc.draw(gs::integers::<u32>().min_value(3).max_value(12));
	let anchors: Vec<u32> = tc.draw(
		gs::samples((1..=n).collect::<Vec<u32>>())
			.min_size(2)
			.max_size(5),
	);
	let mut ops: Vec<Op> = Vec::new();
	for at in anchors {
		let kind: u8 = tc.draw(gs::integers::<u8>().max_value(2));
		ops.push(match kind {
			0 => Op::Delete { at },
			1 => Op::InsertBefore { at, text: payload_line(&format!("b{at}"), 1) },
			_ => Op::InsertAfter { at, text: payload_line(&format!("a{at}"), 1) },
		});
	}
	let lines: Vec<String> = (1..=n).map(file_line).collect();
	let text = lines.join("\n");
	tc.note(&format!("n={n} ops={ops:?}"));
	let edits = ops_to_edits(&ops);
	let options = ApplyOptions {
		clipboard:      None,
		path:           None,
		on_empty_paste: EmptyPaste::Throw,
	};
	let result = apply_edits(&text, &edits, options)
		.unwrap_or_else(|e| panic!("H4: apply must succeed on in-range distinct anchors: {e}"));
	check_multi_anchor(&result.text, &result.warnings, &lines, &ops);
}
