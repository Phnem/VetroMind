//! Dictation on the device itself with Telegram's TinyASR: audio goes in as it is recorded, text comes out while the
//! user is still speaking. Recognition runs on its own thread, so feeding it never blocks the recorder.
//!
//! The model is not part of the app: the caller downloads it into a folder and passes the folder.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Instant;
use tinyasr::{Event, Models, Options, Session, Word};

/// File names the caller saves the unpacked model under.
pub const MODEL_FILE: &str = "en-ru-uk.tzf";
pub const VAD_FILE: &str = "silero_vad.onnx";

#[derive(Default)]
struct Transcript {
    done: Vec<Word>,
    open: Vec<Word>,
}

impl Transcript {
    fn take(&mut self, event: Event) {
        match event {
            Event::Commit(words) => {
                self.done.extend(words);
                self.open.clear();
            }
            Event::Replace(words) => {
                self.done = words;
                self.open.clear();
            }
            Event::Partial { open, tail } => {
                self.open = open;
                self.open.extend(tail);
            }
            Event::Eou { .. } => {}
        }
    }

    fn text(&self) -> String {
        let mut out = String::new();
        for word in self.done.iter().chain(&self.open) {
            if !out.is_empty() && !word.join {
                out.push(' ');
            }
            out.push_str(&word.text);
        }
        out
    }
}

/// The models stay loaded between dictations: reading them takes longer than a short phrase.
fn models(dir: &Path) -> Result<&'static Models, String> {
    static LOADED: Mutex<Option<(PathBuf, &'static Models)>> = Mutex::new(None);
    let mut loaded = LOADED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((at, models)) = loaded.as_ref() {
        if at == dir {
            return Ok(models);
        }
    }
    let mut fresh = Models::load_file(dir.join(MODEL_FILE), dir.join(VAD_FILE)).map_err(str::to_string)?;
    fresh.set_threads(2);
    let fresh: &'static Models = Box::leak(Box::new(fresh));
    *loaded = Some((dir.to_path_buf(), fresh));
    Ok(fresh)
}

/// One dictation. Audio sent before the model has loaded waits in the channel.
pub struct Dictation {
    audio: Sender<Vec<f32>>,
    text: Arc<Mutex<String>>,
    worker: JoinHandle<Result<String, String>>,
}

impl Dictation {
    pub fn start(dir: PathBuf, lang: String) -> Dictation {
        let (audio, heard) = channel::<Vec<f32>>();
        let text = Arc::new(Mutex::new(String::new()));
        let shown = text.clone();
        let worker = std::thread::spawn(move || {
            let started = Instant::now();
            let options = Options {
                clock: Some(Box::new(move || started.elapsed().as_secs_f64())),
                low_cpu: cfg!(target_os = "android"),
                ..Options::default()
            };
            let mut session = Session::new(models(&dir)?, &lang, options)?;
            let mut transcript = Transcript::default();
            while let Ok(samples) = heard.recv() {
                for event in session.push(&samples) {
                    transcript.take(event);
                }
                *shown.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = transcript.text();
            }
            for event in session.finish() {
                transcript.take(event);
            }
            Ok(transcript.text())
        });
        Dictation { audio, text, worker }
    }

    /// Takes 16 kHz mono signed 16-bit little-endian audio and returns the text recognized so far.
    pub fn push(&self, pcm: &[u8]) -> String {
        let samples = pcm.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect();
        // The receiver is gone only if loading failed; `finish` reports that.
        let _ = self.audio.send(samples);
        self.text.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    /// Waits for the last words.
    pub fn finish(self) -> Result<String, String> {
        drop(self.audio);
        self.worker.join().map_err(|_| "speech recognition stopped unexpectedly".to_string())?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, join: bool) -> Word {
        Word { text: text.into(), start: 0.0, end: 0.0, join }
    }

    #[test]
    fn provisional_words_give_way_to_final_ones() {
        let mut t = Transcript::default();
        t.take(Event::Partial { open: vec![word("при", false)], tail: vec![word("вет", true)] });
        assert_eq!(t.text(), "привет");
        t.take(Event::Commit(vec![word("Привет,", false)]));
        t.take(Event::Partial { open: vec![], tail: vec![word("мир", false)] });
        assert_eq!(t.text(), "Привет, мир");
        t.take(Event::Replace(vec![word("Привет,", false), word("мир.", false)]));
        assert_eq!(t.text(), "Привет, мир.");
    }

    #[test]
    fn a_missing_model_is_reported_at_the_end() {
        let dictation = Dictation::start(std::env::temp_dir().join("vetro-no-such-model"), "ru".into());
        assert_eq!(dictation.push(&[0, 0]), "");
        assert!(dictation.finish().is_err());
    }
}
