//! CLET-81 — NEGATIVE CONTROLS for the pi-edit property lane: proof that
//! each property is NOT VACUOUS.
//!
//! Each control plants a known-bad artifact into the SAME checker the
//! property uses (./`hegel_checkers.rs`) and asserts the checker panics on
//! exactly its own check — deterministically, with no reliance on a random
//! draw. The plants go through the public API only: a tampered edit list fed
//! to the real applier, or a tampered expectation fed to the checker.
//!
//! Run: cargo test -p pi-edit --test `hegel_controls`

#[path = "hegel_checkers.rs"]
mod checkers;

use std::panic::{AssertUnwindSafe, catch_unwind};

use checkers::{
	HunkSpec, Op, OpKind, apply_public, assemble_section, check_bounds, check_multi_anchor,
	check_parse_lowering, check_revert_identity, parse_strict, simultaneous_oracle,
};
use pi_edit::modes::hashline::types::{Anchor, Cursor, Edit};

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

/// A real parse + real applier with a planted edit-level defect.
#[allow(clippy::ptr_arg, reason = "plants remove an edit; a Vec is required")]
fn planted_apply(plant: fn(&mut Vec<Edit>)) -> impl Fn(&str, &str) -> Result<String, String> {
	move |text, patch| {
		let actual = parse_strict(patch);
		if actual.parse_error.is_some() || actual.path.is_empty() {
			return Err("planted applier: parse failed".into());
		}
		let mut edits = actual.edits;
		plant(&mut edits);
		apply_public(text, &edits)
	}
}

// --- C1 (H1-S2): a gap insert that lands one line late ----------------------

/// The plant: every plain (non-replacement) insert-before is rewritten to
/// insert-AFTER its anchor — the classic off-by-one that a stale or shifted
/// anchor produces. The forward CUT (no inserts) is untouched, so S1 passes;
/// the inverse re-insertion is shifted, so S2 must fire.
#[test]
fn c1_gap_insert_off_by_one_breaks_the_revert_identity() {
	#[allow(clippy::ptr_arg, reason = "the plant mutates the edit list in place")]
	fn plant(edits: &mut Vec<Edit>) {
		for edit in edits.iter_mut() {
			if let Edit::Insert { cursor, replacement: false, .. } = edit
				&& let Cursor::BeforeAnchor(anchor) = cursor
			{
				*cursor = Cursor::AfterAnchor(*anchor);
			}
		}
	}
	let lines: Vec<String> = (1..=5).map(|i| format!("f{i}")).collect();
	let apply = planted_apply(plant);
	assert_panics_with("C1", "not the identity", || {
		check_revert_identity(&lines, 2, 3, &[], &apply);
	});
	// Sanity: the un-planted pipeline holds identity on the same case.
	let real = checkers::real_apply;
	check_revert_identity(&lines, 2, 3, &[], &real);
}

// --- C2 (H1-S1): a replacement whose last payload line is swallowed ---------

#[test]
fn c2_swallowed_replacement_line_breaks_the_forward_oracle() {
	#[allow(clippy::ptr_arg, reason = "the plant mutates the edit list in place")]
	fn plant(edits: &mut Vec<Edit>) {
		if let Some(pos) = edits
			.iter()
			.rposition(|e| matches!(e, Edit::Insert { replacement: true, .. }))
		{
			edits.remove(pos);
		}
	}
	let lines: Vec<String> = (1..=3).map(|i| format!("f{i}")).collect();
	let payload = vec!["p1a".to_string(), "p2b".to_string()];
	let apply = planted_apply(plant);
	assert_panics_with("C2", "forward apply diverges", || {
		check_revert_identity(&lines, 1, 2, &payload, &apply);
	});
	// Sanity: the un-planted pipeline holds on the same case.
	let real = checkers::real_apply;
	check_revert_identity(&lines, 1, 2, &payload, &real);
}

// --- C3 (H2-S1): a bounds validator that accepts a past-the-end anchor ------

#[test]
fn c3_lenient_bounds_validator_is_caught() {
	let text = "l1\nl2";
	// The real applier rejects delete@3 with the documented message:
	let real_edit = Edit::Delete {
		anchor:        Anchor { line: 3 },
		line_num:      1,
		index:         0,
		old_assertion: None,
	};
	check_bounds(OpKind::Delete, text, 3, "", Err(apply_public(text, &[real_edit]).unwrap_err()));
	// The plant: an out-of-range anchor silently accepted (text unchanged).
	assert_panics_with("C3", "must be rejected", || {
		check_bounds(OpKind::Delete, text, 3, "", Ok(text.to_string()));
	});
}

// --- C4 (H3-S4): a lowering that places replacement inserts after the anchor -

#[test]
fn c4_wrong_cursored_lowering_is_caught() {
	let hunks =
		[HunkSpec::Replace { a: 2, b: 3, payload: vec!["r1".into(), "r2".into()] }];
	let (section, mut expected, hunk_lines) = assemble_section(&hunks);
	// The plant: replacement inserts rewritten from before-anchor to after-anchor.
	for edit in &mut expected {
		if let Edit::Insert { cursor, replacement: true, .. } = edit
			&& let Cursor::BeforeAnchor(anchor) = cursor
		{
			*cursor = Cursor::AfterAnchor(*anchor);
		}
	}
	let actual = parse_strict(&section);
	assert_panics_with("C4", "diverge from the documented strict grammar contract", || {
		check_parse_lowering(&actual, &hunks, &hunk_lines, &expected);
	});
	// Sanity: the real parse matches the un-planted expectation.
	let (_, clean, _) = assemble_section(&hunks);
	check_parse_lowering(&actual, &hunks, &hunk_lines, &clean);
}

// --- C5 (H4-S2): forward-order bucket processing (the planted regression) ---

/// The plant: anchors processed in ASCENDING order over a shifting line
/// vector — the regression the reverse-order bucketing prevents. With a
/// delete at line 2 and an insert before line 4, the insert lands after the
/// shift instead of at the original gap.
#[test]
fn c5_forward_order_processing_breaks_the_original_numbering() {
	let lines: Vec<String> = (1..=5).map(|i| format!("l{i}")).collect();
	let ops = [Op::Delete { at: 2 }, Op::InsertBefore { at: 4, text: "p".into() }];
	// Planted forward-order result: delete@2 first, then insert at the
	// (already shifted) index of anchor 4.
	let mut v = lines.clone();
	v.remove(1);
	v.insert(3, "p".to_string());
	let planted = v.join("\n");
	// The plant really is different from the documented semantics here.
	assert_ne!(planted, simultaneous_oracle(&lines, &ops), "control setup: the plant must diverge");
	assert_panics_with("C5", "diverges from the simultaneous original-numbering semantics", || {
		check_multi_anchor(&planted, &[], &lines, &ops);
	});
	// Sanity: the real applier matches the oracle on the same case.
	let edits = checkers::ops_to_edits(&ops);
	let result = apply_public(&lines.join("\n"), &edits).expect("real apply must succeed");
	check_multi_anchor(&result, &[], &lines, &ops);
}
