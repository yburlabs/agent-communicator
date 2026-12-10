//! The Vosk engine: a BERT model for the prosody of each word, and a VITS
//! model for the sound. The text work is in `speech_out::vosk`.

use std::collections::HashMap;

use ort::environment::Environment;
use ort::session::Session;
use ort::value::Tensor;
use speech_out::vosk::{Dictionary, Vocabulary, kept_pieces, layout, spoken};
use speech_out_adapters::VoiceHost;
use speech_out_adapters::framing::VoiceFiles;
use speech_out_contract::{Audio, SpeechError, Synthesizer};

/// The width of a BERT row.
const WIDTH: usize = 768;
const THREADS: usize = 2;

/// What `config.json` of the model says.
#[derive(Debug, PartialEq)]
pub(crate) struct Config {
    pub(crate) ids: HashMap<String, i64>,
    pub(crate) speakers: HashMap<String, i64>,
    /// Noise, one over speech rate, and noise of the durations.
    pub(crate) scales: [f32; 3],
    pub(crate) sample_rate: u32,
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a model scale fits in f32"
)]
const fn scale(value: f64) -> f32 {
    value as f32
}

pub(crate) fn parse_config(bytes: &[u8]) -> Result<Config, String> {
    let json: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if json.get("model_type").and_then(serde_json::Value::as_str) != Some("multistream_v1") {
        return Err("the model is not multistream_v1".to_owned());
    }
    let map = |key: &str| -> Result<HashMap<String, i64>, String> {
        json.get(key)
            .and_then(serde_json::Value::as_object)
            .ok_or_else(|| format!("config has no {key}"))
            .map(|object| {
                object
                    .iter()
                    .filter_map(|(name, id)| Some((name.clone(), id.as_i64()?)))
                    .collect()
            })
    };
    let inference = json.get("inference").ok_or("config has no inference")?;
    let number = |key: &str| {
        inference
            .get(key)
            .and_then(serde_json::Value::as_f64)
            .ok_or_else(|| format!("config has no {key}"))
    };
    let speed = number("speech_rate")?;
    if speed <= 0.0 {
        return Err("speech_rate must be positive".to_owned());
    }
    Ok(Config {
        ids: map("phoneme_id_map")?,
        speakers: map("speaker_id_map")?,
        scales: [
            scale(number("noise_level")?),
            scale(1.0 / speed),
            scale(number("duration_noise_level")?),
        ],
        sample_rate: json
            .pointer("/audio/sample_rate")
            .and_then(serde_json::Value::as_u64)
            .and_then(|hertz| u32::try_from(hertz).ok())
            .ok_or("config has no sample rate")?,
    })
}

struct Loaded {
    config: Config,
    speaker: i64,
    vocabulary: Vocabulary,
    dictionary: Dictionary,
    bert: Session,
    vits: Session,
}

/// The Vosk voice. It holds one voice at a time: the Russian one.
pub(crate) struct Vosk {
    loaded: Option<Loaded>,
    // Last: the sessions drop before the runtime that they use.
    runtime: Environment,
}

fn failed(error: impl std::fmt::Display) -> SpeechError {
    SpeechError::Failed(error.to_string())
}

fn session(environment: &Environment, model: &[u8]) -> ort::Result<Session> {
    Session::builder(environment)?
        .with_intra_threads(THREADS)?
        .commit_from_memory(model)
}

impl Vosk {
    pub(crate) fn start(runtime: &std::path::Path) -> Result<Self, String> {
        let runtime = ort::init_from(runtime)
            .map_err(|e| format!("onnxruntime: {e}"))?
            .build()
            .map_err(|e| format!("onnxruntime: {e}"))?;
        Ok(Self {
            loaded: None,
            runtime,
        })
    }
}

fn file(voice: &mut VoiceFiles, name: &str) -> Result<Vec<u8>, String> {
    voice
        .extra
        .iter_mut()
        .find(|(found, _)| found == name)
        .map(|(_, bytes)| std::mem::take(bytes))
        .ok_or_else(|| format!("the voice has no {name}"))
}

impl VoiceHost for Vosk {
    fn add_voice(&mut self, mut voice: VoiceFiles) -> Result<(), String> {
        let config = parse_config(&voice.config)?;
        let speaker = *config
            .speakers
            .get(&voice.voice)
            .ok_or_else(|| format!("no speaker {}", voice.voice))?;
        let vocabulary = Vocabulary::parse(
            &String::from_utf8(file(&mut voice, "vocab")?).map_err(|e| e.to_string())?,
        );
        let dictionary = Dictionary::parse(file(&mut voice, "dictionary")?);
        let bert =
            session(&self.runtime, &file(&mut voice, "bert")?).map_err(|e| format!("bert: {e}"))?;
        let vits = session(&self.runtime, &voice.model).map_err(|e| format!("vits: {e}"))?;
        self.loaded = Some(Loaded {
            config,
            speaker,
            vocabulary,
            dictionary,
            bert,
            vits,
        });
        Ok(())
    }
}

impl Synthesizer for Vosk {
    fn languages(&self) -> Vec<String> {
        self.loaded.iter().map(|_| "ru".to_owned()).collect()
    }

    fn synthesize(&mut self, sentence: &str, language: &str) -> Result<Audio, SpeechError> {
        let loaded = self
            .loaded
            .as_mut()
            .filter(|_| language == "ru")
            .ok_or(SpeechError::NotAvailable)?;
        let text = spoken(sentence);
        let rate = loaded.config.sample_rate;
        let silence = Audio {
            sample_rate: rate,
            samples: Vec::new(),
        };
        if text.is_empty() {
            return Ok(silence);
        }
        let encoding = loaded.vocabulary.encode(&text);
        let kept = kept_pieces(&encoding.tokens);
        let length = encoding.ids.len();
        let ids = Tensor::from_array(([1_usize, length], encoding.ids)).map_err(failed)?;
        let mask = Tensor::from_array(([1_usize, length], vec![1_i64; length])).map_err(failed)?;
        let types = Tensor::from_array(([1_usize, length], vec![0_i64; length])).map_err(failed)?;
        let prosody = loaded
            .bert
            .run(ort::inputs!["input_ids" => ids, "attention_mask" => mask, "token_type_ids" => types])
            .map_err(failed)?;
        let (_, first) = prosody
            .iter()
            .next()
            .ok_or_else(|| failed("the prosody model has no output"))?;
        let (_, rows) = first.try_extract_tensor::<f32>().map_err(failed)?;
        if rows.len() < length * WIDTH {
            return Err(failed("the prosody model gave too few rows"));
        }
        let laid = layout(&text, &loaded.dictionary, &loaded.config.ids);
        let count = laid.rows.len();
        if count == 0 || kept.is_empty() {
            return Ok(silence);
        }
        // The prosody row of each phoneme, laid out as [768, phonemes].
        let mut bert = vec![0.0_f32; WIDTH * count];
        for (t, word) in laid.words.iter().enumerate() {
            let piece = kept.get((*word).min(kept.len() - 1)).copied().unwrap_or(0);
            let row = rows
                .get(piece * WIDTH..(piece + 1) * WIDTH)
                .unwrap_or_default();
            for (c, value) in row.iter().enumerate() {
                if let Some(slot) = bert.get_mut(c * count + t) {
                    *slot = *value;
                }
            }
        }
        let mut input = vec![0_i64; 5 * count];
        for (t, row) in laid.rows.iter().enumerate() {
            for (c, value) in row.iter().enumerate() {
                if let Some(slot) = input.get_mut(c * count + t) {
                    *slot = *value;
                }
            }
        }
        let count_i = i64::try_from(count).map_err(failed)?;
        let outputs = loaded
            .vits
            .run(ort::inputs![
                "input" => Tensor::from_array(([1_usize, 5, count], input)).map_err(failed)?,
                "input_lengths" => Tensor::from_array(([1_usize], vec![count_i])).map_err(failed)?,
                "scales" => Tensor::from_array(([3_usize], loaded.config.scales.to_vec())).map_err(failed)?,
                "sid" => Tensor::from_array(([1_usize], vec![loaded.speaker])).map_err(failed)?,
                "bert" => Tensor::from_array(([1_usize, WIDTH, count], bert)).map_err(failed)?,
            ])
            .map_err(failed)?;
        let (_, samples) = outputs
            .get("wav")
            .ok_or_else(|| failed("the model has no wav"))?
            .try_extract_tensor::<f32>()
            .map_err(failed)?;
        Ok(Audio {
            sample_rate: rate,
            samples: samples.to_vec(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_config_gives_scales_speakers_and_ids() {
        let config = parse_config(
            br#"{"audio":{"sample_rate":22050},"model_type":"multistream_v1",
            "inference":{"noise_level":0.8,"speech_rate":2,"duration_noise_level":0.5},
            "phoneme_id_map":{"a0":3},"speaker_id_map":{"male_1":4}}"#,
        )
        .unwrap();
        assert_eq!(config.sample_rate, 22_050);
        assert_eq!(config.ids.get("a0"), Some(&3));
        assert_eq!(config.speakers.get("male_1"), Some(&4));
        assert!((config.scales[1] - 0.5).abs() < 1e-6, "{:?}", config.scales);
    }

    #[test]
    fn another_model_type_is_refused() {
        parse_config(br#"{"model_type":"vits"}"#).unwrap_err();
    }
}
