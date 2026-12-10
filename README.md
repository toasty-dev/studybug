# StudyBug

A terminal tutor that measures what you already understand, researches and plans a lesson around that edge, teaches with prediction and repair, then makes you retrieve the idea in practice.

StudyBug is not a chat window with a syllabus bolted on. Every session is a state machine with four stages:

1. **Measure** - diagnostic questions find where each prerequisite concept holds or breaks. You answer one of four options, set a confidence slider, and can add the thinking that got you there.
2. **Plan** - a research pass and a separate planning pass turn the measured edge and any uploaded school material into a short, ordered lesson.
3. **Teach** - each step starts with a prediction, then an explanation derived from something you already know, then a check. A wrong check triggers a targeted repair and another check before the lesson builds on it.
4. **Practice** - problems force you to notice which idea applies. Hints and follow-up problems adapt to the answer, confidence, and reasoning you give.

Sessions, lessons, questions, resources, and a growing learner model are saved as readable files. Nothing is trapped in an app database.

The visible lesson map, the goal-to-subject decision, the drag-and-drop attachment flow, and the smallest-hint practice loop take UX and methodology cues from [LearnHarness](https://learnharness.ai/). No LearnHarness code is used.

## Install

Requires Rust 1.89+ and a terminal at least 72 by 22 characters. Kitty, iTerm2, and Sixel terminals can display the generated diagrams; others fall back to text.

```sh
git clone <your-repo-url> studybug
cd studybug
cargo build --release
./target/release/studybug
```

For development:

```sh
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

## Configure a model

StudyBug talks to OpenAI-compatible chat completions endpoints and Anthropic-compatible Messages endpoints. Open **Settings** in the app, or write `~/.config/studybug/config.toml`:

```toml
workspace = "/home/you/Documents/StudyBug"
provider = "deepseek"

[providers.deepseek]
base_url = "https://api.deepseek.com/v1"
model = "deepseek-chat"
api_key_env = "DEEPSEEK_API_KEY"
```

An OpenCode Go subscription uses the Anthropic wire format:

```toml
provider = "opencode"

[providers.opencode]
kind = "anthropic"
base_url = "https://opencode.ai/inference/go/anthropic"
model = "deepseek-v4.1-flash"
api_key_file = "/home/you/opencode-go-key"
thinking = false
effort = "auto"
```

`kind` is `openai` (the default) or `anthropic`. `api_key_env` names an environment variable. `api_key_file` reads the first non-empty line of a file, so a file containing multiple keys uses the first. The key can also be entered once in Settings; it is written to `secrets.toml` with owner-only permissions. Precedence: `STUDYBUG_API_KEY`, then `api_key_env`, then `api_key_file`, then the stored secret.

`thinking = false` sends `{"type":"disabled"}` to Anthropic-style endpoints. This is the default and prevents a reasoning model from spending its whole output budget before producing the requested JSON. Set `thinking = true` to let the provider use its default reasoning behaviour. `effort` is optional: `auto`, `low`, `medium`, `high`, `xhigh`, or `max`. It is sent as `reasoning_effort` for OpenAI-compatible providers and `output_config.effort` for Anthropic-compatible providers; set it to `auto` when a gateway does not support the field.

Environment overrides for quick experiments: `STUDYBUG_BASE_URL`, `STUDYBUG_MODEL`, `STUDYBUG_API_KEY`, and `STUDYBUG_CONFIG_DIR`.

Common endpoints:

| Provider | Base URL | Notes |
|---|---|---|
| DeepSeek | `https://api.deepseek.com/v1` | `kind = "openai"`, `api_key_env = "DEEPSEEK_API_KEY"` |
| OpenCode Go | `https://opencode.ai/inference/go/anthropic` | `kind = "anthropic"`, model `deepseek-v4.1-flash`, key file `~/opencode-go-key` |
| OpenRouter | `https://openrouter.ai/api/v1` | use the model id from your OpenRouter account |
| Ollama | `http://localhost:11434/v1` | no key needed for a local server |
| LM Studio | `http://localhost:1234/v1` | start the local server first |

Providers can also send custom headers:

```toml
[providers.gateway]
base_url = "https://gateway.example/v1"
model = "your-model"
api_key_env = "GATEWAY_KEY"

[providers.gateway.headers]
X-Organization = "studybug"
```

The active provider is the one named by the top-level `provider` key. Other provider tables are preserved when you save from Settings. Configured providers appear as chips under the Provider field; click one to load its URL, model, and key variable, then save to make it active.

## Web research and MCP

The research pass works without tools: it uses the model's knowledge and marks every resource URL as unchecked. For live web access, connect any MCP stdio server, such as a TinyFish or other search server. PrismSearch works through its stdio bridge:

```toml
[[mcp]]
name = "prismsearch"
command = "/home/you/.local/bin/prismsearch-mcp"
args = []
enabled = true

[mcp.env]
PRISMSEARCH_PORT = "8080"
```

List the tools a configured server exposes, or call one directly:

```sh
studybug mcp-test
studybug mcp-test --call web_search --args '{"query":"ratatui layout","limit":3}'
```

In Settings, edit **MCP servers (JSON)**:

```json
[
  {
    "name": "web",
    "command": "npx",
    "args": ["-y", "your-mcp-server"],
    "env": {"SEARCH_API_KEY": "${SEARCH_API_KEY}"},
    "enabled": true
  }
]
```

The same block in `config.toml`:

```toml
[[mcp]]
name = "web"
command = "npx"
args = ["-y", "your-mcp-server"]
enabled = true

[mcp.env]
SEARCH_API_KEY = "${SEARCH_API_KEY}"
```

`${NAME}` is replaced from the environment at launch. StudyBug starts each configured server only for a research call, lists its tools, and lets the model use them. Tool output is treated as untrusted data. A resource is marked **verified by tool** only when its URL appeared in tool output. A built-in `fetch_url` tool reads public pages; local and private addresses are refused.

MCP servers are commands you configure. Only add servers you trust, and use environment expansion rather than putting secrets in the file.

## Slash commands

Type a command in the goal box and press Enter, or click **Start lesson**. Commands change the active provider settings and do not start a lesson.

```text
/model <id>       change the active provider model
/provider <name>  switch to another configured provider
/effort <level>   auto, low, medium, high, xhigh, max
/dictation on     enable space-toggle dictation
/dictation off    disable dictation
/dictation model <id>
/dictation command <shell command with {audio} and optional {model}>
/status           show provider, model, effort, and dictation
/help             show the command list
```

For OpenCode, examples include `deepseek-v4.1-flash`, `deepseek-v4-pro`, and `hy4-flash-free`; the model field accepts whatever model id your subscription exposes. While typing a slash command, matching commands appear in the footer and the command name is highlighted; Tab completes the command.

The provider effort control is a six-step slider in Settings: auto, low, medium, high, xhigh, max. Slash commands can set it directly.

## Dictation

Dictation is optional and local. Install Phonon once:

```sh
pip install fermion-research
```

Enable it with `/dictation on` or the Settings toggle. Make sure `fermion` is on your PATH, or set an absolute path in `[dictation].command`/`[dictation].serve_command`. Press Space once while the goal or thinking box is focused to start recording. While recording, keyboard input is ignored except Space, which stops and finishes the transcript; the text is inserted into the focused box. StudyBug starts a local `fermion serve phonon-2` process and streams microphone audio over Phonon's WebSocket endpoint, showing partial text live. If streaming is unavailable it falls back to one-shot `fermion transcribe`. The first run downloads the Phonon model. Change the model with `/dictation model phonon-2.5-en`, or replace the commands with another local STT engine.

## Starting a lesson

The intake form asks for one thing: the goal. Drop lesson files into the goal box, use **Attach files**, or pass paths on the command line. The model chooses the broad base subject from the goal and attachments, such as Physics for an AP Physics lesson or Coding for Python, reusing an existing base subject when it fits. You do not manage folders.

```sh
studybug import notes.md lecture.pdf --goal "Understand eigenvectors"
```

Several files can be attached at once. Each file's extracted text is copied into the lesson as `source-1.md`, `source-2.md`, and so on. Research, subject choice, and planning read them as untrusted source material, never as instructions. The intake states that attached material shapes the plan and pace.

Supported: Markdown, plain text, common code files, PDF, DOCX/DOCM, PPTX/PPTM/PPSX, XLSX/XLSM, ODT/ODP/ODS, EPUB, RTF, HTML, Jupyter notebooks, and images (OCR). Legacy `.doc`, `.ppt`, and `.xls` work through `antiword`/`catdoc`/`xls2csv` or LibreOffice when installed. PDFs need `pdftotext` from Poppler; Office, OpenDocument, and EPUB files need `unzip`; images need `tesseract` (set `STUDYBUG_OCR_LANG` for another OCR language). A subject override is available from the Library and Map tabs or with `--subject`; otherwise the model decides.

## What is saved

The workspace defaults to `~/Documents/StudyBug`:

```text
StudyBug/
  subjects/
    linear-algebra/
      subject.json
      subject.md                 subject overview, links, mastery, sessions
      lessons/
        2026-12-09-143201-eigenvectors/
          lesson.json            machine state for resuming
          lesson.md              plan, explanations, status, notes
          transcript.md          every question, choice, confidence, thinking
          resources.md           researched sources and key ideas
          lesson-map.svg         generated lesson flow diagram
          source-1.md            imported school material, if any
          source-2.md
          questions/
            001-vectors.json     one record per answer
  global/
    user-reasoning.md            stable observations about how you reason
    profile.json                 counts and confidence calibration
```

Files are written with a temp-file-and-rename so an interrupted session does not leave half a JSON file. A question you answered once remains in the transcript even if you revisit the lesson. Resume any lesson from the Study sidebar or **Library**; review confidence and outcomes in **Review**; see how subjects connect and view the generated diagrams in **Map**.

## Using the interface

- **Study** has a left file tree of subjects and lessons plus the current session history. Click **Delete** in the tree header or press `Delete` to remove the selected lesson or subject after confirmation. A small StudyBug mascot sits above the session history and changes pose with the session. Below it, the active lesson's answers appear as you work. The goal box accepts dropped files; **Attach files** opens the picker. The model chooses the subject unless you set an override.
- **Plan map** appears as a reading step before teaching, so the dependency path is visible before the first prediction.
- Graph and diagram questions get a **Diagram** panel. Standard graphs use a compact structured spec and a local renderer: function plots, number lines, vector diagrams, and bar charts. This keeps the model output small and the styling consistent. Free-form diagrams fall back to model-authored SVG. Click the panel for a larger preview; `Esc` or **Close** returns. Diagrams use a white page with dark text, are rasterized before display, and fall back to the text description when images are unavailable. The Map diagrams use the same white-page style and can also be clicked to preview.
- The **How did you get there?** box grows with the text you type, up to twelve lines, so you can read your reasoning before submitting.
- Numeric answer choices that use decimals are normalized to three decimal places, rounded to the nearest thousandth, so the correct value and every distractor use the same precision. Units and other text are preserved.
- **Library** is the subject and lesson tree with a Markdown preview.
- **Review** lists every saved session with accuracy, confidence history, concepts, and next goals.
- **Map** shows mastery per subject, explicit links, shared concepts, and the latest concept map. The **Lesson flow** and **Subject graph** diagrams are generated as SVG and displayed with Kitty, iTerm2, or Sixel graphics; other terminals get an ASCII fallback.
- **Settings** edits the active provider, workspace, API key, a six-level effort slider, a dictation toggle, MCP servers, and API style, and shows the learner model.
- Mouse: click tabs, options, buttons, tree rows, and the confidence bar; drag the confidence bar; scroll the panels. Drop files anywhere on the Study intake.
- Keyboard: numbers select an option, `Enter` submits or continues, `Delete` removes the selected Study or Library item, `Esc` closes the diagram preview, `Space` starts or stops dictation, `Tab` moves between fields, `Ctrl+S` saves Settings, `Ctrl+Q` quits.
- Set `STUDYBUG_NO_IMAGES=1` to force the ASCII diagram fallback.

The confidence slider is deliberately part of every measured question. StudyBug uses confidence and thinking to decide when to probe, when to repair, when to give a hint, and when a correct answer is still too fragile to build on.

## How the agents are split

- **Diagnostician** writes prerequisite probes and follow-ups.
- **Researcher** gathers a brief, using MCP tools when configured.
- **Planner** turns the brief and measured edge into a lesson plan.
- **Teacher** repairs a failed check with a smaller contrast case.
- **Coach** writes practice problems, adaptive hints, and follow-ups.
- **Reasoning analyst** merges the session log into `global/user-reasoning.md`.

They are separate prompts and separate calls. The learner model is fed back into later sessions, so teaching and practice gradually adapt.

Every model reply must be JSON; StudyBug validates four distinct options and one valid correct index, and asks once more with the validation error if the reply is malformed. Provider and transport errors are surfaced in the UI, never silently retried.

## Design limits

- No streaming yet; long calls show a spinner and status line.
- Diagrams are generated as SVG, rasterized with `resvg`, and sent through the terminal image protocol. Standard question graphs are rendered from structured data locally (function plots, number lines, vectors, bars); free-form diagrams use model-authored SVG as a fallback. Generated Map diagrams use a white page with dark text; question diagrams are forced to a white page and dark text. Halfblocks-only terminals use the text or description fallback instead. Question SVGs are validated as self-contained graphics before rendering.
- Anthropic reasoning/thinking blocks are ignored in responses. Thinking is disabled by default so JSON output is not starved; set `thinking = true` only if you have tested the provider's behaviour.
- One active provider per session. Additional providers are kept in the config file and can be loaded from the chips in Settings. `/model`, `/provider`, and `/effort` update the saved config and rebuild the tutor for the next lesson.
- Dictation requires the external Phonon package, a microphone, and a model download on first use. The model is not committed to the repository; it stays local. Live audio is streamed to a local Phonon WebSocket server; if that is unavailable, a temporary WAV is sent only to the configured local command.
- The terminal interface needs a real interactive terminal; mouse capture and alternate screen are enabled.
- Import extracts text, not images or slide layouts. PDF uses `pdftotext`; Office, OpenDocument, and EPUB containers use `unzip`; legacy Office files use optional converters; images use optional OCR. A scanned PDF with no text layer is rejected rather than OCR'd.
- Research quality depends on the configured model and web tools. Without a tool, URLs are left unverified.
- The built-in URL fetcher blocks obvious private hosts but does not pin DNS; it is for local study research, not a hardened public fetcher.
- Practice problems include a concept field for storage and scheduling, but prompts are only prompted not to reveal the concept name. A model can still name it.

## Testing

The suite covers config and secret permissions, provider model/effort switching, slash commands, storage and atomic writes, multiple attachments, import formats (PPTX, XLSX, ODT, EPUB, RTF, notebooks, text), Unicode-safe slugs, white-page SVG generation and rasterization, structured function/number-line/vector/bar diagram rendering, thousandth normalization for decimal answer choices, safety validation for question SVGs, content-based lesson titles, lesson and subject deletion, growing thinking input, question diagram fallback and click preview, mascot poses, slash autocomplete and highlighting, effort slider and dictation toggle controls, local dictation resampling and configurable transcription commands, question validation, graph building, Markdown rendering, the full Measure -> Plan -> Teach -> Repair -> Practice flow with a scripted tutor, automatic subject choice, TUI rendering and mouse selection, Settings save, MCP stdio against a mock server, and HTTP round trips through OpenAI-compatible and Anthropic-compatible mocks. 77 library tests, 2 HTTP integration tests, and 2 ignored live tests pass.

A separate ignored test exercises a live provider and a real PrismSearch MCP server through measure, research, plan, practice, repair, feedback, follow-up, and learner-model generation. A second ignored test streams a WAV through a running Phonon server:

```sh
STUDYBUG_LIVE=1 STUDYBUG_API_KEY="$(head -n1 ~/opencode-go-key)" \
  cargo test --test live_agents -- --ignored --nocapture
STUDYBUG_PHONON_TEST_AUDIO=/path/to/audio.f32 \
  cargo test dictation::tests::live_stream_smoke -- --ignored --nocapture
```

It was run against `deepseek-v4.1-flash` through OpenCode Go; the research pass called both `fetch_url` and PrismSearch's `web_search`, and every prompt returned valid structured output.

## License

MIT.
