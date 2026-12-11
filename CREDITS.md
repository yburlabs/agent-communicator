# Credits

The app ships with the voices and libraries below. They read notes aloud.
The release app holds this file in `Contents/Resources/CREDITS.md`.

## Voices

The voices are Piper voices from the `rhasspy/piper-voices` repository.
Each license below is the license of the training data.

- `ru_RU-dmitri-medium` speaks Russian. The dataset is CC0 1.0. The
  voice is fine-tuned from the Piper base model `hifi_tts_92`, which was
  trained on the Hi-Fi TTS dataset. That dataset is licensed under CC BY 4.0.
  Attribution: "Hi-Fi Multi-Speaker English TTS Dataset (Hi-Fi TTS)",
  Evelina Bakhturina, Vitaly Lavrukhin, Boris Ginsburg and Yang Zhang,
  NVIDIA, <https://www.openslr.org/109/>, CC BY 4.0
  (<https://creativecommons.org/licenses/by/4.0/>). The app changes the
  data into a neural voice model.
- `en_US-joe-medium` speaks English. The dataset is CC0 1.0. The voice is
  fine-tuned from the Piper base model `rdh`, which is CC0 1.0.

## Voices that the app downloads

- Vosk-TTS, model `vosk-model-tts-ru-0.9-multi`, from Alpha Cephei,
  <https://alphacephei.com/vosk/models>. License: Apache-2.0. The app does not
  ship it. It downloads the file after the user agrees.
- Its prosody model is ruBert-base, from the same file. License: Apache-2.0.
  The text front end of the app is a port of the `vosk-tts` Python package
  (Apache-2.0).
- Qwen3-TTS-12Hz-1.7B-CustomVoice, by the Qwen team at Alibaba Cloud,
  <https://huggingface.co/Qwen/Qwen3-TTS-12Hz-1.7B-CustomVoice>. License:
  Apache-2.0. The app downloads the bf16 conversion for MLX by `mlx-community`
  after the user agrees. It does not ship it.

## Libraries

- eSpeak NG turns text into phonemes. The app uses the Rust port `espeak-ng`
  0.3.0 with its data, in the speech worker only. License: GPL-3.0-or-later,
  <https://github.com/espeak-ng/espeak-ng>. The app is GPL-3.0-or-later too.
- ONNX Runtime 1.32.0 runs the voices. License: MIT, copyright Microsoft
  Corporation, <https://github.com/microsoft/onnxruntime>. The app signs its
  own copy of the library.
- The `ort` crate binds ONNX Runtime. License: MIT or Apache-2.0.
- `mlx-audio-swift` (MIT) and MLX (MIT, Apple) run Qwen3-TTS in the Swift
  speech worker.

## Silero voices (downloaded on request)

- Silero v5 Russian, by Silero Team (<https://github.com/snakers4/silero-models>),
  license CC BY-NC-SA 4.0: non-commercial use only. The app does not
  distribute the model. It downloads `v5_ru.pt` from Silero when the user asks.
- uv by Astral (MIT OR Apache-2.0) installs them. CPython (PSF license) from
  `python-build-standalone` (MPL-2.0), and PyTorch
  (BSD-3-Clause), NumPy (BSD-3-Clause) and SciPy (BSD-3-Clause), downloaded
  with the model.
