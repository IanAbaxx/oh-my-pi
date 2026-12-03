//! CLET-81 — NEGATIVE CONTROLS for the pi-diff property lane: proof that
//! each property is NOT VACUOUS.
//!
//! A property that cannot fail on the defect it targets passes vacuously the
//! day its generator drifts. Each control below plants a known-bad artifact
//! DIRECTLY into the same checker the property uses (./`hegel_checkers.rs`) and
//! asserts the checker panics on exactly its own check — deterministically,
//! with no reliance on a random draw reaching the bad case.
//!
//! Run: cargo test -p pi-diff --test `hegel_controls`

#[path = "hegel_checkers.rs"]
mod checkers;

use std::panic::{AssertUnwindSafe, catch_unwind};

use checkers::{
	check_hunks_reconstruct, check_line_changes_reconstruct, check_runs_conserve,
	check_word_changes_reconstruct,
};
use pi_diff::{
	Change, Run, diff_words_u16, line_changes_str, line_runs_str, structured_patch_hunks_u16,
};

fn u16s(text: &str) -> Vec<u16> {
	text.encode_utf16().collect()
}

/// Assert the checker panics and the panic message names exactly the check
/// the planted defect targets.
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

/// C1 (D1) — a diff engine that treats a line and its trailing-newline-less
/// twin as equal (the missing-newline hole) produces changes that no longer
/// recombine the old text.
#[test]
fn c1_line_changes_that_lose_a_trailing_newline_are_caught() {
	let old = "a\nb\n";
	let new = "a\nb";
	let defective: Vec<Change<String>> = vec![
		Change { value: "a\n".into(), count: 1, added: false, removed: false },
		// "b" taken from the new side as COMMON although the old side has "b\n":
		Change { value: "b".into(), count: 1, added: false, removed: false },
	];
	assert_panics_with("C1", "do not reconstruct the old text", || {
		check_line_changes_reconstruct(old, new, &defective);
	});
	// Sanity: the real engine is caught by nothing on this pair.
	let real = line_changes_str(old, new);
	check_line_changes_reconstruct(old, new, &real);
}

/// C2 (D2) — a run builder that emits an empty run (count 0) breaks the
/// shape half of the conservation check before the totals are even reached.
#[test]
fn c2_zero_count_run_is_caught() {
	let old = "a\nb\n";
	let new = "a\nc\n";
	let defective = vec![
		Run { count: 0, added: false, removed: false },
		Run { count: 1, added: false, removed: false },
		Run { count: 1, added: false, removed: true },
		Run { count: 1, added: true, removed: false },
	];
	assert_panics_with("C2", "empty run", || check_runs_conserve(old, new, &defective));

	// And a both-flags run (added && removed) is caught by its own check.
	let defective = vec![Run { count: 1, added: true, removed: true }, Run {
		count:   2,
		added:   false,
		removed: false,
	}];
	assert_panics_with("C2b", "cannot be both added and removed", || {
		check_runs_conserve("a\nb", "a\nb", &defective);
	});
	// Sanity: the real engine passes on the same pair.
	check_runs_conserve(old, new, &line_runs_str(old, new));
}

/// C3 (D3) — a hunk whose `old_lines` header over-counts its own body is
/// caught on the header check (the body walk passes: the hunk is otherwise
/// the real one).
#[test]
fn c3_miscounted_hunk_header_is_caught() {
	let old = "a\nb\n";
	let new = "a\nc\n";
	let real = structured_patch_hunks_u16(&u16s(old), &u16s(new), None);
	assert_eq!(real.len(), 1, "control needs exactly one hunk");
	let mut defective = real[0].clone();
	defective.old_lines += 1;
	assert_panics_with("C3", "old_lines header does not match its body", || {
		check_hunks_reconstruct(old, new, &[defective]);
	});
	// Sanity: the real hunks pass.
	check_hunks_reconstruct(old, new, &real);
}

/// C4 (D4) — a word-diff change that silently drops a non-whitespace
/// character (a corrupted dedupe pass) no longer spells the old text.
#[test]
fn c4_word_change_losing_visible_content_is_caught() {
	let old = "xa";
	let new = "xb";
	let real = diff_words_u16(&u16s(old), &u16s(new));
	let mut defective: Vec<Change<Vec<u16>>> = real
		.into_iter()
		.map(|change| {
			let value: Vec<u16> = change
				.value
				.into_iter()
				.filter(|&unit| unit != 'a' as u16)
				.collect();
			Change { value, ..change }
		})
		.collect();
	assert!(
		defective.iter().any(|c| !c.added),
		"control setup: the 'a' must live in a kept or removed change"
	);
	assert_panics_with("C4", "do not reconstruct the old text modulo whitespace", || {
		check_word_changes_reconstruct(old, new, &defective);
	});
	// Sanity: the real changes pass (the 'a' survives in their values).
	drop(defective);
	defective = diff_words_u16(&u16s(old), &u16s(new));
	check_word_changes_reconstruct(old, new, &defective);
}
