//! The calls of a turn: the chunks of the sources it took, sent
//! [`MAX_INPUTS`] at a time, one source's after another's.
//!
//! Past the turn's time no source is begun, but the one begun goes on to its end, each
//! of its calls in its own time ([`overrun`]): a source whose calls take longer than
//! a turn is embedded all the same, never begun again from its first chunk each turn.
//! Before each call the turn's route is asked again: where it is no longer the one the
//! turn began with (the plan took the capability away, the settings changed), nothing
//! more is sent, and nothing that was answered is kept.
//!
//! A call that fails for what was sent is made again for each of its sources alone, so
//! that one source's text fails no other; a call of one source's chunks alone is not
//! made again, as it would be the same call. A refusal of what was sent (a 400, 413 or
//! 422) may be of the text (longer than the provider takes) or of the provider (a model
//! it does not serve): where another source of the turn is answered, those refused
//! alone are of their text, and counted; where none is, it is the provider's, and the
//! turn stops, but the first source refused is counted all the same, so that a text the
//! provider refuses whatever is sent moves on to the dead letter rather than holding the
//! queue.

use std::future::Future;
use std::pin::Pin;
use std::time::{Duration, Instant};

use fvoci_model::search::embedding::{Chunk, Embedding, MAX_CHUNKS, ModelId, chunks};
use fvoci_store::embeddings::TakenJob;

use super::Embedder;
use super::call::{Blame, Failure, MAX_INPUTS, Target};

/// The most calls a turn makes from the one in flight at its time on: that call (1), the
/// calls of each of its sources alone where it fails (up to [`MAX_INPUTS`]), and every
/// remaining call of a [`MAX_CHUNKS`]-chunk source begun with one chunk in it. Those are
/// of that source alone, and a call of one source alone is never made again.
pub(super) const OVERRUN_CALLS: usize =
    1 + MAX_INPUTS + MAX_CHUNKS.saturating_sub(1).div_ceil(MAX_INPUTS);

/// How long past the turn's time a source begun may go on: [`OVERRUN_CALLS`] calls,
/// each in the target's own time.
pub(super) fn overrun(target: &Target<'_>) -> Duration {
    let calls = u32::try_from(OVERRUN_CALLS).unwrap_or(u32::MAX);
    target.timeout().saturating_mul(calls)
}

/// What became of each taken source in a turn.
#[derive(Debug)]
pub(super) enum Embedded {
    /// Its vectors, one for each of its chunks in order.
    Vectors(Vec<Embedding>),
    /// Its text failed.
    Failed(Failure),
    /// It was not embedded: the provider failed, or the turn's time was up.
    Left,
}

/// What the calls of a turn came to, as they are made.
struct Calls {
    /// The vectors of each source so far.
    vectors: Vec<Vec<Embedding>>,
    /// The failure of each source's text.
    failed: Vec<Option<Failure>>,
    /// The sources refused alone for what was sent, in the order asked.
    doubtful: Vec<(usize, Failure)>,
    /// Whether a call of the turn was answered.
    answered: bool,
    /// Why the provider stopped, if it did.
    stopped: Option<Failure>,
    /// The sources of which a chunk was sent.
    begun: Vec<bool>,
    /// Whether the turn's route changed under it.
    revoked: bool,
}

impl Calls {
    fn new(sources: usize) -> Self {
        Self {
            vectors: (0..sources).map(|_| Vec::new()).collect(),
            failed: vec![None; sources],
            doubtful: Vec::new(),
            answered: false,
            stopped: None,
            begun: vec![false; sources],
            revoked: false,
        }
    }

    /// Whether `source` is still to be asked: no failure of it is known.
    fn open(&self, source: usize) -> bool {
        self.failed[source].is_none() && !self.doubtful.iter().any(|(of, _)| *of == source)
    }

    /// Keeps `failure` of a call of `source`'s chunks alone; whether the turn goes on.
    fn failed_alone(&mut self, source: usize, failure: Failure) -> bool {
        match failure.blame() {
            Blame::Provider => {
                self.stopped = Some(failure);
                false
            }
            Blame::Text => {
                self.failed[source] = Some(failure);
                true
            }
            Blame::Either => {
                self.doubtful.push((source, failure));
                true
            }
        }
    }

    /// What became of each source of `chunked`, as the module says, and why the provider
    /// stopped.
    fn settle(mut self, chunked: &[Vec<Chunk>]) -> (Vec<Embedded>, Option<Failure>) {
        if self.revoked {
            return (chunked.iter().map(|_| Embedded::Left).collect(), None);
        }
        if self.answered {
            for (source, failure) in self.doubtful {
                self.failed[source] = Some(failure);
            }
        } else if let Some((source, failure)) = self.doubtful.into_iter().next() {
            self.stopped.get_or_insert_with(|| failure.clone());
            self.failed[source] = Some(failure);
        }
        let each = chunked
            .iter()
            .zip(self.vectors)
            .zip(self.failed)
            .map(|((chunks, vectors), failed)| match failed {
                Some(failure) => Embedded::Failed(failure),
                None if vectors.len() == chunks.len() => Embedded::Vectors(vectors),
                None => Embedded::Left,
            })
            .collect();
        (each, self.stopped)
    }
}

/// Whether a turn may still send: its route is still the organization's.
pub(super) trait Still: Sync {
    /// Asks it now.
    fn still(&self) -> Pin<Box<dyn Future<Output = bool> + Send + '_>>;
}

/// How a turn asks: whom, by when, and whether it still may.
struct Sending<'a, 't, S> {
    embedder: &'a Embedder,
    target: &'a Target<'t>,
    /// Past it, nothing is asked.
    last: Instant,
    /// Whether the route is still the turn's.
    still: &'a S,
}

impl<S: Still> Sending<'_, '_, S> {
    /// The vectors of `texts`; `None` where the turn may ask no more: its time is up,
    /// or its route changed (`calls` says so).
    async fn ask(
        &self,
        calls: &mut Calls,
        texts: &[&str],
    ) -> Option<Result<Vec<Embedding>, Failure>> {
        if Instant::now() >= self.last {
            return None;
        }
        if !self.still.still().await {
            calls.revoked = true;
            return None;
        }
        Some(
            self.embedder
                .embed_index(self.target, texts, self.last)
                .await,
        )
    }
}

/// The vectors of `jobs`' chunks from `target`, as the module says: no source begun
/// past `by`, nothing asked once `still` says no. And why the provider stopped, if it
/// did.
pub(super) async fn embed_jobs(
    embedder: &Embedder,
    target: &Target<'_>,
    model: &ModelId,
    jobs: &[TakenJob],
    by: Instant,
    still: &impl Still,
) -> (Vec<Embedded>, Option<Failure>) {
    let unit = model.token_unit();
    let chunked: Vec<Vec<Chunk>> = jobs.iter().map(|job| chunks(&job.text, unit)).collect();
    let flat: Vec<(usize, &str)> = chunked
        .iter()
        .enumerate()
        .flat_map(|(job, chunks)| chunks.iter().map(move |chunk| (job, chunk.as_str())))
        .collect();
    let sending = Sending {
        embedder,
        target,
        last: by + overrun(target),
        still,
    };
    let mut calls = Calls::new(jobs.len());
    for batch in flat.chunks(MAX_INPUTS) {
        // Past the turn's time only a source begun goes on: one at most, its chunks
        // next to each other, so that a batch with none of it ends the turn.
        let late = Instant::now() >= by;
        let live: Vec<(usize, &str)> = batch
            .iter()
            .copied()
            .filter(|(job, _)| calls.open(*job) && (!late || calls.begun[*job]))
            .collect();
        if live.is_empty() {
            if late {
                break;
            }
            continue;
        }
        for (job, _) in &live {
            calls.begun[*job] = true;
        }
        let texts: Vec<&str> = live.iter().map(|(_, text)| *text).collect();
        let Some(answer) = sending.ask(&mut calls, &texts).await else {
            break;
        };
        match answer {
            Ok(got) => {
                calls.answered = true;
                for ((job, _), vector) in live.iter().zip(got) {
                    calls.vectors[*job].push(vector);
                }
            }
            Err(failure) if failure.blame() == Blame::Provider => {
                calls.stopped = Some(failure);
                break;
            }
            Err(failure) => {
                if !each_alone(&sending, &live, failure, &mut calls).await {
                    break;
                }
            }
        }
    }
    if calls.answered && !calls.revoked && !still.still().await {
        calls.revoked = true;
    }
    calls.settle(&chunked)
}

/// Asks again for the chunks of `live` of each of its sources alone, after a call of
/// them all failed for what was sent with `failure`; whether the turn goes on. Where
/// they are of one source, `failure` is that source's.
async fn each_alone<S: Still>(
    sending: &Sending<'_, '_, S>,
    live: &[(usize, &str)],
    failure: Failure,
    calls: &mut Calls,
) -> bool {
    let mut sources: Vec<usize> = live.iter().map(|(job, _)| *job).collect();
    sources.dedup();
    if let &[source] = sources.as_slice() {
        return calls.failed_alone(source, failure);
    }
    for source in sources {
        let alone: Vec<&str> = live
            .iter()
            .filter(|(of, _)| *of == source)
            .map(|(_, text)| *text)
            .collect();
        let Some(answer) = sending.ask(calls, &alone).await else {
            return false;
        };
        match answer {
            Ok(got) => {
                calls.answered = true;
                calls.vectors[source].extend(got);
            }
            Err(failure) => {
                if !calls.failed_alone(source, failure) {
                    return false;
                }
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use fvoci_model::search::embedding::TokenUnit;

    use super::*;

    fn one_chunk_each(sources: usize) -> Vec<Vec<Chunk>> {
        (0..sources)
            .map(|_| chunks("a word", TokenUnit::Char))
            .collect()
    }

    fn said(each: &[Embedded]) -> Vec<&'static str> {
        each.iter()
            .map(|what| match what {
                Embedded::Vectors(_) => "vectors",
                Embedded::Failed(_) => "failed",
                Embedded::Left => "left",
            })
            .collect()
    }

    #[test]
    fn a_refusal_is_the_texts_where_another_is_answered_else_the_providers_its_first_counted() {
        let refused = Failure::Status(400);
        let mut calls = Calls::new(3);
        calls.answered = true;
        calls.vectors[1].push(Embedding::parse(&[1.0; 1024]).expect("a vector"));
        calls.doubtful = vec![(0, refused.clone()), (2, Failure::Status(413))];
        assert!(!calls.open(0) && calls.open(1));
        let (each, stopped) = calls.settle(&one_chunk_each(3));
        assert_eq!(said(&each), ["failed", "vectors", "failed"]);
        assert_eq!(stopped, None);

        let mut calls = Calls::new(3);
        calls.doubtful = vec![(1, refused.clone()), (2, refused.clone())];
        let (each, stopped) = calls.settle(&one_chunk_each(3));
        assert_eq!(said(&each), ["left", "failed", "left"]);
        assert_eq!(stopped, Some(refused.clone()));

        // Stopped by the provider before: that is why, and the first refused counts.
        let mut calls = Calls::new(2);
        calls.doubtful = vec![(0, refused)];
        calls.stopped = Some(Failure::Status(503));
        let (each, stopped) = calls.settle(&one_chunk_each(2));
        assert_eq!(said(&each), ["failed", "left"]);
        assert_eq!(stopped, Some(Failure::Status(503)));
    }

    #[test]
    fn a_failure_is_the_providers_the_texts_or_either_by_what_it_is() {
        use super::super::codec::Undecoded;
        use fvoci_model::search::embedding::VectorRefusal;
        for either in [400, 413, 422] {
            assert_eq!(Failure::Status(either).blame(), Blame::Either, "{either}");
        }
        for providers in [
            Failure::Status(401),
            Failure::Status(404),
            Failure::Status(429),
            Failure::Status(503),
            Failure::Timeout,
            Failure::Network,
            Failure::RefusedAddress,
            Failure::TooLarge,
            Failure::Undecoded(Undecoded::Count),
            Failure::Undecoded(Undecoded::Vector(VectorRefusal::Dimensions(768))),
        ] {
            assert_eq!(providers.blame(), Blame::Provider, "{providers:?}");
        }
        for texts in [
            Failure::TooMuchAsked,
            Failure::Undecoded(Undecoded::Vector(VectorRefusal::Zero)),
        ] {
            assert_eq!(texts.blame(), Blame::Text, "{texts:?}");
        }
    }
}
