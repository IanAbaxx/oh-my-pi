#![allow(dead_code, reason = "each test binary uses a subset of the harness")]

//! CLET-92 — stage-2 checkers: the hegel properties for the patcher/repair
//! shapes that stage 1's pure seam (apply_edits, path: None, unique lines)
//! bypassed.
//!
//! Three shapes, named after the fix cluster (upstream main):
//!   0b5a8d4b39 "show moved anchors in stale-tag hashline rejections"
//!   5eda515b7b "checked shifted anchors against the full replacement"
//!   3817b44aaf "keep a hashline boundary repeat when dropping it is a no-op"
//!
//! Those commits are NOT ancestors of this working line (rebase-10519, content
//! as of 2026-09-07). This line handles the same shapes with different
//! mechanisms: a stale tag rebases through recovery (try_recover) or rejects
//! through the mismatch path; a shifted range under a live tag hits the
//! strict seen guard (no body-evidence rescue on this line); a boundary echo
//! is dropped textually, and a drop that is a no-op is surfaced by the stage
//! as the no-change diagnostic, escalating on the third identical attempt.
//! The fix commits are the shape reference (what scenario to drive); the
//! oracles below pin this line's documented contract for each shape.
//!
//! Each checker is the single source of truth for one property and is pure
//! over (scenario, observed outcome): the property feeds it a real engine
//! run (public API + the shared tests/common Workspace harness), the negative
//! control feeds it a planted wrong outcome and asserts the checker panics on
//! exactly its own check. Expected bytes are plain splice arithmetic; expected
//! messages are the pub templates — no copy of the patcher/recovery code.

use std::collections::BTreeSet;

use pi_edit::{
	modes::hashline::{
		messages::{
			BoundarySide, RECOVERY_EXTERNAL_WARNING, RECOVERY_LINE_REMAP_WARNING,
			ambiguous_boundary_echo_message, textual_boundary_echo_warning,
		},
		patcher::no_change_diagnostic,
	},
	store::file_hash,
};

pub const P1_PATH: &str = "case1.txt";
pub const P2_PATH: &str = "case2.txt";
pub const P3_PATH: &str = "case3.txt";
pub const P4_PATH: &str = "case4.txt";

// ---------------------------------------------------------------------------
// Shared arithmetic
// ---------------------------------------------------------------------------

/// Replace lines a..=b (1-based) of `lines` with `rest`, as text.
pub fn splice(lines: &[String], a: u32, b: u32, rest: &[String]) -> String {
	let mut out = Vec::with_capacity(lines.len() + rest.len());
	out.extend_from_slice(&lines[..(a - 1) as usize]);
	out.extend_from_slice(rest);
	out.extend_from_slice(&lines[b as usize..]);
	out.join("\n")
}

/// Unique, unindented, repair-inert line content.
pub fn file_line(i: u32) -> String {
	format!("e{i:04} t{i}")
}

/// Ascending line numbers grouped into runs: 19 | 19-21 | 19,21-23.
pub fn format_runs(nums: &[u32]) -> String {
	let mut parts = Vec::new();
	let mut i = 0;
	while i < nums.len() {
		let start = nums[i];
		let mut end = start;
		while i + 1 < nums.len() && nums[i + 1] == end + 1 {
			i += 1;
			end = nums[i];
		}
		parts.push(if start == end {
			format!("{start}")
		} else {
			format!("{start}-{end}")
		});
		i += 1;
	}
	parts.join(", ")
}

// ---------------------------------------------------------------------------
// P1 — a stale tag over moved/changed anchors: rebase or refuse
// ---------------------------------------------------------------------------

/// What the drawn intervention does to the edit, by construction.
#[derive(Debug)]
pub enum P1Expectation {
	/// Every anchored line survived byte-identical with a uniform shift:
	/// recovery must rebase the edit onto the relocated range.
	Recover { offset: i32 },
	/// The tag was issued this session but the anchors cannot be proven
	/// unchanged: the patcher must reject with the stale-tag mismatch family.
	RejectStale,
	/// The tag was never issued this session: the not-from-this-session family.
	RejectUnknown,
}

/// The external writer's change between the tagged read and the edit.
#[derive(Debug, Clone, Copy)]
pub enum P1Intervention {
	/// Insert `count` fresh lines after line `after_line` (0 = before line 1).
	Insert {
		after_line: u32,
		count:      u32,
	},
	Delete {
		line: u32,
	},
	Rewrite {
		line: u32,
	},
	None,
}

pub struct P1Scenario {
	pub path:          String,
	pub tag:           String,
	pub current_lines: Vec<String>,
	pub a:             u32,
	pub b:             u32,
	pub payload:       Vec<String>,
	pub expectation:   P1Expectation,
}

/// Ok: the staged result/preview text. Err: the rejection message.
pub struct P1Observed {
	pub outcome:    Result<String, String>,
	pub file_after: String,
}

/// By-construction expectation for an intervention over the range a..=b.
pub fn p1_expectation(
	a: u32,
	b: u32,
	intervention: &P1Intervention,
	unknown_tag: bool,
) -> P1Expectation {
	if unknown_tag {
		return P1Expectation::RejectUnknown;
	}
	match intervention {
		P1Intervention::Insert { after_line, count } => {
			if *after_line < a {
				P1Expectation::Recover { offset: *count as i32 }
			} else if *after_line >= b {
				P1Expectation::Recover { offset: 0 }
			} else {
				// Interleaves the anchor range: the offsets are not uniform.
				P1Expectation::RejectStale
			}
		},
		P1Intervention::Delete { line } => {
			if *line < a {
				P1Expectation::Recover { offset: -1 }
			} else if *line > b {
				P1Expectation::Recover { offset: 0 }
			} else {
				P1Expectation::RejectStale
			}
		},
		P1Intervention::Rewrite { .. } => P1Expectation::RejectStale,
		P1Intervention::None => P1Expectation::Recover { offset: 0 },
	}
}

/// Build the P1 scenario without touching the engine (the controls use it to
/// plant observations).
pub fn p1_scenario_only(
	n: u32,
	a: u32,
	b: u32,
	payload: &[String],
	intervention: &P1Intervention,
	unknown_tag: bool,
) -> P1Scenario {
	let mut current: Vec<String> = (1..=n).map(file_line).collect();
	match intervention {
		P1Intervention::Insert { after_line, count } => {
			for i in 0..*count {
				current.insert(*after_line as usize + i as usize, format!("ins{after_line}_{i}"));
			}
		},
		P1Intervention::Delete { line } => {
			current.remove(*line as usize - 1);
		},
		P1Intervention::Rewrite { line } => current[*line as usize - 1] = format!("rw{line}"),
		P1Intervention::None => {},
	}
	P1Scenario {
		path: P1_PATH.into(),
		tag: String::new(),
		current_lines: current,
		a,
		b,
		payload: payload.to_vec(),
		expectation: p1_expectation(a, b, intervention, unknown_tag),
	}
}
/// Invariant: a PUT issued under a stale tag can only touch the anchored
/// lines.
///
/// S1: a recoverable stale tag rebases and applies (never rejects).
/// S2: the rebased file is exactly the relocated splice.
/// S3: the recovery warning is the documented one, verbatim (remap for a
///     nonzero offset, external for zero — the only snapshot is tag0).
/// S4: the preview opens with the new file's tag.
/// S5: an unrecoverable stale tag rejects (never applies).
/// S6: the recognized-tag rejection carries the documented header.
/// S7: it names the bound (stale) tag.
/// S8: every rejection leaves the file byte-identical.
/// S9: an unknown tag rejects with the not-from-this-session header.
pub fn check_p1(sc: &P1Scenario, obs: &P1Observed) {
	let current_text = sc.current_lines.join("\n");
	match &sc.expectation {
		P1Expectation::Recover { offset } => {
			let preview = match &obs.outcome {
				Ok(preview) => preview.clone(),
				Err(err) => panic!(
					"P1-S1: a recoverable stale tag must rebase and apply, but the patcher rejected \
					 it: {err}"
				),
			};
			let na = (sc.a as i64 + *offset as i64) as u32;
			let nb = (sc.b as i64 + *offset as i64) as u32;
			let expected_file = splice(&sc.current_lines, na, nb, &sc.payload);
			assert_eq!(
				obs.file_after, expected_file,
				"P1-S2: the rebased file diverges from the relocated splice (offset {offset}, range \
				 {na}..={nb})"
			);
			let want_warning = if *offset == 0 {
				RECOVERY_EXTERNAL_WARNING
			} else {
				RECOVERY_LINE_REMAP_WARNING
			};
			assert!(
				preview.contains(want_warning),
				"P1-S3: the recovery warning is missing or diverges (want verbatim: {want_warning})\n  preview: {preview:?}"
			);
			let want_prefix = format!("[{}#{}]", sc.path, file_hash(&expected_file));
			assert!(
				preview.starts_with(&want_prefix),
				"P1-S4: the preview must open with the new file's tag ({want_prefix})\n  preview: \
				 {preview:?}"
			);
		},
		P1Expectation::RejectStale => {
			let err = match &obs.outcome {
				Err(err) => err.clone(),
				Ok(preview) => panic!(
					"P1-S5: an unrecoverable stale tag must be rejected, but the patcher applied it: \
					 {preview:?}"
				),
			};
			let want = format!("Edit rejected for {}: file changed between read and edit.", sc.path);
			assert!(
				err.starts_with(&want),
				"P1-S6: the stale-tag rejection header diverges from the documented message\n  want \
				 prefix: {want}\n  actual:   {err}"
			);
			assert!(
				err.contains(&format!("Section is bound to #{}", sc.tag)),
				"P1-S7: the rejection must name the bound (stale) tag #{}",
				sc.tag
			);
			assert_eq!(
				obs.file_after, current_text,
				"P1-S8: a rejected stale edit left the file changed (the old numbers must never touch \
				 the current rows)"
			);
		},
		P1Expectation::RejectUnknown => {
			let err = match &obs.outcome {
				Err(err) => err.clone(),
				Ok(preview) => panic!(
					"P1-S5: an unrecoverable stale tag must be rejected, but the patcher applied it: \
					 {preview:?}"
				),
			};
			let want =
				format!("Edit rejected for {}: hash #{} is not from this session.", sc.path, sc.tag);
			assert!(
				err.starts_with(&want),
				"P1-S9: the unknown-tag rejection header diverges from the documented message\n  want \
				 prefix: {want}\n  actual:   {err}"
			);
			assert_eq!(
				obs.file_after, current_text,
				"P1-S8: a rejected stale edit left the file changed (the old numbers must never touch \
				 the current rows)"
			);
		},
	}
}

// ---------------------------------------------------------------------------
// P2 — a shifted range under the live tag: the seen guard
// ---------------------------------------------------------------------------

pub struct P2Scenario {
	pub path:          String,
	pub tag:           String,
	pub current_lines: Vec<String>,
	pub a:             u32,
	pub b:             u32,
	pub seen:          BTreeSet<u32>,
	pub body:          Vec<String>,
}

/// Ok: the staged result/preview text. Err: the rejection message.
pub struct P2Observed {
	pub outcome:    Result<String, String>,
	pub file_after: String,
}

/// The documented never-displayed reveal, computed independently.
pub fn unseen_message(sc: &P2Scenario, unseen: &[u32]) -> String {
	let ranges = format_runs(unseen);
	let preview = unseen
		.iter()
		.map(|line| format!("  {}:{}", line, sc.current_lines[(line - 1) as usize]))
		.collect::<Vec<_>>()
		.join("\n");
	format!(
		"This edit anchors to lines {ranges} of {} that [{}#{}] never displayed (it showed a \
		 partial range, a search hit, or a folded summary). Actual file content at those \
		 lines:\n{preview}\nVerify the content matches what you intend to touch, then re-issue the \
		 edit with the same [path#tag] header — a straight retry now succeeds without a re-read. If \
		 the content does NOT match, fix your line numbers.",
		sc.path, sc.path, sc.tag
	)
}

/// Invariant: under a live tag, an anchor the session never displayed cannot
/// be edited — the rejection is body-independent on this line (there is no
/// body-evidence rescue).
///
/// S1: an unseen anchor in the range rejects (never applies).
/// S2: the reveal is the documented message, byte-exact (the unseen numbers
///     plus their CURRENT contents — the rows that now hold them).
/// S3: the rejection leaves the file byte-identical.
/// S4: a fully-seen range applies as written (never rejects).
/// S5: its file is exactly the authored splice.
/// S6: a live-tag apply carries no recovery banner.
pub fn check_p2(sc: &P2Scenario, obs: &P2Observed) {
	let current_text = sc.current_lines.join("\n");
	let unseen: Vec<u32> = (sc.a..=sc.b)
		.filter(|line| !sc.seen.contains(line))
		.collect();
	if !unseen.is_empty() {
		let err = match &obs.outcome {
			Err(err) => err.clone(),
			Ok(preview) => panic!(
				"P2-S1: an anchor never displayed under the live tag must be rejected, but the edit \
				 was applied: {preview:?}"
			),
		};
		let want = unseen_message(sc, &unseen);
		assert_eq!(
			err, want,
			"P2-S2: the never-displayed reveal diverges from the documented message\n  want: \
			 {want}\n  got:  {err}"
		);
		assert_eq!(
			obs.file_after, current_text,
			"P2-S3: a rejected edit left the file changed (the authored numbers must never touch the \
			 shifted rows)"
		);
	} else {
		let preview = match &obs.outcome {
			Ok(preview) => preview.clone(),
			Err(err) => {
				panic!("P2-S4: a fully-seen range must apply as written, but was rejected: {err}")
			},
		};
		let expected_file = splice(&sc.current_lines, sc.a, sc.b, &sc.body);
		assert_eq!(
			obs.file_after, expected_file,
			"P2-S5: the seen-range result diverges from the authored splice"
		);
		assert!(
			!preview.contains("Recovered"),
			"P2-S6: a live-tag apply must go straight to application (no recovery banner)\n  \
			 preview: {preview:?}"
		);
	}
}

// ---------------------------------------------------------------------------
// P3 — the boundary echo contract on duplicate-boundary domains
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum P3Side {
	Leading,
	Trailing,
}

#[derive(Debug)]
pub enum P3Branch {
	/// No echo (or a double echo that does not exactly fill): as written.
	Literal,
	/// Boundary echo dropped; the remainder splices the range. `no_op` = the
	/// remainder is the range's own current rows (the fix-#3 trigger shape:
	/// the drop leaves the file byte-identical).
	Drop { lead: u32, trail: u32, no_op: bool },
	/// Echo present but the remainder cannot cover the range: rejected.
	Reject { side: P3Side },
}

pub struct P3Scenario {
	pub lines:  Vec<String>,
	pub a:      u32,
	pub b:      u32,
	pub body:   Vec<String>,
	pub branch: P3Branch,
}

/// Ok: (result text, warnings). Err: rejection message.
pub struct P3Observed {
	pub outcome: Result<(String, Vec<String>), String>,
}
/// Invariant: with a multi-line range on a plain-text path,
///
/// S1: a droppable echo (remainder covers the range) applies — never rejects.
/// S2: a non-echo / non-exact double-echo body applies literally.
/// S3: a dropped echo's result is exactly the remainder splice.
/// S4: the exact boundary-echo warning appears exactly once.
/// S5: a too-short echo body rejects — never applies.
/// S6: the rejection is the documented message, byte-exact.
/// S7: a literal body carries no boundary-echo warning.
/// S8: the no-op echo shape leaves the text byte-identical (and the warning
///     is still the pin — the drop happened; the stage surfaces it, see P4).
pub fn check_p3(sc: &P3Scenario, obs: &P3Observed) {
	match &sc.branch {
		P3Branch::Literal => {
			let (text, warnings) = match &obs.outcome {
				Ok(x) => x,
				Err(err) => panic!(
					"P3-S1: a non-echo (or non-exact double-echo) body must apply literally, but was \
					 rejected: {err}"
				),
			};
			let want = splice(&sc.lines, sc.a, sc.b, &sc.body);
			assert_eq!(text, &want, "P3-S2: the literal result diverges from the authored splice");
			assert!(
				!warnings.iter().any(|w| w.contains("boundary echo")),
				"P3-S7: a literal body must carry no boundary-echo warning: {warnings:?}"
			);
		},
		P3Branch::Drop { lead, trail, no_op } => {
			let (text, warnings) = match &obs.outcome {
				Ok(x) => x,
				Err(err) => {
					panic!("P3-S1: a droppable boundary echo must apply, but was rejected: {err}")
				},
			};
			let rest: Vec<String> = sc.body[*lead as usize..sc.body.len() - *trail as usize].to_vec();
			let want = splice(&sc.lines, sc.a, sc.b, &rest);
			assert_eq!(
				text, &want,
				"P3-S3: the dropped-echo result diverges from the remainder splice"
			);
			if *no_op {
				assert_eq!(
					text,
					&sc.lines.join("\n"),
					"P3-S8: the no-op echo shape (remainder == the range's rows) must leave the text \
					 byte-identical"
				);
			}
			let want_warning = textual_boundary_echo_warning(sc.a, *lead, *trail);
			let hits = warnings.iter().filter(|w| **w == want_warning).count();
			assert_eq!(
				hits, 1,
				"P3-S4: the exact boundary-echo warning must appear exactly once\n  want: \
				 {want_warning}\n  got:  {warnings:?}"
			);
		},
		P3Branch::Reject { side } => {
			let err = match &obs.outcome {
				Err(err) => err.clone(),
				Ok(x) => {
					panic!("P3-S5: a too-short echo body must be rejected, but was applied: {x:?}")
				},
			};
			let want = match side {
				P3Side::Leading => {
					ambiguous_boundary_echo_message(sc.a, sc.b, BoundarySide::Leading, 1)
				},
				P3Side::Trailing => {
					ambiguous_boundary_echo_message(sc.a, sc.b, BoundarySide::Trailing, 1)
				},
			};
			assert_eq!(
				err, want,
				"P3-S6: the too-short rejection diverges from the documented message\n  want: \
				 {want}\n  got:  {err}"
			);
		},
	}
}

// ---------------------------------------------------------------------------
// P4 — a no-op boundary echo surfaces as no-change and escalates
// ---------------------------------------------------------------------------

pub struct P4Observed {
	/// Three identical applies: Ok = the staged result text, Err = the error.
	pub outcomes:    [Result<String, String>; 3],
	pub file_before: String,
	pub file_after:  String,
}
/// Invariant: a PUT whose body is a boundary echo plus the range's own rows
/// is a no-op, and a no-op is never written silently.
///
/// S1: the file is never written.
/// S2: attempts 1-2 succeed with the no-change diagnostic, verbatim.
/// S3: the third identical attempt escalates to the documented hard error.
pub fn check_p4(path: &str, obs: &P4Observed) {
	assert_eq!(
		obs.file_after, obs.file_before,
		"P4-S1: a no-op boundary-echo edit wrote the file (the silent-no-op regression)"
	);
	let want = no_change_diagnostic(path);
	for (attempt, outcome) in obs.outcomes[..2].iter().enumerate() {
		let text = match outcome {
			Ok(text) => text,
			Err(err) => panic!(
				"P4-S2: no-op attempt {} must succeed with the soft diagnostic, but errored: {err}",
				attempt + 1
			),
		};
		assert_eq!(
			text,
			&want,
			"P4-S2: no-op attempt {} must surface the no-change diagnostic verbatim\n  want: \
			 {want}\n  got:  {text:?}",
			attempt + 1
		);
	}
	let err = match &obs.outcomes[2] {
		Err(err) => err,
		Ok(text) => panic!(
			"P4-S3: the third identical no-op must escalate to a hard error, but succeeded: {text:?}"
		),
	};
	let want_prefix =
		format!("STOP. Edits to {path} have been a byte-identical no-op 3 times in a row");
	assert!(
		err.starts_with(&want_prefix),
		"P4-S3: the escalation error diverges from the documented message\n  want prefix: \
		 {want_prefix}\n  got:  {err}"
	);
}
