# What the speech program is made of

`suzuri-voice-helper` is part of Suzuri and licensed under the GNU General Public
License, version 3 or later. In a build that really hears and speaks it is linked
with the libraries below. The texts of their licences lie beside this file in a
built Suzuri, in `share/suzuri-voice/licenses`, and on the Mac in
`Contents/Resources/suzuri-voice/licenses`.

`script/build-voice-helper` in Suzuri's source fetches exactly these sources,
makes the one change described here and builds them. Together with Suzuri's source
it is the complete corresponding source of the program and its libraries.

## In the program

| Part | Licence | Source | Texts |
| --- | --- | --- | --- |
| Piper 1.9.2 (`libpiper`), changed | GPL-3.0-or-later | <https://github.com/OHF-Voice/piper1-gpl/tree/d38c23a6bfcd8f35341a01f44136883a622402bd> | `piper.txt`, `piper-g2pw.txt` |
| espeak-ng, inside `libpiper`, and its data | GPL-3.0-or-later, parts Apache-2.0, BSD-2-Clause and Unicode | <https://github.com/espeak-ng/espeak-ng/tree/212928b394a96e8fd2096616bfd54e17845c48f6> | `espeak-ng*.txt` |
| Open JTalk with MeCab, inside `libpiper` | BSD-3-Clause | <https://github.com/tsukumijima/open_jtalk/tree/4a1ef70897689d2ee6b8f9be35454a3a4b15b289> | `open_jtalk*.txt` |
| JSON for Modern C++ 3.11.2, inside `libpiper` | MIT | in Piper's source, `libpiper/include/json.hpp` | below |
| uni-algo, inside `libpiper` | public domain or MIT | in Piper's source, `libpiper/include/uni_algo.h` | |
| ONNX Runtime 1.22.0, as Microsoft built it, on Linux | MIT | <https://github.com/microsoft/onnxruntime/tree/v1.22.0>, from the package `Microsoft.ML.OnnxRuntime` 1.22.0 on nuget.org | `onnxruntime.txt`, `onnxruntime-third-party.txt` |
| ONNX Runtime 1.18.1, as Microsoft built it, on the Mac | MIT | <https://github.com/microsoft/onnxruntime/tree/v1.18.1>, from the release 1.18.1 on GitHub | `onnxruntime.txt`, `onnxruntime-third-party.txt` |
| transcribe.cpp 0.6.0 and its Rust bindings | MIT | <https://crates.io/crates/transcribe-cpp-sys/0.6.0>, <https://github.com/handy-computer/transcribe.cpp> | `transcribe.cpp.txt` |
| ggml, miniz and code of Silero VAD, inside transcribe.cpp | MIT | in the source of transcribe.cpp | `transcribe.cpp-third-party.md` |

### Our change to Piper

Made on 23 December 2026, in `libpiper/src/piper.cpp`:

```
-static const int MAX_INTRA_OP_THREADS = 4;
+static const int MAX_INTRA_OP_THREADS = 2;
```

Piper then computes with at most two threads. Its own build file changes two
things in espeak-ng, which can be read there (`libpiper/CMakeLists.txt`). Of
espeak-ng's dictionaries only the English, the French and the Greek one are
passed on.

## Fetched by the app when the student agrees

`crates/suzuri_voice/src/helper/speech_files.json` in Suzuri's source names every
file with its address and its checksum.

| Part | Licence | Source |
| --- | --- | --- |
| The model that understands speech, Cohere Transcribe 2 Nano | Apache-2.0 | <https://huggingface.co/handy-computer/cohere-transcribe-2.0-nano-gguf> |
| The model that tells whether someone speaks, Silero VAD 6.2 | MIT | <https://huggingface.co/handy-computer/silero-vad-v6.2-gguf> |
| The model that tells languages apart, VoxLingua107 ECAPA | Apache-2.0 | <https://huggingface.co/handy-computer/lang-id-voxlingua107-ecapa-gguf> |
| The voices | each its own, in its model card | <https://huggingface.co/rhasspy/piper-voices> |

A voice's model card names the speaker, the recordings and their licence. The app
fetches it with the voice and keeps it beside the voice.

## JSON for Modern C++

Copyright (c) 2013-2022 Niels Lohmann

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
