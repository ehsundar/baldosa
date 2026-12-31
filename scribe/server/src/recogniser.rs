//! From sound to words (scribe/docs/scribe.md §3). An [`Engine`] runs on a thread of its own for as long as a device
//! is listened to, and holds everything that knows the sound: nothing here writes it anywhere or logs it.

use std::{
    collections::VecDeque,
    path::Path,
    sync::mpsc::{Receiver, RecvTimeoutError},
    time::{Duration, Instant},
};

use tinyasr::{Event, Models, Options, Session, Word, lid};
use tokio::sync::oneshot;

use crate::{
    config::Listening,
    models,
    sound::{HEARD_RATE, Resampler},
};

/// The languages of the model, and so of Scribe.
pub const LANGUAGES: [&str; 2] = ["en", "fa"];

/// Time without words, after which what was heard before can be forgotten: words appear a moment after they are said.
const LATE_MS: i64 = 3_000;
/// Two pieces belong together if the second starts this close to where the first ended.
const TOGETHER_MS: i64 = 500;
/// Speech that says something about its language, and the least there may be when no more comes.
const TELLING: usize = HEARD_RATE * 3 / 2;
const TELLING_AT_END: usize = HEARD_RATE / 2;
/// Kept of a sentence to hear it again in another language.
const LONGEST: usize = HEARD_RATE * 30;

/// One piece of a device's sound.
#[derive(Debug, Clone)]
pub struct Piece {
    pub seq: u64,
    /// When it begins, in milliseconds since 1970.
    pub at: i64,
    /// µ-law (`src/sound.rs`).
    pub sound: Vec<u8>,
    /// Nothing before it belongs to it, and what was said until this moment is written down already.
    pub fresh: Option<i64>,
    /// A silence follows, for which nothing is sent.
    pub end: bool,
}

/// A sentence or two that will not change any more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    /// Milliseconds since 1970.
    pub started_at: i64,
    pub ended_at: i64,
    pub lang: String,
    pub text: String,
}

/// What a piece has led to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Heard {
    pub said: Vec<Said>,
    /// Words after them that may still change.
    pub open: String,
    pub lang: String,
    /// The device can forget this piece and those before it.
    pub kept: u64,
}

pub struct Job {
    pub piece: Piece,
    pub answer: oneshot::Sender<Heard>,
}

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct EngineError(pub String);

/// Hears one device. The tests have one that needs no models.
pub trait Engine: Send + Sync + 'static {
    /// Whether it could start.
    fn ready(&self) -> bool;
    /// Answers jobs until the sender is gone or none has come for a while.
    fn run(&self, jobs: Receiver<Job>) -> Result<(), EngineError>;
}

/// The real one: TinyASR with the models in `[models] dir`.
pub struct TinyAsr {
    pub dir: std::path::PathBuf,
    pub settings: Listening,
}

impl Engine for TinyAsr {
    fn ready(&self) -> bool {
        models::are_there(&self.dir)
    }

    fn run(&self, jobs: Receiver<Job>) -> Result<(), EngineError> {
        let (asr, lid) = load(&self.dir)?;
        let mut ear = Ear::new(&asr, &lid, &self.settings);
        loop {
            match jobs.recv_timeout(Duration::from_secs(self.settings.idle_secs)) {
                Ok(job) => {
                    let heard = ear.hear(job.piece)?;
                    // Nobody waits any more: the device sends the piece again.
                    let _ = job.answer.send(heard);
                }
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => return Ok(()),
            }
        }
    }
}

fn load(dir: &Path) -> Result<(Models, lid::Model), EngineError> {
    let error = |e: &str| EngineError(format!("loading the speech models: {e}"));
    let vad = dir.join(models::VAD.name);
    let asr = Models::load_file(dir.join(models::ASR.name), &vad).map_err(error)?;
    let mut lid = lid::Model::from_file(dir.join(models::LID.name)).map_err(error)?;
    let vad = std::fs::read(&vad).map_err(|e| error(&e.to_string()))?;
    lid.set_vad(&vad).map_err(error)?;
    Ok((asr, lid))
}

/// Listens to one device. TinyASR hears one language at a time and must be told which. So Scribe goes on in the last
/// one, compares early in every sentence, and hears the sentence again if it was another.
struct Ear<'m> {
    asr: &'m Models,
    lid: &'m lid::Model,
    settings: &'m Listening,
    lang: &'static str,
    resampler: Resampler,
    stretch: Option<Stretch<'m>>,
    /// Pieces the device still has, with the time each ends.
    pieces: VecDeque<(u64, i64)>,
    kept: u64,
    /// Written down already.
    said_until: i64,
}

/// Sound without a gap.
struct Stretch<'m> {
    session: Session<'m>,
    /// When the session's first sample was, in milliseconds since 1970.
    origin: i64,
    /// Where the next piece should start.
    next_at: i64,
    /// The sound after the last sentence, which starts at sample `since` of the session.
    sentence: Vec<f32>,
    since: usize,
    /// How often the language of this sentence was compared.
    compared: usize,
    open: String,
}

fn ms(samples: usize) -> i64 {
    i64::try_from(samples * 1_000 / HEARD_RATE).unwrap_or(i64::MAX)
}

/// `seconds` into a session that began at `origin`.
#[allow(clippy::cast_possible_truncation)] // one session is hours at most
fn moment(origin: i64, seconds: f32) -> i64 {
    origin + (f64::from(seconds) * 1_000.0) as i64
}

/// Without the words that were written down before the device had to start again.
fn unwritten(words: &[Word], origin: i64, said_until: i64) -> Vec<&Word> {
    words
        .iter()
        .filter(|w| moment(origin, w.end) > said_until)
        .collect()
}

fn join<'w>(words: impl IntoIterator<Item = &'w Word>) -> String {
    let mut text = String::new();
    for w in words {
        if !text.is_empty() && !w.join {
            text.push(' ');
        }
        text.push_str(&w.text);
    }
    text.trim().to_owned()
}

impl<'m> Ear<'m> {
    fn new(asr: &'m Models, lid: &'m lid::Model, settings: &'m Listening) -> Self {
        let lang = LANGUAGES
            .into_iter()
            .find(|l| *l == settings.language)
            .unwrap_or(LANGUAGES[0]);
        Self {
            asr,
            lid,
            settings,
            lang,
            resampler: Resampler::default(),
            stretch: None,
            pieces: VecDeque::new(),
            kept: 0,
            said_until: i64::MIN,
        }
    }

    fn session(&self, lang: &str) -> Result<Session<'m>, EngineError> {
        let start = Instant::now();
        let options = Options {
            clock: Some(Box::new(move || start.elapsed().as_secs_f64())),
            beam: self.settings.beam,
            low_cpu: true,
            ..Options::default()
        };
        Session::new(self.asr, lang, options).map_err(EngineError)
    }

    fn hear(&mut self, piece: Piece) -> Result<Heard, EngineError> {
        let mut said = Vec::new();
        if let Some(until) = piece.fresh {
            self.finish(&mut said);
            self.pieces.clear();
            self.kept = piece.seq.saturating_sub(1);
            self.said_until = until;
        } else if self
            .stretch
            .as_ref()
            .is_some_and(|s| (s.next_at - piece.at).abs() > TOGETHER_MS)
        {
            self.finish(&mut said);
        }
        let mut stretch = match self.stretch.take() {
            Some(s) => s,
            None => Stretch {
                session: self.session(self.lang)?,
                origin: piece.at,
                next_at: piece.at,
                sentence: Vec::new(),
                since: 0,
                compared: 0,
                open: String::new(),
            },
        };
        let length = i64::try_from(piece.sound.len() * 1_000 / crate::sound::RATE).unwrap_or(0);
        stretch.next_at += length;
        self.pieces.push_back((piece.seq, stretch.next_at));
        let sound = self.resampler.push(&piece.sound);
        stretch.sentence.extend_from_slice(&sound);
        let events = stretch.session.push(&sound);
        self.take(&mut stretch, events, &mut said);
        self.compare(&mut stretch, piece.end, &mut said)?;
        // A long silence, or a noise without words: only its end can still become a sentence
        if stretch.open.is_empty() && stretch.sentence.len() > LONGEST {
            let old = stretch.sentence.len() - LONGEST / 2;
            stretch.sentence.drain(..old);
            stretch.since += old;
            stretch.compared = 0;
        }
        let done_until = if stretch.open.is_empty() {
            stretch.next_at - LATE_MS
        } else {
            stretch.origin + ms(stretch.since)
        };
        let next_at = stretch.next_at;
        let open = stretch.open.clone();
        self.stretch = Some(stretch);
        let (open, done_until) = if piece.end {
            self.finish(&mut said);
            (String::new(), next_at)
        } else {
            (open, done_until)
        };
        while let Some((seq, end)) = self.pieces.front().copied()
            && end <= done_until
        {
            self.kept = seq;
            self.pieces.pop_front();
        }
        Ok(Heard {
            said,
            open,
            lang: self.lang.to_owned(),
            kept: self.kept,
        })
    }

    /// The silence after a stretch, or another beginning.
    fn finish(&mut self, said: &mut Vec<Said>) {
        let rest = self.resampler.finish();
        if let Some(mut stretch) = self.stretch.take() {
            let mut events = stretch.session.push(&rest);
            events.extend(stretch.session.finish());
            self.take(&mut stretch, events, said);
        }
    }

    fn take(&self, stretch: &mut Stretch<'m>, events: Vec<Event>, said: &mut Vec<Said>) {
        for event in events {
            match event {
                Event::Commit(words) | Event::Replace(words) => {
                    self.write_down(stretch, &words, said);
                }
                Event::Partial { open, tail } => stretch.open = join(open.iter().chain(&tail)),
                Event::Eou { .. } => {}
            }
        }
    }

    fn write_down(&self, stretch: &mut Stretch<'m>, words: &[Word], said: &mut Vec<Said>) {
        let at = |seconds: f32| moment(stretch.origin, seconds);
        let new = unwritten(words, stretch.origin, self.said_until);
        if let (Some(first), Some(last)) = (new.first(), new.last()) {
            let text = join(new.iter().copied());
            if !text.is_empty() {
                said.push(Said {
                    started_at: at(first.start),
                    ended_at: at(last.end).max(at(first.start)),
                    lang: self.lang.to_owned(),
                    text,
                });
            }
        }
        if let Some(last) = words.last() {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let end = (f64::from(last.end.max(0.0)) * HEARD_RATE as f64) as usize;
            let old = end
                .saturating_sub(stretch.since)
                .min(stretch.sentence.len());
            stretch.sentence.drain(..old);
            stretch.since += old;
            stretch.compared = 0;
            stretch.open.clear();
        }
    }

    /// Is this sentence in another language than the last one? `end`: nothing more of it will come.
    fn compare(
        &mut self,
        stretch: &mut Stretch<'m>,
        end: bool,
        said: &mut Vec<Said>,
    ) -> Result<(), EngineError> {
        let due = self.settings.switch_after_secs.get(stretch.compared);
        let due = due.is_some_and(|s| stretch.sentence.len() >= *s as usize * HEARD_RATE);
        if !(due || end && stretch.compared == 0) {
            return Ok(());
        }
        let least = if end { TELLING_AT_END } else { TELLING };
        let Some(speech) = self
            .lid
            .speech(&stretch.sentence)
            .filter(|s| s.len() >= least)
        else {
            return Ok(());
        };
        stretch.compared += 1;
        let likely = self.lid.predict(&speech, lid::Mode::Fast);
        let of = |lang: &str| {
            let i = self.lid.languages().iter().position(|l| l == lang);
            i.and_then(|i| likely.get(i)).copied().unwrap_or(0.0)
        };
        let now = of(self.lang);
        let Some(other) = LANGUAGES
            .into_iter()
            .filter(|l| *l != self.lang && of(l) > now * self.settings.switch_ratio)
            .max_by(|a, b| of(a).total_cmp(&of(b)))
        else {
            return Ok(());
        };
        self.lang = other;
        let compared = stretch.compared;
        stretch.origin += ms(stretch.since);
        stretch.since = 0;
        stretch.open.clear();
        stretch.session = self.session(other)?;
        let events = stretch.session.push(&stretch.sentence);
        self.take(stretch, events, said);
        // Unless it has gone on to the next sentence meanwhile
        if stretch.since == 0 {
            stretch.compared = compared;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    #[test]
    fn words_that_are_written_down_are_left_out() {
        let word = |text: &str, start: f32| Word {
            text: text.into(),
            start,
            end: start + 0.3,
            join: false,
        };
        let words = [word("Good", 0.0), word("morning.", 0.4), word("Shall", 1.2)];
        let left = |until| join(unwritten(&words, 1_000, until));
        assert_eq!(left(i64::MIN), "Good morning. Shall");
        // Until the end of "morning."
        assert_eq!(left(1_700), "Shall");
        assert_eq!(left(9_000), "");
    }

    fn wav(name: &str) -> Vec<u8> {
        let dir = std::env::var("SCRIBE_SOUNDS").unwrap();
        std::fs::read(Path::new(&dir).join(name)).unwrap()
    }

    /// Real speech through the real models, which are not in the repository: `just run scribe models`, then
    /// `SCRIBE_SOUNDS=<folder> cargo test -p scribe -- --ignored`, with `en.ulaw` and `fa.ulaw` as devices send them.
    #[test]
    #[ignore = "needs the models and recordings"]
    fn two_languages_one_after_the_other() {
        let settings = Config::defaults().unwrap().listening;
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../models");
        let (asr, lid) = load(&dir).unwrap();
        let mut ear = Ear::new(&asr, &lid, &settings);
        let mut sound = wav("en.ulaw");
        sound.extend(wav("fa.ulaw"));
        sound.extend(wav("en.ulaw"));
        let pieces: Vec<&[u8]> = sound.chunks(crate::sound::RATE).collect();
        let mut said = Vec::new();
        for (i, p) in pieces.iter().enumerate() {
            let heard = ear
                .hear(Piece {
                    seq: i as u64 + 1,
                    at: i as i64 * 1_000,
                    sound: p.to_vec(),
                    fresh: (i == 0).then_some(i64::MIN),
                    end: i + 1 == pieces.len(),
                })
                .unwrap();
            println!(
                "{:>3} kept {:>3} {} … {}",
                i + 1,
                heard.kept,
                heard.lang,
                heard.open
            );
            said.extend(heard.said);
        }
        for s in &said {
            println!(
                "{:>7}–{:<7} {} {}",
                s.started_at, s.ended_at, s.lang, s.text
            );
        }
        let order: Vec<&str> = said.iter().map(|s| s.lang.as_str()).collect();
        assert_eq!(order.first(), Some(&"en"));
        assert!(order.contains(&"fa"));
        assert_eq!(order.last(), Some(&"en"));
        assert!(said.is_sorted_by_key(|s| s.started_at));
    }
}
