//! The speech synthesis process.
//!
//! The worker runs in the App Sandbox with no network and no user files (see
//! `worker.entitlements`). The app writes the voice files and the requests to
//! its stdin and reads the sound from its stdout, as
//! `speech_out_adapters::framing` says. The bytes name no engine: a new
//! engine is a new worker with the same protocol.
//!
//! This engine is Piper (VITS voices) on ONNX Runtime. `espeak-ng` turns the
//! text into phonemes. Its data goes to the temporary folder of the sandbox
//! container at start, because the crate reads it from a folder.

mod vosk;

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use espeak_ng::EspeakNg;
use ort::environment::Environment;
use ort::session::Session;
use ort::value::Tensor;
use speech_out_adapters::framing::VoiceFiles;
use speech_out_adapters::{VoiceHost, serve};
use speech_out_contract::{Audio, SpeechError, Synthesizer};

/// The languages whose espeak-ng data the worker unpacks.
const ESPEAK_LANGUAGES: [&str; 2] = ["en", "ru"];
/// Threads for ONNX Runtime. Two give a real-time factor of about 0.06.
const THREADS: usize = 2;

/// What a Piper voice config says. Piper writes it next to the model.
#[derive(Debug, PartialEq)]
struct Config {
    espeak_voice: String,
    ids: HashMap<char, Vec<i64>>,
    /// Noise, length and noise width, in the order of the `scales` input.
    scales: [f32; 3],
    sample_rate: u32,
    speakers: i64,
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a model scale fits in f32"
)]
const fn scale(value: f64) -> f32 {
    value as f32
}

fn number(value: &serde_json::Value, key: &str) -> Result<f32, String> {
    value
        .get(key)
        .and_then(serde_json::Value::as_f64)
        .map(scale)
        .ok_or_else(|| format!("config has no {key}"))
}

fn parse_config(bytes: &[u8]) -> Result<Config, String> {
    let json: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let espeak_voice = json
        .pointer("/espeak/voice")
        .and_then(serde_json::Value::as_str)
        .ok_or("config has no espeak voice")?
        .to_owned();
    let map = json
        .get("phoneme_id_map")
        .and_then(serde_json::Value::as_object)
        .ok_or("config has no phoneme_id_map")?;
    let mut ids = HashMap::new();
    for (phoneme, list) in map {
        let mut chars = phoneme.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else {
            continue;
        };
        let values = list
            .as_array()
            .ok_or("phoneme ids are not a list")?
            .iter()
            .filter_map(serde_json::Value::as_i64)
            .collect();
        ids.insert(c, values);
    }
    let inference = json.get("inference").ok_or("config has no inference")?;
    let sample_rate = json
        .pointer("/audio/sample_rate")
        .and_then(serde_json::Value::as_u64)
        .and_then(|rate| u32::try_from(rate).ok())
        .ok_or("config has no sample rate")?;
    Ok(Config {
        espeak_voice,
        ids,
        scales: [
            number(inference, "noise_scale")?,
            number(inference, "length_scale")?,
            number(inference, "noise_w")?,
        ],
        sample_rate,
        speakers: json
            .get("num_speakers")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(1),
    })
}

/// The ids that the model takes for a phoneme string: start, then each
/// phoneme with a pad after it, then end. A phoneme that the voice does not
/// know is skipped, as Piper does.
fn phoneme_ids(ids: &HashMap<char, Vec<i64>>, phonemes: &str) -> Vec<i64> {
    let mut out = vec![1, 0];
    for phoneme in phonemes.chars() {
        for id in ids.get(&phoneme).into_iter().flatten() {
            out.push(*id);
            out.push(0);
        }
    }
    out.push(2);
    out
}

struct PiperVoice {
    language: String,
    config: Config,
    espeak: EspeakNg,
    session: Session,
}

/// Piper voices on one ONNX Runtime. The app sends each voice when a speech
/// first needs it, so the worker holds only the voices that were heard.
struct Piper {
    voices: Vec<PiperVoice>,
    data: Option<PathBuf>,
    // Last: the sessions drop before the runtime that they use.
    runtime: Environment,
}

fn failed(error: impl std::fmt::Display) -> SpeechError {
    SpeechError::Failed(error.to_string())
}

fn load_session(environment: &Environment, model: &[u8]) -> ort::Result<Session> {
    Session::builder(environment)?
        .with_intra_threads(THREADS)?
        .commit_from_memory(model)
}

impl Piper {
    fn start(runtime: &Path) -> Result<Self, String> {
        let runtime = ort::init_from(runtime)
            .map_err(|e| format!("onnxruntime: {e}"))?
            .build()
            .map_err(|e| format!("onnxruntime: {e}"))?;
        Ok(Self {
            voices: Vec::new(),
            data: None,
            runtime,
        })
    }
}

impl VoiceHost for Piper {
    fn add_voice(&mut self, voice: VoiceFiles) -> Result<(), String> {
        let data = if let Some(data) = &self.data {
            data.clone()
        } else {
            let data = espeak_data()?;
            self.data = Some(data.clone());
            data
        };
        let config = parse_config(&voice.config)?;
        let espeak = EspeakNg::with_data_dir(&config.espeak_voice, &data)
            .map_err(|e| format!("espeak {}: {e}", config.espeak_voice))?;
        let session = load_session(&self.runtime, &voice.model)
            .map_err(|e| format!("voice {}: {e}", voice.language))?;
        self.voices.retain(|old| old.language != voice.language);
        self.voices.push(PiperVoice {
            language: voice.language,
            config,
            espeak,
            session,
        });
        Ok(())
    }
}

impl Synthesizer for Piper {
    fn languages(&self) -> Vec<String> {
        self.voices.iter().map(|v| v.language.clone()).collect()
    }

    fn synthesize(&mut self, sentence: &str, language: &str) -> Result<Audio, SpeechError> {
        let voice = self
            .voices
            .iter_mut()
            .find(|v| v.language == language)
            .ok_or(SpeechError::NotAvailable)?;
        let phonemes = voice
            .espeak
            .text_to_phonemes_phonemizer(sentence)
            .map_err(failed)?;
        let ids = phoneme_ids(&voice.config.ids, &phonemes);
        let length = i64::try_from(ids.len()).map_err(failed)?;
        let input = Tensor::from_array(([1_usize, ids.len()], ids)).map_err(failed)?;
        let lengths = Tensor::from_array(([1_usize], vec![length])).map_err(failed)?;
        let scales =
            Tensor::from_array(([3_usize], voice.config.scales.to_vec())).map_err(failed)?;
        let outputs = if voice.config.speakers > 1 {
            let speaker = Tensor::from_array(([1_usize], vec![0_i64])).map_err(failed)?;
            voice.session.run(ort::inputs![
                "input" => input,
                "input_lengths" => lengths,
                "scales" => scales,
                "sid" => speaker,
            ])
        } else {
            voice.session.run(ort::inputs![
                "input" => input,
                "input_lengths" => lengths,
                "scales" => scales,
            ])
        }
        .map_err(failed)?;
        let output = outputs
            .get("output")
            .ok_or_else(|| failed("the model has no output"))?;
        let (_, samples) = output.try_extract_tensor::<f32>().map_err(failed)?;
        Ok(Audio {
            sample_rate: voice.config.sample_rate,
            samples: samples.to_vec(),
        })
    }
}

/// Unpack the espeak-ng data into a new folder in the temporary folder.
fn espeak_data() -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join(format!("espeak-ng-{}", std::process::id()));
    espeak_ng::install_bundled_languages(&dir, &ESPEAK_LANGUAGES)
        .map_err(|e| format!("espeak data: {e}"))?;
    Ok(dir)
}

/// Serve speech on stdin and stdout. The first argument is the path of the
/// ONNX Runtime library. The second, if any, is `vosk`.
pub fn run() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let Some(runtime) = args.next().map(PathBuf::from) else {
        return ExitCode::FAILURE;
    };
    // The second argument names the engine. Piper is the default.
    let engine = args.next();
    let served = serve(io::stdin(), &mut io::stdout().lock(), move || {
        let host: Box<dyn VoiceHost> = if engine.is_some_and(|name| name == "vosk") {
            Box::new(vosk::Vosk::start(&runtime)?)
        } else {
            Box::new(Piper::start(&runtime)?)
        };
        Ok(host)
    });
    // The temporary data folder goes with the container; remove it when we can.
    drop(std::fs::remove_dir_all(
        std::env::temp_dir().join(format!("espeak-ng-{}", std::process::id())),
    ));
    match served {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFIG: &str = r#"{
        "audio": {"sample_rate": 22050},
        "espeak": {"voice": "ru"},
        "inference": {"noise_scale": 0.667, "length_scale": 1.0, "noise_w": 0.8},
        "num_speakers": 1,
        "phoneme_id_map": {"_": [0], "^": [1], "$": [2], "a": [14], "ʲ": [30, 31]}
    }"#;

    #[test]
    fn the_config_gives_ids_scales_and_rate() {
        let config = parse_config(CONFIG.as_bytes()).unwrap();
        assert_eq!(config.espeak_voice, "ru");
        assert_eq!(config.sample_rate, 22_050);
        assert_eq!(config.speakers, 1);
        assert_eq!(config.ids.get(&'ʲ'), Some(&vec![30, 31]));
        assert!(
            (config.scales[0] - 0.667).abs() < 1e-6,
            "{:?}",
            config.scales
        );
    }

    #[test]
    fn a_config_without_an_espeak_voice_is_an_error() {
        parse_config(br#"{"audio": {"sample_rate": 1}}"#).unwrap_err();
    }

    #[test]
    fn ids_have_a_pad_after_each_phoneme_and_skip_unknown_ones() {
        let config = parse_config(CONFIG.as_bytes()).unwrap();
        assert_eq!(
            phoneme_ids(&config.ids, "aXʲ"),
            vec![1, 0, 14, 0, 30, 0, 31, 0, 2]
        );
    }
}
