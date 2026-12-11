//! Dual-recognizer language probe: which lines to probe, running both recognizers on them,
//! and reading the rest of the page with the recognizer the probe chose.

use std::sync::atomic::AtomicBool;

use image::RgbImage;

use crate::assign::LineQuad;
use crate::engine::{LanguageChoice, ModelSessions, RecognizeError};
use crate::language::{
    ProbeDecision, ProbeSample, RecLineOutput, RecognizerFamily, decide_from_probes,
    forced_decision, has_native_script_evidence,
};
use crate::layout::LayoutRegion;
use crate::onnx_ops::{DualProbeBatch, run_dual_probe, run_rec_lines};

/// Number of lines probed in pass 1 with both recognizers (1 single ONNX batch of 6).
pub const MAX_PROBE_LINES: usize = 6;

/// Number of additional lines probed in pass 2 if pass 1 saw only digits/Latin.
pub const FALLBACK_PROBE_LINES: usize = 6;

/// Selects up to `max_probes` line indices spread across the page for dual-model probing.
pub fn select_probe_indices(
    lines: &[LineQuad],
    assignments: &[Option<usize>],
    regions: &[LayoutRegion],
    max_probes: usize,
) -> Vec<usize> {
    if lines.is_empty() || max_probes == 0 {
        return Vec::new();
    }
    let mut eligible: Vec<(usize, f32)> = lines
        .iter()
        .enumerate()
        .filter(|&(idx, line)| {
            is_readable_line(idx, assignments, regions)
                && line.width() >= 48.0
                && line.width() / line.height().max(1.0) >= 2.0
        })
        .map(|(idx, line)| (idx, line.width()))
        .collect();
    if eligible.is_empty() {
        eligible = lines
            .iter()
            .enumerate()
            .filter(|&(idx, _)| is_readable_line(idx, assignments, regions))
            .map(|(idx, line)| (idx, line.width()))
            .collect();
    }
    if eligible.len() <= max_probes {
        return eligible.into_iter().map(|(idx, _)| idx).collect();
    }
    let total = eligible.len();
    (0..max_probes)
        .filter_map(|slot| {
            let start = (slot * total) / max_probes;
            let end = (((slot + 1) * total) / max_probes)
                .max(start + 1)
                .min(total);
            eligible[start..end]
                .iter()
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .map(|&(idx, _)| idx)
        })
        .collect()
}

/// Selects up to `max_probes` additional lines (not in `already_probed`) when pass 1
/// contained only digits/Latin, preferring top-of-page headers and left-side stub labels.
pub fn select_fallback_probe_indices(
    lines: &[LineQuad],
    assignments: &[Option<usize>],
    regions: &[LayoutRegion],
    already_probed: &[usize],
    max_probes: usize,
) -> Vec<usize> {
    if lines.is_empty() || max_probes == 0 {
        return Vec::new();
    }
    let mut cands: Vec<(usize, f32, f32)> = lines
        .iter()
        .enumerate()
        .filter(|&(idx, line)| {
            !already_probed.contains(&idx)
                && is_readable_line(idx, assignments, regions)
                && line.width() >= 24.0
        })
        .map(|(idx, line)| {
            let [x1, y1, _, _] = line.aabb();
            (idx, y1, x1)
        })
        .collect();
    let mut picked = Vec::with_capacity(max_probes);
    cands.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.2.total_cmp(&b.2)));
    picked.extend(cands.iter().take(max_probes / 2).map(|&(idx, _, _)| idx));
    cands.sort_by(|a, b| a.2.total_cmp(&b.2).then_with(|| a.1.total_cmp(&b.1)));
    for &(idx, _, _) in &cands {
        if picked.len() >= max_probes {
            break;
        }
        if !picked.contains(&idx) {
            picked.push(idx);
        }
    }
    picked
}

/// Whether a line is read at all, and so may be probed: on a page without layout regions
/// every line; otherwise a line assigned to a region that is neither a skipped graphic nor
/// vertical.
pub(crate) fn is_readable_line(
    idx: usize,
    assignments: &[Option<usize>],
    regions: &[LayoutRegion],
) -> bool {
    if regions.is_empty() {
        return true;
    }
    assignments
        .get(idx)
        .copied()
        .flatten()
        .and_then(|reg_idx| regions.get(reg_idx))
        .is_some_and(|reg| !reg.is_vertical() && !reg.is_skipped_image())
}

/// The page and its detected lines, as the probe and the recognizers read them.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PageLines<'page> {
    pub(crate) image: &'page RgbImage,
    pub(crate) lines: &'page [LineQuad],
    pub(crate) assignments: &'page [Option<usize>],
    pub(crate) regions: &'page [LayoutRegion],
}

impl PageLines<'_> {
    fn quads(&self, indices: &[usize]) -> Vec<LineQuad> {
        indices.iter().map(|&idx| self.lines[idx]).collect()
    }
}

pub(crate) struct ProbeRun {
    pub(crate) decision: ProbeDecision,
    pub(crate) samples: Vec<ProbeSample>,
    pub(crate) line_outputs: Vec<Option<RecLineOutput>>,
}

pub(crate) fn probe_and_seed(
    sessions: &mut ModelSessions,
    page: PageLines<'_>,
    choice: LanguageChoice,
    cancelled: &AtomicBool,
) -> Result<ProbeRun, RecognizeError> {
    let mut probe_indices: Vec<usize> =
        select_probe_indices(page.lines, page.assignments, page.regions, MAX_PROBE_LINES);
    let mut batch: DualProbeBatch = run_dual_probe(
        &mut sessions.rec_ko,
        &sessions.dec_ko,
        &mut sessions.rec_cjk,
        &sessions.dec_cjk,
        page.image,
        &page.quads(&probe_indices),
        cancelled,
    )?;
    if !has_native_script_evidence(&batch.samples) {
        let extra: Vec<usize> = select_fallback_probe_indices(
            page.lines,
            page.assignments,
            page.regions,
            &probe_indices,
            FALLBACK_PROBE_LINES,
        );
        if !extra.is_empty() {
            let more = run_dual_probe(
                &mut sessions.rec_ko,
                &sessions.dec_ko,
                &mut sessions.rec_cjk,
                &sessions.dec_cjk,
                page.image,
                &page.quads(&extra),
                cancelled,
            )?;
            probe_indices.extend(extra);
            batch.ko.extend(more.ko);
            batch.cjk.extend(more.cjk);
            batch.samples.extend(more.samples);
        }
    }
    let decision = match choice {
        LanguageChoice::Detect(hint) => decide_from_probes(&batch.samples, hint),
        LanguageChoice::Forced(code) => forced_decision(code),
    };
    let mut line_outputs: Vec<Option<RecLineOutput>> = vec![None; page.lines.len()];
    let chosen = match decision.family {
        RecognizerFamily::Korean => batch.ko,
        RecognizerFamily::CjkLatin => batch.cjk,
    };
    for (&idx, output) in probe_indices.iter().zip(chosen) {
        line_outputs[idx] = Some(output);
    }
    Ok(ProbeRun {
        decision,
        samples: batch.samples,
        line_outputs,
    })
}

/// Reads every readable line the probe did not, with the recognizer it chose.
pub(crate) fn recognize_remaining(
    sessions: &mut ModelSessions,
    family: RecognizerFamily,
    page: PageLines<'_>,
    line_outputs: &mut [Option<RecLineOutput>],
    cancelled: &AtomicBool,
) -> Result<(), RecognizeError> {
    let indices: Vec<usize> = (0..page.lines.len())
        .filter(|&idx| {
            line_outputs[idx].is_none() && is_readable_line(idx, page.assignments, page.regions)
        })
        .collect();
    let quads = page.quads(&indices);
    let out = match family {
        RecognizerFamily::Korean => run_rec_lines(
            &mut sessions.rec_ko,
            &sessions.dec_ko,
            page.image,
            &quads,
            cancelled,
        )?,
        RecognizerFamily::CjkLatin => run_rec_lines(
            &mut sessions.rec_cjk,
            &sessions.dec_cjk,
            page.image,
            &quads,
            cancelled,
        )?,
    };
    for (idx, output) in indices.into_iter().zip(out) {
        line_outputs[idx] = Some(output);
    }
    Ok(())
}
