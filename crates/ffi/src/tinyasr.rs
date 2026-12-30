//! On-device speech recognition and language identification via `tinyasr`,
//! exposed to Swift and Kotlin through UniFFI.
//!
//! `tinyasr::Session` borrows `&tinyasr::Models` and holds an optional
//! non-`Send` clock callback, so each active session runs on a dedicated
//! worker thread that owns an `Arc<tinyasr::Models>` clone and drives the
//! session synchronously without any `unsafe` lifetime extension.

use std::fmt;
use std::path::Path;
use std::sync::{Arc, mpsc};
use std::thread;

/// Failure loading a TinyASR model or starting a recognition session.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Error)]
pub enum TinyAsrError {
    LoadFailed { message: String },
    SessionFailed { message: String },
}

impl fmt::Display for TinyAsrError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LoadFailed { message } => write!(f, "tinyasr load failed: {message}"),
            Self::SessionFailed { message } => write!(f, "tinyasr session failed: {message}"),
        }
    }
}

impl std::error::Error for TinyAsrError {}

/// Incremental or final transcript snapshot produced by TinyASR.
#[derive(Debug, Clone, Default, PartialEq, uniffi::Record)]
pub struct TinyAsrTranscriptUpdate {
    /// Committed sentence text so far.
    pub finalized: String,
    /// Open/streaming hypothesis following `finalized`.
    pub volatile: String,
    /// Latest end-of-turn probability reported by TinyASR (`0.0..=1.0`).
    pub eou_probability: Option<f32>,
    /// True when TinyASR committed a sentence on high-confidence end-of-turn
    /// and no open/tail partial words remain.
    pub turn_finished: bool,
}

/// Language identification winner and confidence in `[0, 1]`.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct TinyAsrLidResult {
    pub language: String,
    pub probability: f32,
}

/// Joins TinyASR word units respecting each unit's `join` flag (no leading
/// space when `join` is true, single ASCII space otherwise).
pub(crate) fn format_words(words: &[tinyasr::Word]) -> String {
    let mut out = String::new();
    for word in words {
        if word.text.is_empty() {
            continue;
        }
        if !out.is_empty() && !word.join {
            out.push(' ');
        }
        out.push_str(&word.text);
    }
    out
}

/// Formats the volatile tail (`open` + `tail`) after any committed words.
pub(crate) fn format_partial(open: &[tinyasr::Word], tail: &[tinyasr::Word]) -> String {
    let mut combined = Vec::with_capacity(open.len() + tail.len());
    combined.extend_from_slice(open);
    combined.extend_from_slice(tail);
    format_words(&combined)
}

#[derive(Default)]
struct TranscriptBuffer {
    committed: Vec<tinyasr::Word>,
    open: Vec<tinyasr::Word>,
    tail: Vec<tinyasr::Word>,
    last_eou_p: Option<f32>,
    turn_finished: bool,
}

impl TranscriptBuffer {
    fn apply(&mut self, events: Vec<tinyasr::Event>) {
        for event in events {
            match event {
                tinyasr::Event::Commit(words) => {
                    self.committed.extend(words);
                    self.open.clear();
                    self.tail.clear();
                    self.turn_finished =
                        self.last_eou_p.is_some_and(|p| p > 0.5) && !self.committed.is_empty();
                }
                tinyasr::Event::Replace(words) => {
                    self.committed = words;
                    self.open.clear();
                    self.tail.clear();
                }
                tinyasr::Event::Partial { open, tail } => {
                    if !open.is_empty() || !tail.is_empty() {
                        self.last_eou_p = None;
                        self.turn_finished = false;
                    }
                    self.open = open;
                    self.tail = tail;
                }
                tinyasr::Event::Eou { p, .. } => {
                    self.last_eou_p = Some(p);
                }
            }
        }
    }

    fn snapshot(&self, finished: bool) -> TinyAsrTranscriptUpdate {
        TinyAsrTranscriptUpdate {
            finalized: format_words(&self.committed),
            volatile: if finished {
                String::new()
            } else {
                format_partial(&self.open, &self.tail)
            },
            eou_probability: self.last_eou_p,
            turn_finished: if finished {
                !self.committed.is_empty()
            } else {
                self.turn_finished
            },
        }
    }
}

enum SessionCommand {
    Push {
        samples: Vec<f32>,
        reply: mpsc::Sender<TinyAsrTranscriptUpdate>,
    },
    Finish {
        reply: mpsc::Sender<TinyAsrTranscriptUpdate>,
    },
}

/// Loaded TinyASR acoustic recognizer + Silero VAD pair, shareable across sessions.
#[derive(uniffi::Object)]
pub struct TinyAsrModel {
    models: Arc<tinyasr::Models>,
}

#[uniffi::export]
impl TinyAsrModel {
    /// Streams `.tzf` weights and loads Silero VAD from uncompressed disk paths.
    #[uniffi::constructor]
    pub fn load_file(
        asr_path: String,
        vad_path: String,
        threads: u32,
    ) -> Result<Arc<Self>, TinyAsrError> {
        let mut models = tinyasr::Models::load_file(&asr_path, &vad_path).map_err(|message| {
            TinyAsrError::LoadFailed {
                message: message.to_owned(),
            }
        })?;
        if threads > 1 {
            models.set_threads(threads as usize);
        }
        Ok(Arc::new(Self {
            models: Arc::new(models),
        }))
    }

    /// Language codes declared by this `.tzf` model file.
    pub fn langs(&self) -> Vec<String> {
        self.models.langs().into_iter().map(str::to_owned).collect()
    }

    /// Streaming chunk size in milliseconds.
    pub fn chunk_ms(&self) -> u32 {
        self.models.chunk_ms()
    }

    /// Starts a live streaming + second-pass session for a single `lang`.
    pub fn start_session(
        self: Arc<Self>,
        lang: String,
        hotwords: Vec<String>,
        low_cpu: bool,
    ) -> Result<Arc<TinyAsrSession>, TinyAsrError> {
        let models = Arc::clone(&self.models);
        let (tx, rx) = mpsc::channel::<SessionCommand>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();

        thread::Builder::new()
            .name("moshpit-tinyasr".into())
            .spawn(move || {
                let opts = tinyasr::Options {
                    low_cpu,
                    ..Default::default()
                };
                let mut session = match tinyasr::Session::new(&models, &lang, opts) {
                    Ok(session) => session,
                    Err(err) => {
                        let _ = ready_tx.send(Err(err));
                        return;
                    }
                };
                if !hotwords.is_empty() {
                    let refs: Vec<&str> = hotwords.iter().map(String::as_str).collect();
                    session.set_context_phrases(&refs, tinyasr::DEFAULT_CONTEXT_SCORE);
                }
                if ready_tx.send(Ok(())).is_err() {
                    return;
                }

                let mut buffer = TranscriptBuffer::default();
                while let Ok(cmd) = rx.recv() {
                    match cmd {
                        SessionCommand::Push { samples, reply } => {
                            let events = session.push(&samples);
                            buffer.apply(events);
                            let _ = reply.send(buffer.snapshot(false));
                        }
                        SessionCommand::Finish { reply } => {
                            let events = session.finish();
                            buffer.apply(events);
                            let _ = reply.send(buffer.snapshot(true));
                            break;
                        }
                    }
                }
            })
            .map_err(|err| TinyAsrError::SessionFailed {
                message: err.to_string(),
            })?;

        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Arc::new(TinyAsrSession { tx })),
            Ok(Err(message)) => Err(TinyAsrError::SessionFailed { message }),
            Err(err) => Err(TinyAsrError::SessionFailed {
                message: err.to_string(),
            }),
        }
    }
}

/// Active streaming TinyASR recognition session.
#[derive(uniffi::Object)]
pub struct TinyAsrSession {
    tx: mpsc::Sender<SessionCommand>,
}

#[uniffi::export]
impl TinyAsrSession {
    /// Pushes 16 kHz mono PCM `f32` samples in `[-1, 1]` and returns the full transcript state.
    pub fn push(&self, samples: Vec<f32>) -> TinyAsrTranscriptUpdate {
        let (reply, rx) = mpsc::channel();
        if self
            .tx
            .send(SessionCommand::Push { samples, reply })
            .is_err()
        {
            return TinyAsrTranscriptUpdate::default();
        }
        rx.recv().unwrap_or_default()
    }

    /// Flushes remaining audio with a full-context second pass and clears `volatile`.
    pub fn finish(&self) -> TinyAsrTranscriptUpdate {
        let (reply, rx) = mpsc::channel();
        if self.tx.send(SessionCommand::Finish { reply }).is_err() {
            return TinyAsrTranscriptUpdate::default();
        }
        rx.recv().unwrap_or_default()
    }
}

/// Spoken language identifier (`tinylid`) gated by Silero VAD.
#[derive(uniffi::Object)]
pub struct TinyAsrLid {
    model: tinyasr::lid::Model,
}

#[uniffi::export]
impl TinyAsrLid {
    /// Loads `tinylid.bin` and `silero_vad.onnx` from disk paths.
    #[uniffi::constructor]
    pub fn load_file(
        lid_path: String,
        vad_path: String,
        threads: u32,
    ) -> Result<Arc<Self>, TinyAsrError> {
        let lid_bytes = read_model_bytes(&lid_path)?;
        let vad_bytes = read_model_bytes(&vad_path)?;
        let mut model = tinyasr::lid::Model::from_bytes(&lid_bytes).map_err(|message| {
            TinyAsrError::LoadFailed {
                message: message.to_owned(),
            }
        })?;
        model
            .set_vad(&vad_bytes)
            .map_err(|message| TinyAsrError::LoadFailed {
                message: message.to_owned(),
            })?;
        if threads > 1 {
            model.set_threads(threads as usize);
        }
        Ok(Arc::new(Self { model }))
    }

    /// Detects the spoken language among `candidates` from 16 kHz mono audio.
    pub fn detect(&self, samples: Vec<f32>, candidates: Vec<String>) -> Option<TinyAsrLidResult> {
        let refs: Vec<&str> = candidates.iter().map(String::as_str).collect();
        self.model
            .detect(&samples, &refs)
            .map(|(language, probability)| TinyAsrLidResult {
                language,
                probability,
            })
    }

    /// Returns how many 16 kHz samples Silero VAD considers speech (padded),
    /// allowing callers to wait for real vocalization before running LID.
    pub fn speech_sample_count(&self, samples: Vec<f32>) -> u32 {
        self.model
            .speech_ranges(&samples)
            .map(|ranges| ranges.iter().map(|(s, e)| e - s).sum::<usize>() as u32)
            .unwrap_or(0)
    }
}

fn read_model_bytes(path: &str) -> Result<Vec<u8>, TinyAsrError> {
    std::fs::read(Path::new(path)).map_err(|err| TinyAsrError::LoadFailed {
        message: format!("{path}: {err}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, join: bool) -> tinyasr::Word {
        tinyasr::Word {
            text: text.into(),
            start: 0.0,
            end: 0.1,
            join,
        }
    }

    #[test]
    fn format_words_respects_join_flag() {
        assert_eq!(format_words(&[]), "");
        assert_eq!(
            format_words(&[word("git", false), word("rebase", false)]),
            "git rebase"
        );
        assert_eq!(
            format_words(&[word("你", false), word("好", true), word("。", true)]),
            "你好。"
        );
        assert_eq!(
            format_words(&[
                word("用", false),
                word("git", false),
                word("rebase", false),
                word("吧", true),
            ]),
            "用 git rebase吧"
        );
    }

    #[test]
    fn transcript_buffer_tracks_partial_commit_replace_and_finish() {
        let mut buf = TranscriptBuffer::default();
        buf.apply(vec![tinyasr::Event::Partial {
            open: vec![word("hello", false)],
            tail: vec![word("world", false)],
        }]);
        assert_eq!(
            buf.snapshot(false),
            TinyAsrTranscriptUpdate {
                finalized: String::new(),
                volatile: "hello world".into(),
                eou_probability: None,
                turn_finished: false,
            }
        );

        buf.apply(vec![
            tinyasr::Event::Commit(vec![word("hello", false), word("world.", false)]),
            tinyasr::Event::Partial {
                open: vec![word("next", false)],
                tail: vec![],
            },
        ]);
        assert_eq!(
            buf.snapshot(false),
            TinyAsrTranscriptUpdate {
                finalized: "hello world.".into(),
                volatile: "next".into(),
                eou_probability: None,
                turn_finished: false,
            }
        );

        buf.apply(vec![tinyasr::Event::Replace(vec![
            word("Hello", false),
            word("world.", false),
        ])]);
        assert_eq!(
            buf.snapshot(true),
            TinyAsrTranscriptUpdate {
                finalized: "Hello world.".into(),
                volatile: String::new(),
                eou_probability: None,
                turn_finished: true,
            }
        );
    }

    #[test]
    fn transcript_buffer_tracks_eou_turn_finish_and_resets_on_speech() {
        let mut buf = TranscriptBuffer::default();
        // Mid-sentence pause with low EOU probability does not mark turn_finished.
        buf.apply(vec![
            tinyasr::Event::Eou { at: 1.0, p: 0.2 },
            tinyasr::Event::Commit(vec![word("check", false)]),
        ]);
        let mid = buf.snapshot(false);
        assert_eq!(mid.eou_probability, Some(0.2));
        assert!(!mid.turn_finished);

        // High-confidence EOU followed by sentence commit signals turn_finished.
        buf.apply(vec![
            tinyasr::Event::Eou { at: 2.0, p: 0.85 },
            tinyasr::Event::Commit(vec![word("status", false)]),
        ]);
        let done = buf.snapshot(false);
        assert_eq!(done.finalized, "check status");
        assert_eq!(done.eou_probability, Some(0.85));
        assert!(done.turn_finished);

        // New speech immediately cancels turn_finished and clears EOU probability.
        buf.apply(vec![tinyasr::Event::Partial {
            open: vec![word("now", false)],
            tail: vec![],
        }]);
        let resumed = buf.snapshot(false);
        assert_eq!(resumed.eou_probability, None);
        assert!(!resumed.turn_finished);
        assert_eq!(resumed.volatile, "now");
    }

    #[test]
    fn load_file_reports_missing_paths() {
        let err = TinyAsrModel::load_file(
            "/nonexistent/zh.tzf".into(),
            "/nonexistent/silero_vad.onnx".into(),
            2,
        )
        .err()
        .expect("missing file should fail");
        assert!(matches!(err, TinyAsrError::LoadFailed { .. }));

        let lid_err = TinyAsrLid::load_file(
            "/nonexistent/tinylid.bin".into(),
            "/nonexistent/silero_vad.onnx".into(),
            2,
        )
        .err()
        .expect("missing lid file should fail");
        assert!(matches!(lid_err, TinyAsrError::LoadFailed { .. }));
    }

    #[test]
    fn loads_and_runs_bundled_models_when_fetched() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../build/tinyasr-models");
        let zh_path = dir.join("zh.tzf");
        let en_path = dir.join("en-es-it-pt.tzf");
        let vad_path = dir.join("silero_vad.onnx");
        let lid_path = dir.join("tinylid.bin");
        if !(zh_path.exists() && en_path.exists() && vad_path.exists() && lid_path.exists()) {
            return;
        }

        let zh = TinyAsrModel::load_file(
            zh_path.to_string_lossy().into_owned(),
            vad_path.to_string_lossy().into_owned(),
            2,
        )
        .expect("zh.tzf should load");
        assert!(zh.langs().iter().any(|l| l == "zh-Hans"));
        let zh_session = zh
            .clone()
            .start_session("zh-Hans".into(), vec!["AppSettings.swift".into()], false)
            .expect("zh session should start");
        let _ = zh_session.push(vec![0.0; 16_000]);
        let _ = zh_session.finish();

        let en = TinyAsrModel::load_file(
            en_path.to_string_lossy().into_owned(),
            vad_path.to_string_lossy().into_owned(),
            2,
        )
        .expect("en-es-it-pt.tzf should load");
        assert!(en.langs().iter().any(|l| l == "en"));
        let en_session = en
            .start_session("en".into(), vec!["tinyasr".into()], false)
            .expect("en session should start");
        let _ = en_session.push(vec![0.0; 16_000]);
        let _ = en_session.finish();

        let lid = TinyAsrLid::load_file(
            lid_path.to_string_lossy().into_owned(),
            vad_path.to_string_lossy().into_owned(),
            2,
        )
        .expect("tinylid.bin should load");
        let _ = lid.detect(vec![0.0; 16_000], vec!["zh".into(), "en".into()]);
    }
}
