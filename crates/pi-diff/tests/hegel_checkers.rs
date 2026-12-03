//! CLET-81 — shared checkers for the hegel property lane (pi-diff).
//!
//! Each checker is the single source of truth for one property: the property
//! drives it with the real pi-diff machinery, the negative control drives it
//! with a planted defect and asserts the checker panics on exactly its own
//! check. Checkers are pure functions over (inputs, produced output) — no
//! randomness, so the controls stay deterministic.
//!
//! The oracles are stated against the documented jsdiff-compatible contract
//! (crate header: "preserve jsdiff v9's default tie-breaking and change
//! coalescing"), not as copies of the implementation.

use pi_diff::{Change, Hunk, Run, line_tokens_str};

// ---------------------------------------------------------------------------
// D1 — line-changes reconstruction: an exact string partition
// ---------------------------------------------------------------------------

/// The line changes of `old` into `new` must recombine to both texts.
///
/// Concatenating every non-removed change's value yields `new`
/// byte-for-byte; every non-added change's value yields `old`. Common runs
/// carry their value from the NEW tokens, so this checks both the join and
/// the token partition (including the missing-trailing-newline corner, where
/// `"b"` and `"b\n"` are distinct tokens).
pub fn check_line_changes_reconstruct(old: &str, new: &str, changes: &[Change<String>]) {
	let mut from_new = String::new();
	let mut from_old = String::new();
	for change in changes {
		if !change.removed {
			from_new.push_str(&change.value);
		}
		if !change.added {
			from_old.push_str(&change.value);
		}
	}
	assert_eq!(from_new, new, "D1: changes do not reconstruct the new text (old={old:?})");
	assert_eq!(from_old, old, "D1: changes do not reconstruct the old text (new={new:?})");
}

// ---------------------------------------------------------------------------
// D2 — run shape, conservation, and the identity corner
// ---------------------------------------------------------------------------

/// The runs partition each side exactly once.
///
/// No run is empty, no run is both added and removed, the non-added counts
/// sum to the old token count, the non-removed counts to the new token
/// count. Identical non-empty texts diff to exactly one common run;
/// identical empty texts to none.
pub fn check_runs_conserve(old: &str, new: &str, runs: &[Run]) {
	let old_tokens = line_tokens_str(old).len();
	let new_tokens = line_tokens_str(new).len();
	let mut covered_old = 0u32;
	let mut covered_new = 0u32;
	for run in runs {
		assert!(run.count >= 1, "D2: empty run in diff of {old:?} / {new:?}");
		assert!(
			!(run.added && run.removed),
			"D2: a run cannot be both added and removed ({old:?} / {new:?})"
		);
		if !run.added {
			covered_old += run.count;
		}
		if !run.removed {
			covered_new += run.count;
		}
	}
	assert_eq!(
		covered_old as usize, old_tokens,
		"D2: runs do not cover the old text exactly once ({old:?} / {new:?})"
	);
	assert_eq!(
		covered_new as usize, new_tokens,
		"D2: runs do not cover the new text exactly once ({old:?} / {new:?})"
	);
	if old == new {
		if old.is_empty() {
			assert!(runs.is_empty(), "D2: identical empty texts must diff to zero runs");
		} else {
			let expected = [Run { count: old_tokens as u32, added: false, removed: false }];
			assert_eq!(
				runs, &expected,
				"D2: identical texts must diff to one common run over all tokens"
			);
		}
	}
}

// ---------------------------------------------------------------------------
// D3 — structured hunks: header counts and lossless reconstruction
// ---------------------------------------------------------------------------

fn no_newline_marker_u16() -> Vec<u16> {
	"\\ No newline at end of file".encode_utf16().collect()
}

fn line_as_u16(line: &str) -> Vec<u16> {
	line.encode_utf16().collect()
}

/// The hunks must be lossless.
///
/// The body markers count to the header line counts, and applying the hunks
/// in order (gaps are common text; context, deletion, and addition lines
/// match their source; the no-newline marker follows exactly the source
/// lines lacking a trailing LF) reproduces BOTH texts exactly.
pub fn check_hunks_reconstruct(old: &str, new: &str, hunks: &[Hunk]) {
	let old_lines: Vec<&str> = old.split_inclusive('\n').collect();
	let new_lines: Vec<&str> = new.split_inclusive('\n').collect();
	let mut prev_old_end = 0usize;
	let mut prev_new_end = 0usize;
	for (position, hunk) in hunks.iter().enumerate() {
		// Gap before this hunk: identical lines on both sides.
		let gap_old = &old_lines[prev_old_end..(hunk.old_start as usize).saturating_sub(1)];
		let gap_new = &new_lines[prev_new_end..(hunk.new_start as usize).saturating_sub(1)];
		assert_eq!(
			gap_old, gap_new,
			"D3: hunk {position} gap is not common text (old={old:?} new={new:?})"
		);
		let start_o = (hunk.old_start as usize).saturating_sub(1);
		let start_n = (hunk.new_start as usize).saturating_sub(1);
		let mut o = start_o;
		let mut n = start_n;
		let mut i = 0usize;
		while i < hunk.lines.len() {
			let line = &hunk.lines[i];
			let marker = line.first().copied().unwrap_or(0);
			let content = &line[1..];
			assert!(
				marker != 0x5c_u16,
				"D3: hunk {position} no-newline marker without a preceding line"
			);
			let source_line: &str = match marker {
				0x20_u16 => {
					let Some(line) = old_lines.get(o).copied() else {
						panic!("D3: hunk {position} context line runs past the old text");
					};
					assert_eq!(
						line,
						new_lines.get(n).copied().unwrap_or("<past the new text>"),
						"D3: hunk {position} context line is not common text"
					);
					o += 1;
					n += 1;
					line
				},
				0x2d_u16 => {
					let line = old_lines.get(o).copied().unwrap_or("<past the old text>");
					o += 1;
					line
				},
				0x2b_u16 => {
					let line = new_lines.get(n).copied().unwrap_or("<past the new text>");
					n += 1;
					line
				},
				_ => panic!("D3: hunk {position} body line has unknown marker {marker:?}"),
			};
			assert_eq!(
				line_as_u16(source_line.strip_suffix('\n').unwrap_or(source_line)),
				content,
				"D3: hunk {position} line content does not match its source"
			);
			let marker_follows = hunk
				.lines
				.get(i + 1)
				.is_some_and(|l| *l == no_newline_marker_u16());
			assert_eq!(
				marker_follows,
				!source_line.ends_with('\n'),
				"D3: hunk {position} no-newline marker placement is wrong"
			);
			i += 1 + usize::from(marker_follows);
		}
		assert_eq!(
			hunk.old_lines,
			(o - start_o) as u32,
			"D3: hunk {position} old_lines header does not match its body"
		);
		assert_eq!(
			hunk.new_lines,
			(n - start_n) as u32,
			"D3: hunk {position} new_lines header does not match its body"
		);
		prev_old_end = o;
		prev_new_end = n;
	}
	// Tail gap: identical to the end of both texts.
	assert_eq!(
		&old_lines[prev_old_end..],
		&new_lines[prev_new_end..],
		"D3: trailing gap is not common text (old={old:?} new={new:?})"
	);
}

// ---------------------------------------------------------------------------
// D4 — word-diff reconstruction, modulo whitespace
// ---------------------------------------------------------------------------

/// The word changes must recombine both texts, modulo whitespace.
///
/// jsdiff word-diff values may relocate whitespace across change boundaries
/// (the boundary dedupe pass), so the exact-text partition holds only up to
/// whitespace. The non-whitespace content must recombine exactly on both
/// sides: every kept/added value's visible characters, in order, spell the
/// new text's visible characters; kept/removed spell the old.
pub fn check_word_changes_reconstruct(old: &str, new: &str, changes: &[Change<Vec<u16>>]) {
	let strip_ws = |s: &str| -> String { s.chars().filter(|c| !c.is_whitespace()).collect() };
	let mut from_new = String::new();
	let mut from_old = String::new();
	for change in changes {
		let value = String::from_utf16_lossy(&change.value);
		if !change.removed {
			from_new.push_str(&strip_ws(&value));
		}
		if !change.added {
			from_old.push_str(&strip_ws(&value));
		}
	}
	assert_eq!(
		from_new,
		strip_ws(new),
		"D4: word changes do not reconstruct the new text modulo whitespace (old={old:?})"
	);
	assert_eq!(
		from_old,
		strip_ws(old),
		"D4: word changes do not reconstruct the old text modulo whitespace (new={new:?})"
	);
}
