<p align="center">
  <img src="assets/studybug-logo.svg" width="360" alt="StudyBug">
</p>

<h1 align="center">StudyBug</h1>

<p align="center">An AI study harness that handles the planning and research, so you can focus on learning.</p>

StudyBug pretests what you know, builds a lesson around the gaps, teaches with prediction and repair, then drills retrieval.

1. **Pretest**: find what you know.
2. **Plan**: build a lesson from there.
3. **Teach**: predict, explain, repair.
4. **Practice**: retrieve it without being told which idea to use.

Everything is saved as readable files: subjects, lessons, questions, notes, diagrams, and a learner model.

# AI USAGE DISCLAIMER
Another heavily AI assisted project, I needed this for my mid terms and thought it would be cool to have my own over learnharness even though they have a perfectly fine product studybug has several features they lack! This has been great for my personal usage in school and i just really thought it could be useful for more people to have and be able to use, most likely will be pushing a few updates and keeping it slightly maintained as well as some actual code review instead of meat proxying soon but yk. I used Deepseek 4.1 Flash 1017 at max effort for this project.

## Preview

| Study | Lesson map |
|---|---|
| [![Study session](assets/screenshots/study.png)](assets/screenshots/study.png) | [![Lesson map](assets/screenshots/map.png)](assets/screenshots/map.png) |
| **Library** | **Settings** |
| [![Library](assets/screenshots/library.png)](assets/screenshots/library.png) | [![Settings](assets/screenshots/settings.png)](assets/screenshots/settings.png) |

## Methodology

- **It pretests first.** A diagnostic finds the exact prerequisite that is missing, then builds from there.
- **It repairs confusion.** A failed check triggers a smaller explanation before the lesson moves on.
- **It saves everything.** Lessons are plain Markdown, JSON, SVG, and transcripts in a workspace you can inspect.
- **It adapts.** Confidence, thinking, hints, and practice results feed the next lesson.
- **It teaches the tools.** Formulas come with each question, their symbols, why they apply, and how to use them.
- **It splits dense material.** A semester review becomes a focused series of lessons, not one crowded session.
- **It works visually.** Standard graphs and flowcharts render locally. The lesson map is a clickable canvas that expands as topics are added.

## Install

### Prebuilt binaries

Download the latest Linux or Windows archive from the [Releases](https://github.com/toasty-dev/studybug/releases) page.

### Linux

Requires Rust 1.94 or newer and ALSA development headers for microphone support.

```sh
# Arch
sudo pacman -S --needed base-devel rust pkgconf alsa-lib

# Debian / Ubuntu
sudo apt install build-essential pkg-config libasound2-dev

# Fedora
sudo dnf install gcc make pkgconf-pkg-config alsa-lib-devel rust cargo

# openSUSE
sudo zypper install gcc make pkg-config alsa-devel cargo rust

# Void
sudo xbps-install -S base-devel rust cargo pkgconf alsa-lib-devel

# Alpine
sudo apk add build-base rust cargo pkgconf alsa-lib-dev

# Gentoo
sudo emerge --ask dev-lang/rust dev-util/pkgconf media-libs/alsa-lib

# NixOS
nix-shell -p rustc cargo pkg-config alsa-lib
```

Debian and Ubuntu package a Rust older than 1.94. Install [rustup](https://rustup.rs) there, or on any distribution whose Rust is older than 1.94.

Then:

```sh
git clone https://github.com/toasty-dev/studybug.git
cd studybug
cargo build --release
./target/release/studybug
```

PDF, Office/OpenDocument, EPUB, legacy Office, and image OCR are built into StudyBug. Image-only PDFs are OCR'd automatically. No external import tools are required.

### Windows

1. Install [Rust](https://rustup.rs).
2. Install **Visual Studio Build Tools** with the **Desktop development with C++** workload.
3. Clone and build:

```powershell
git clone https://github.com/toasty-dev/studybug.git
cd studybug
cargo build --release
.\target\release\studybug.exe
```

The release workflow builds Linux and Windows archives on version tags.

## Configure a provider

**Settings** lists saved providers first, then presets for OpenAI, Anthropic, OpenCode Go (`opencode`), DeepSeek, Gemini, OpenRouter, Groq, Mistral, xAI, Together, Fireworks, Ollama and LM Studio. Use `custom` for another compatible server. Choose a profile, confirm the model ID available to your account or local server, enter a key if needed, then **Test connection** and **Save**. Presets are editable starting points, not a live model catalog. Use a new profile name for a different server.

Alternatively, create `~/.config/studybug/config.toml`:

```toml
workspace = "/home/you/Documents/StudyBug"
provider = "opencode"

[providers.opencode]
kind = "anthropic"
base_url = "https://opencode.ai/inference/go/anthropic"
model = "deepseek-v4.1-flash"
api_key_file = "/home/you/opencode-go-key"
thinking = false
effort = "auto"
```

Windows uses `%USERPROFILE%\.config\studybug\config.toml`. Any OpenAI-compatible chat endpoint or Anthropic-compatible Messages endpoint works.

Keys are never written to config. StudyBug checks `STUDYBUG_API_KEY`, `api_key_env`, the first non-empty line of `api_key_file`, then the local secret store.

`effort` accepts `auto`, `low`, `medium`, `high`, `xhigh`, or `max`. It is a slider in Settings.

## Use it

Type a goal, attach files if you have them, and choose **Start lesson**. StudyBug picks the base subject, pretests you, builds a lesson map, then teaches.

Slash commands work in the goal box:

| Command | Purpose |
|---|---|
| `/model <id>` | Change the active provider model |
| `/provider <name>` | Switch configured provider |
| `/effort <level>` | Set effort |
| `/dictation on\|off` | Toggle local dictation |
| `/dictation model <id>` | Change dictation model |
| `/dictation command <cmd>` | Use another local STT command |
| `/status` | Show current settings |
| `/help` | List commands |

The command name is highlighted, matching commands appear in the footer, and Tab completes the command.

### Coding and cybersecurity labs

Try a goal like “Teach me Python functions by summarizing synthetic log entries.” Hands-on teaching steps place a single-file editor beside the explanation after your prediction. The tutor receives your OS family for context. Exercises run in Linux containers, not your host shell. Cybersecurity lessons can cover cryptography, protocol reasoning, security architecture, forensics, secure coding and self-contained puzzles.

The planner chooses a language. When the lab opens, StudyBug starts a local container for that lesson and language without running the starter. Open **Docker** in the editor or choose the nested **Docker · language** row in the Study or Library tree. **Start** creates or restarts it, **Refresh** checks its state, **Stop** shuts it down and **Delete** removes the container after confirmation. The lesson, draft and image remain. The next run can recreate it. Idle containers stop after 15 minutes, and completed runs stop immediately to clear temporary files.

- **F5** saves and runs the current file. The output pane compares stdout with the exercise target when supplied. **PgUp/PgDn** scroll output while editing. **Check** moves on to the transfer question, not a code grade.
- **Ctrl+S** saves a draft to `lab-N.txt` in the lesson directory. Resuming that step restores it. Code changes and output stay local; the editor does not send them to the tutor.
- **Run** requires a local Docker engine with Linux containers. If a built-in image is missing, **Pull** in the Docker panel downloads the displayed image and starts the container. No automatic downloads, workspace mounts or fallback to host execution. Each run uses a non-root user, no network, a read-only root, temporary scratch space, a 12-second program limit, 512 MiB memory and 16 KiB per output stream. Containers share a kernel and are not a VM security boundary.

| Language | Local image |
|---|---|
| Python, SQL (SQLite) | `python:3.13-slim` |
| JavaScript, TypeScript (type stripping) | `node:22-slim` |
| Java (`Main.java`) | `eclipse-temurin:17-jdk` |
| C, C++ | `gcc:14` |
| Rust | `rust:1-slim` |
| Go | `golang:1.24` |
| Ruby | `ruby:3-slim` |
| PHP | `php:8-cli` |
| Bash | `debian:bookworm-slim` |

Any language can be edited. For another runtime, use a lowercase alphanumeric ID such as `kotlin` and supply a trusted local `studybug-lab-kotlin:latest` image containing `sh`, `sleep`, GNU `timeout` and `/usr/local/bin/run-lab`. The executable reads source from stdin, works in `/tmp` as UID 65534 and writes results to stdout. There is no interactive program input or package installation.

### Inspecting diagrams

Open the question diagram for a larger preview. Arrow keys step through plotted samples, data points, vector components, bars or flowchart connections. **T** switches between the image and the data table. Text-only terminals show the table directly for structured visuals.

### Editing and navigation

- `Ctrl+Left` and `Ctrl+Right` move by word; `Ctrl+Backspace` and `Ctrl+Delete` delete by word.
- `Shift` plus an arrow selects text; `Ctrl+A` selects everything.
- Click or drag in a text field to place the caret or select text.
- In the Map tab, scroll over the lesson canvas to zoom and drag to pan.
- Click a lesson or subject card to inspect its links and underlying concepts.

### Dictation

Optional, local, and off by default.

Enable it with `/dictation on` or the Settings toggle. Press Space in the goal or thinking box to start recording, and Space again to stop. While recording, keyboard input is ignored. Recognized text is inserted into the active box as it arrives; stopping replaces the live partial with the final transcript.

Release archives include a small `uv` bootstrap. The bundled `fermion` wrapper provisions Phonon and its model on first use, so there is no separate Python or package-manager step. Source builds need `uv` or `fermion` on PATH.

## What gets saved

```text
StudyBug/
  subjects/<subject>/subject.json
  subjects/<subject>/lessons/<lesson>/lesson.md
                                         transcript.md
                                         resources.md
                                         lesson-map.svg
                                         source-1.md
                                         questions/*.json
  global/user-reasoning.md
  global/profile.json
```

Writes are atomic. The workspace can be moved, backed up, or read without StudyBug.

## Development

```sh
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
cargo build --release
```

The library test suite covers storage, imports, prompts, diagrams, the full teaching flow, and TUI rendering. Integration and live tests stay local and are ignored by default.

## Credits

Inspired by [LearnHarness](https://learnharness.ai/). No LearnHarness code is used.

OCR uses the [ocrs](https://github.com/robertknight/ocrs) models, trained on the HierText dataset by Google Research and licensed under CC BY-SA 4.0.

## License

Copyright (C) 2026 StudyBug contributors.

GNU GPLv3 (GPL-3.0-only). See [LICENSE](LICENSE).
