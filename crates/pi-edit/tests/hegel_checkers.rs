#![allow(dead_code, reason = "each test binary uses a subset of the harness")]

//! CLET-81 — shared checkers for the hegel property lane (pi-edit, the
//! hashline edit core the fleet's runner applies file edits through).
//!
//! Each checker is the single source of truth for one property: the property
//! drives it with the real pi-edit machinery (public API only), the negative
//! control drives it with a planted defect and asserts the checker panics on
//! exactly its own check. Checkers are pure over (inputs, produced output) —
//! no randomness, so the controls stay deterministic.
//!
//! Pure seam: `Patch::parse` + `apply_edits` with `path: None`. With no
//! path the syntax-repair passes are documented-inert (`parses_cleanly`
//! returns false for a None path; the indent repair requires a preceding
//! line that ends with an opening brace; the echo pass requires payload
//! lines that duplicate adjacent file lines) — so application is the pure
//! anchor arithmetic. The property domains keep to lines that are unique,
//! unindented, and free of the repair triggers, which the checkers' exact
//! oracles then pin.

use std::{fmt::Write as _, path::Path};

use pi_edit::modes::hashline::{
	apply::{ApplyOptions, EmptyPaste, apply_edits},
	input::{Patch, SplitOptions},
	types::{Anchor, Cursor, Edit, ParsedRange},
};

// ---------------------------------------------------------------------------
// Real machinery (public API only)
// ---------------------------------------------------------------------------

/// Parse a strict single-section hashline patch. Reports the parse failure
/// text rather than panicking, so checkers can assert on both sides.
pub struct ParsedActual {
	pub path:        String,
	pub tag:         Option<String>,
	pub edits:       Vec<Edit>,
	pub warnings:    Vec<String>,
	pub parse_error: Option<String>,
}

pub fn parse_strict(section: &str) -> ParsedActual {
	let options = SplitOptions { cwd: Some(Path::new("/tmp")), path: None };
	let Ok(parsed) = Patch::parse(section, &options) else {
		let Err(error) = Patch::parse(section, &options) else {
			unreachable!("parse outcome must be stable");
		};
		return ParsedActual {
			path:        String::new(),
			tag:         None,
			edits:       Vec::new(),
			warnings:    Vec::new(),
			parse_error: Some(error.to_string()),
		};
	};
	let Some(sec) = parsed.sections.first() else {
		return ParsedActual {
			path:        String::new(),
			tag:         None,
			edits:       Vec::new(),
			warnings:    Vec::new(),
			parse_error: Some("no sections".into()),
		};
	};
	let path = sec.path.clone();
	let tag = sec.file_hash.clone();
	let Ok(body) = sec.parse() else {
		let Err(error) = sec.parse() else {
			unreachable!("section body outcome must be stable");
		};
		return ParsedActual {
			path,
			tag,
			edits: Vec::new(),
			warnings: Vec::new(),
			parse_error: Some(error.to_string()),
		};
	};
	ParsedActual {
		path,
		tag,
		edits: body.edits.clone(),
		warnings: body.warnings.clone(),
		parse_error: None,
	}
}

/// Apply an edit list through the real applier (pure seam, no clipboard).
pub fn apply_public(text: &str, edits: &[Edit]) -> Result<String, String> {
	let options = ApplyOptions {
		clipboard:      None,
		path:           None,
		on_empty_paste: EmptyPaste::Throw,
	};
	apply_edits(text, edits, options)
		.map(|result| result.text)
		.map_err(|e| e.to_string())
}

/// The full property-facing pipeline: strict parse + real apply.
pub fn real_apply(text: &str, patch: &str) -> Result<String, String> {
	let actual = parse_strict(patch);
	if let Some(error) = &actual.parse_error {
		return Err(error.clone());
	}
	if actual.path.is_empty() {
		return Err("empty parse".into());
	}
	apply_public(text, &actual.edits)
}

// ---------------------------------------------------------------------------
// H1 — edit-then-revert = identity (the lane's flagship)
// ---------------------------------------------------------------------------

/// Strict forward patch: `PUT A.=B:` replacement (payload non-empty) or
/// `CUT A.=B` (payload empty) — the two strict-grammar delete/replace forms.
pub fn forward_patch(a: u32, b: u32, payload: &[String]) -> String {
	let mut s = String::from("[f.txt#0000]\n");
	if payload.is_empty() {
		let _ = writeln!(&mut s, "CUT {a}.={b}");
	} else {
		let _ = writeln!(&mut s, "PUT {a}.={b}:");
		for line in payload {
			s.push('+');
			s.push_str(line);
			s.push('\n');
		}
	}
	s
}

/// Documented replacement semantics on original numbering: lines A..=B come
/// out, the payload lands in their place.
pub fn oracle_forward(lines: &[String], a: u32, b: u32, payload: &[String]) -> String {
	let mut out = Vec::new();
	out.extend_from_slice(&lines[..(a - 1) as usize]);
	out.extend_from_slice(payload);
	out.extend_from_slice(&lines[b as usize..]);
	out.join("\n")
}

/// Strict inverse patch on the result text.
///
/// The payload (k>0) sits at A..=A+k-1 and is replaced back; a pure cut
/// (k==0) is re-inserted at the original gap (before line A, after the last
/// line, or into the empty file).
pub fn inverse_patch(a: u32, payload_len: u32, original: &[String], result_len: u32) -> String {
	let mut s = String::from("[f.txt#0000]\n");
	if payload_len > 0 {
		let _ = writeln!(&mut s, "PUT {a}.={}:", a + payload_len - 1);
	} else if result_len == 0 || a <= result_len {
		let at = if result_len == 0 { 1 } else { a };
		let _ = writeln!(&mut s, "PUT <{at}:");
	} else {
		let _ = writeln!(&mut s, "PUT >{result_len}:");
	}
	for line in original {
		s.push('+');
		s.push_str(line);
		s.push('\n');
	}
	s
}

/// S1: forward application equals the documented replacement semantics.
/// S2: the strict inverse patch restores the original text byte-for-byte.
pub fn check_revert_identity(
	lines: &[String],
	a: u32,
	b: u32,
	payload: &[String],
	apply: &dyn Fn(&str, &str) -> Result<String, String>,
) {
	let text = lines.join("\n");
	let result = apply(&text, &forward_patch(a, b, payload))
		.unwrap_or_else(|e| panic!("H1-S1: forward patch must apply: {e}"));
	assert_eq!(
		result,
		oracle_forward(lines, a, b, payload),
		"H1-S1: forward apply diverges from the documented replacement (a={a} b={b} k={})",
		payload.len()
	);
	let result_len = if result.is_empty() {
		0
	} else {
		result.split('\n').count() as u32
	};
	let inverse =
		inverse_patch(a, payload.len() as u32, &lines[(a - 1) as usize..b as usize], result_len);
	let restored =
		apply(&result, &inverse).unwrap_or_else(|e| panic!("H1-S2: inverse patch must apply: {e}"));
	assert_eq!(
		restored,
		text,
		"H1-S2: edit-then-revert is not the identity (a={a} b={b} k={})",
		payload.len()
	);
}

// ---------------------------------------------------------------------------
// H2 — out-of-range anchor rejection (the validate_bounds contract)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
pub enum OpKind {
	Delete,
	InsertBefore,
	InsertAfter,
}

/// The documented line model: text is split on \n (the empty file has one
/// addressable empty line); a trailing \n adds a phantom line that deletes
/// silently skip.
///
/// S1: the outcome matches the documented in-range decision.
/// S2: the in-range result equals the documented single-edit semantics, and
/// the out-of-range error is the exact model-facing message.
pub fn check_bounds(
	kind: OpKind,
	text: &str,
	anchor: u32,
	payload: &str,
	outcome: Result<String, String>,
) {
	let raw: Vec<String> = text.split('\n').map(str::to_string).collect();
	let addr_count = raw.len() as u32;
	let phantom_line =
		(raw.len() > 1 && raw.last().is_some_and(|s| s.is_empty())).then_some(raw.len() as u32);
	let in_range = anchor >= 1 && anchor <= addr_count;
	match outcome {
		Ok(result) => {
			assert!(in_range, "H2-S1: anchor {anchor} must be rejected (file has {addr_count} lines)");
			let mut lines = raw;
			match kind {
				OpKind::Delete => {
					// A delete targeting the phantom line is filtered: a no-op.
					if phantom_line != Some(anchor) {
						lines.remove((anchor - 1) as usize);
					}
				},
				OpKind::InsertBefore => {
					lines.insert((anchor - 1) as usize, payload.to_string());
				},
				OpKind::InsertAfter => {
					lines.insert(anchor as usize, payload.to_string());
				},
			}
			let expected = lines.join("\n");
			assert_eq!(
				result, expected,
				"H2-S2: single-edit result diverges from the documented line model"
			);
		},
		Err(message) => {
			assert!(!in_range, "H2-S1: anchor {anchor} must be accepted");
			let want = format!("Line {anchor} does not exist (file has {addr_count} lines)");
			assert_eq!(message, want, "H2-S2: bounds error text diverges from the documented message");
		},
	}
}

// ---------------------------------------------------------------------------
// H3 — strict grammar lowering (parse -> exact edit list)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub enum HunkSpec {
	Replace { a: u32, b: u32, payload: Vec<String> },
	InsertBefore { at: u32, payload: Vec<String> },
	InsertAfter { at: u32, payload: Vec<String> },
	InsertEof { payload: Vec<String> },
	Cut { a: u32, b: u32 },
}

/// Assemble the strict section text and the expected lowered edits.
///
/// The expected list states the documented parser contract for strict
/// (Lark-grammar) input, independently of the implementation. Line numbers
/// count the section body
/// (the [path#tag] header line is not part of the body); edit indices are
/// the section's sequential op positions.
pub fn assemble_section(hunks: &[HunkSpec]) -> (String, Vec<Edit>, Vec<u32>) {
	let mut body = String::new();
	let mut expected: Vec<Edit> = Vec::new();
	let mut hunk_lines: Vec<u32> = Vec::new();
	let mut line = 1u32;
	let push_insert =
		|expected: &mut Vec<Edit>, cursor: Cursor, row: &str, header: u32, replacement: bool| {
			expected.push(Edit::Insert {
				cursor,
				text: row.to_string(),
				line_num: header,
				index: expected.len() as u32,
				replacement,
				block_start: None,
			});
		};
	let push_rows = |expected: &mut Vec<Edit>,
	                 cursor: Cursor,
	                 payload: &[String],
	                 header: u32,
	                 replacement: bool| {
		for row in payload {
			push_insert(expected, cursor, row, header, replacement);
		}
	};
	for hunk in hunks {
		match hunk {
			HunkSpec::Replace { a, b, payload } => {
				let _ = writeln!(&mut body, "PUT {a}.={b}:");
				let header = line;
				hunk_lines.push(header);
				line += 1;
				for row in payload {
					body.push('+');
					body.push_str(row);
					body.push('\n');
					line += 1;
				}
				push_rows(
					&mut expected,
					Cursor::BeforeAnchor(Anchor { line: *a }),
					payload,
					header,
					true,
				);
				for l in *a..=*b {
					expected.push(Edit::Delete {
						anchor:        Anchor { line: l },
						line_num:      header,
						index:         expected.len() as u32,
						old_assertion: None,
					});
				}
			},
			HunkSpec::InsertBefore { at, payload } => {
				let _ = writeln!(&mut body, "PUT <{at}:");
				let header = line;
				hunk_lines.push(header);
				line += 1;
				for row in payload {
					body.push('+');
					body.push_str(row);
					body.push('\n');
					line += 1;
				}
				// Documented gap normalization: <1 is the start-of-file gap.
				let cursor = if *at == 1 {
					Cursor::Bof
				} else {
					Cursor::BeforeAnchor(Anchor { line: *at })
				};
				push_rows(&mut expected, cursor, payload, header, false);
			},
			HunkSpec::InsertAfter { at, payload } => {
				let _ = writeln!(&mut body, "PUT >{at}:");
				let header = line;
				hunk_lines.push(header);
				line += 1;
				for row in payload {
					body.push('+');
					body.push_str(row);
					body.push('\n');
					line += 1;
				}
				push_rows(
					&mut expected,
					Cursor::AfterAnchor(Anchor { line: *at }),
					payload,
					header,
					false,
				);
			},
			HunkSpec::InsertEof { payload } => {
				body.push_str("PUT >$:\n");
				let header = line;
				hunk_lines.push(header);
				line += 1;
				for row in payload {
					body.push('+');
					body.push_str(row);
					body.push('\n');
					line += 1;
				}
				push_rows(&mut expected, Cursor::Eof, payload, header, false);
			},
			HunkSpec::Cut { a, b } => {
				let _ = writeln!(&mut body, "CUT {a}.={b}");
				let header = line;
				hunk_lines.push(header);
				line += 1;
				// Documented lowering: a cut captures the range AND deletes it.
				expected.push(Edit::Cut {
					range:    ParsedRange { start: Anchor { line: *a }, end: Anchor { line: *b } },
					register: None,
					line_num: header,
					index:    expected.len() as u32,
				});
				for l in *a..=*b {
					expected.push(Edit::Delete {
						anchor:        Anchor { line: l },
						line_num:      header,
						index:         expected.len() as u32,
						old_assertion: None,
					});
				}
			},
		}
	}
	(format!("[f.txt#0000]\n{body}"), expected, hunk_lines)
}

/// The lines a hunk owns for overlap purposes (inserts own no lines).
const fn target_lines(hunk: &HunkSpec) -> Option<std::ops::RangeInclusive<u32>> {
	match hunk {
		HunkSpec::Replace { a, b, .. } | HunkSpec::Cut { a, b } => Some(*a..=*b),
		_ => None,
	}
}

/// Cuts capture into the clipboard; replaces do not (only a non-clipboard
/// pair can exact-coalesce).
const fn is_clipboard(hunk: &HunkSpec) -> bool {
	matches!(hunk, HunkSpec::Cut { .. })
}

/// The documented overlap contract, computed independently of the parser.
///
/// Hunks are settled in ascending hunk-line order; a hunk whose target lines
/// are already owned is rejected, unless it exactly duplicates an earlier
/// non-clipboard hunk — then the earlier hunk's edits are dropped and the
/// coalesce warning is emitted (warn-once across the whole parse).
pub enum OverlapOutcome {
	Clean { coalesced: bool, dropped_hunks: Vec<usize> },
	Rejected { hunk: usize, first: u32, prior: String },
}

pub fn overlap_outcome(hunks: &[HunkSpec], hunk_lines: &[u32]) -> OverlapOutcome {
	let mut owner: std::collections::HashMap<u32, usize> = std::collections::HashMap::new();
	let mut dropped: Vec<usize> = Vec::new();
	let mut coalesced = false;
	for (h, hunk) in hunks.iter().enumerate() {
		let Some(range) = target_lines(hunk) else {
			continue;
		};
		let lines: Vec<u32> = range.clone().collect();
		let overlaps: std::collections::BTreeSet<usize> =
			lines.iter().filter_map(|l| owner.get(l).copied()).collect();
		if overlaps.is_empty() {
			for l in &lines {
				owner.insert(*l, h);
			}
			continue;
		}
		let previous = (overlaps.len() == 1).then(|| *overlaps.iter().next().expect("one overlap"));
		// The coalesce requires only that the EARLIER hunk is non-clipboard:
		// a later hunk (even a cut) on the exact same range wins.
		let exact = previous.and_then(|prev| {
			let prev_range = target_lines(&hunks[prev])?;
			(!is_clipboard(&hunks[prev]) && prev_range == range).then_some(prev)
		});
		if let Some(prev) = exact {
			coalesced = true;
			dropped.push(prev);
			owner.retain(|_, value| *value != prev);
			for l in &lines {
				owner.insert(*l, h);
			}
			continue;
		}
		let first = lines
			.iter()
			.find(|l| owner.contains_key(l))
			.copied()
			.expect("overlap found");
		let prior = previous
			.map_or_else(|| "an earlier line".to_string(), |prev| hunk_lines[prev].to_string());
		return OverlapOutcome::Rejected { hunk: h, first, prior };
	}
	OverlapOutcome::Clean { coalesced, dropped_hunks: dropped }
}

/// S1: the outcome matches the documented overlap decision — either the
/// documented rejection text, or a clean parse.
///
/// S2: the section path and tag round-trip from the header.
/// S3: warnings are exactly the documented ones (the coalesce warning, or
/// none).
/// S4: the lowered edits equal the documented contract (minus dropped
/// hunks) exactly.
pub fn check_parse_lowering(
	actual: &ParsedActual,
	hunks: &[HunkSpec],
	hunk_lines: &[u32],
	expected: &[Edit],
) {
	let (coalesced, dropped_hunks) = match overlap_outcome(hunks, hunk_lines) {
		OverlapOutcome::Rejected { hunk, first, prior } => {
			let want = format!(
				"line {}: anchor line {first} is already targeted by another hunk on line {prior}. \
				 Issue ONE hunk per range; payload is only the final desired content, never a \
				 before/after pair.",
				hunk_lines[hunk]
			);
			assert_eq!(
				actual.parse_error.as_deref(),
				Some(want.as_str()),
				"H3-S1: overlap rejection text diverges from the documented message"
			);
			return;
		},
		OverlapOutcome::Clean { coalesced, dropped_hunks } => {
			assert!(
				actual.parse_error.is_none(),
				"H3-S1: strict grammar input must parse: {:?}",
				actual.parse_error
			);
			(coalesced, dropped_hunks)
		},
	};
	assert_eq!(actual.path, "f.txt", "H3-S2: section path must round-trip (got {:?})", actual.path);
	assert_eq!(
		actual.tag.as_deref(),
		Some("0000"),
		"H3-S2: section tag must round-trip (got {:?})",
		actual.tag
	);
	let want_warnings = if coalesced {
		vec![pi_edit::modes::hashline::messages::REPLACE_PAIR_COALESCED_WARNING.to_string()]
	} else {
		Vec::new()
	};
	assert_eq!(
		actual.warnings, want_warnings,
		"H3-S3: warnings diverge from the documented overlap outcome"
	);
	let want_edits: Vec<Edit> = if dropped_hunks.is_empty() {
		expected.to_vec()
	} else {
		// Dropped hunks lose every edit they contributed; expected was
		// assembled in hunk order, so re-slice by per-hunk edit counts.
		let mut rebuilt = Vec::new();
		let mut cursor = 0usize;
		for (h, hunk) in hunks.iter().enumerate() {
			let count = edit_count_for(hunk);
			if !dropped_hunks.contains(&h) {
				rebuilt.extend_from_slice(&expected[cursor..cursor + count]);
			}
			cursor += count;
		}
		rebuilt
	};
	assert_eq!(
		actual.edits, want_edits,
		"H3-S4: lowered edits diverge from the documented strict grammar contract"
	);
}

/// How many lowered edits one hunk contributes.
fn edit_count_for(hunk: &HunkSpec) -> usize {
	match hunk {
		HunkSpec::Replace { a, b, payload } => payload.len() + (b - a + 1) as usize,
		HunkSpec::InsertBefore { at: _, payload }
		| HunkSpec::InsertAfter { at: _, payload }
		| HunkSpec::InsertEof { payload } => payload.len(),
		HunkSpec::Cut { a, b } => 1 + (b - a + 1) as usize,
	}
}

// ---------------------------------------------------------------------------
// H4 — multi-anchor application = simultaneous original-numbering semantics
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub enum Op {
	Delete { at: u32 },
	InsertBefore { at: u32, text: String },
	InsertAfter { at: u32, text: String },
}

/// The documented simultaneous semantics: every anchor is interpreted
/// against the ORIGINAL numbering, all at once.
///
/// An insert before line N lands in the gap above N regardless of what
/// other anchors did; a delete removes exactly the original line N.
pub fn simultaneous_oracle(lines: &[String], ops: &[Op]) -> String {
	let mut out = Vec::new();
	for (i, line) in lines.iter().enumerate() {
		let n = (i + 1) as u32;
		for op in ops {
			if let Op::InsertBefore { at, text } = op
				&& *at == n
			{
				out.push(text.clone());
			}
		}
		if !ops
			.iter()
			.any(|op| matches!(op, Op::Delete { at } if *at == n))
		{
			out.push(line.clone());
		}
		for op in ops {
			if let Op::InsertAfter { at, text } = op
				&& *at == n
			{
				out.push(text.clone());
			}
		}
	}
	out.join("\n")
}

/// S1: the pure seam emits no warnings on the inert domain.
/// S2: the result equals the simultaneous original-numbering semantics.
pub fn check_multi_anchor(result: &str, warnings: &[String], lines: &[String], ops: &[Op]) {
	assert!(warnings.is_empty(), "H4-S1: apply emitted warnings on the inert domain: {warnings:?}");
	assert_eq!(
		result,
		&simultaneous_oracle(lines, ops),
		"H4-S2: multi-anchor apply diverges from the simultaneous original-numbering semantics"
	);
}

/// Build the Edit list for ops, in op order (the property-facing lowering).
pub fn ops_to_edits(ops: &[Op]) -> Vec<Edit> {
	ops.iter()
		.enumerate()
		.map(|(i, op)| match op {
			Op::Delete { at } => Edit::Delete {
				anchor:        Anchor { line: *at },
				line_num:      1,
				index:         i as u32,
				old_assertion: None,
			},
			Op::InsertBefore { at, text } => Edit::Insert {
				cursor:      Cursor::BeforeAnchor(Anchor { line: *at }),
				text:        text.clone(),
				line_num:    1,
				index:       i as u32,
				replacement: false,
				block_start: None,
			},
			Op::InsertAfter { at, text } => Edit::Insert {
				cursor:      Cursor::AfterAnchor(Anchor { line: *at }),
				text:        text.clone(),
				line_num:    1,
				index:       i as u32,
				replacement: false,
				block_start: None,
			},
		})
		.collect()
}
