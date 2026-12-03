//! CLET-81 — hegel property lane for pi-diff (the jsdiff-compatible diff
//! core the hashline/patch machinery and preview paths build on).
//!
//! Engine: hegeltest (crates.io `hegeltest`, lib name `hegel`) pinned at
//! 0.51.0 — published 2026-10-29, clears the one-month dependency floor as of
//! 2026-12-02 (0.52.0 of 2026-11-03 does not). Hard pin; test-only
//! dev-dependency. Its native engine (hegeltest-c =0.49.0, published
//! 2026-10-28) is hard-pinned by hegeltest itself and loaded at run time — the
//! same native-via-FFI shape as the cletus governor pilot's @hegeldev/hegel +
//! koffi story.
//!
//! 0.51.0 API ground truth (read from the installed crate, not the docs site):
//!   #[`hegel::test(hegel::Settings::new().test_cases(N)`.
//! `database(hegel::Database::Disabled)`)]   tc.draw(gen) / tc.assume(cond) /
//! tc.note(msg) — notes print on the final   replay of the shrunk minimal
//! counterexample   `gs::text().min_size/m.max_size(u).alphabet(&str)` /
//! `gs::integers::`<T>().`min_value/max_value`   `gs::one_of`([..]) /
//! `gs::just(v)` / `gs::samples(..).min_size/max_size`   database Disabled
//! keeps the example blobs out of the worktree (the   default would write
//! .hegel/examples under the crate dir)
//!
//! The property STATEMENTS are the diff/patch round-trip inventory for the
//! lane (CLET-81): line changes recombine both texts exactly; runs conserve
//! the token partition; structured hunks are lossless; word changes recombine
//! modulo whitespace. Each assertion lives in ./`hegel_checkers.rs` so the
//! negative controls in ./`hegel_controls.rs` drive the SAME checker with a
//! planted defect — the proof the property is not vacuous.
//!
//! Run: cargo test -p pi-diff --test `hegel_properties`
//! (The crate's pre-existing unit tests run as usual: cargo test -p pi-diff.)

#[path = "hegel_checkers.rs"]
mod checkers;

use checkers::{
	check_hunks_reconstruct, check_line_changes_reconstruct, check_runs_conserve,
	check_word_changes_reconstruct,
};
use hegel::{TestCase, generators as gs};
use pi_diff::{diff_words_u16, line_changes_str, line_runs_str, structured_patch_hunks_u16};

fn u16s(text: &str) -> Vec<u16> {
	text.encode_utf16().collect()
}

/// Line-text domain: short texts over {a, b, \n} — includes empty, interior
/// blank lines, and the missing-trailing-newline corner.
fn draw_line_text(tc: &TestCase, max: usize) -> String {
	tc.draw(gs::text().max_size(max).alphabet("ab\n"))
}

/// A pair of line texts; ~1 in 4 cases is identical (the identity corner the
/// run-shape and hunk checks must hold on).
fn draw_line_pair(tc: &TestCase, max: usize) -> (String, String) {
	let old = draw_line_text(tc, max);
	let twin = tc.draw(gs::integers::<u8>().max_value(3)) == 0;
	if twin {
		(old.clone(), old)
	} else {
		(old, draw_line_text(tc, max))
	}
}

/// D1 — line changes recombine both texts exactly (300 cases).
#[hegel::test(
	hegel::Settings::new().test_cases(300).database(hegel::Database::Disabled)
)]
fn d1_line_changes_reconstruct_both_texts(tc: TestCase) {
	let (old, new) = draw_line_pair(&tc, 14);
	tc.note(&format!("old={old:?} new={new:?}"));
	let changes = line_changes_str(&old, &new);
	check_line_changes_reconstruct(&old, &new, &changes);
}

/// D2 — runs conserve the token partition; identical texts diff to one
/// common run (or none when empty) (300 cases).
#[hegel::test(
	hegel::Settings::new().test_cases(300).database(hegel::Database::Disabled)
)]
fn d2_runs_conserve_the_token_partition(tc: TestCase) {
	let (old, new) = draw_line_pair(&tc, 14);
	tc.note(&format!("old={old:?} new={new:?}"));
	let runs = line_runs_str(&old, &new);
	check_runs_conserve(&old, &new, &runs);
}

/// D3 — structured hunks are lossless: headers count their own bodies and
/// applying the hunks reproduces both texts exactly (200 cases).
#[hegel::test(
	hegel::Settings::new().test_cases(200).database(hegel::Database::Disabled)
)]
fn d3_hunks_reconstruct_both_texts(tc: TestCase) {
	let (old, new) = draw_line_pair(&tc, 12);
	// Context 0 (hunks with no context lines) through 4 (the default).
	let context: Option<u32> = match tc.draw(gs::integers::<u32>().min_value(0).max_value(5)) {
		0 => None,
		n => Some(n - 1),
	};
	tc.note(&format!("old={old:?} new={new:?} context={context:?}"));
	let hunks = structured_patch_hunks_u16(&u16s(&old), &u16s(&new), context);
	check_hunks_reconstruct(&old, &new, &hunks);
}

/// D4 — word changes recombine both texts modulo whitespace (200 cases).
/// Domain {a, b, space, newline}: the dedupe pass relocates whitespace across
/// change boundaries; the visible content never moves.
#[hegel::test(
	hegel::Settings::new().test_cases(200).database(hegel::Database::Disabled)
)]
fn d4_word_changes_reconstruct_modulo_whitespace(tc: TestCase) {
	let old: String = tc.draw(gs::text().max_size(16).alphabet("ab \n"));
	let twin = tc.draw(gs::integers::<u8>().max_value(3)) == 0;
	let new = if twin {
		old.clone()
	} else {
		tc.draw(gs::text().max_size(16).alphabet("ab \n"))
	};
	tc.note(&format!("old={old:?} new={new:?}"));
	let changes = diff_words_u16(&u16s(&old), &u16s(&new));
	check_word_changes_reconstruct(&old, &new, &changes);
}
