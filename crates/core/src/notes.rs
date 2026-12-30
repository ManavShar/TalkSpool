//! Writes meeting summaries with a small language model, run on this PC by llama.cpp. The model
//! needs a few GB of memory, so it is only started for the summary and stopped straight after.

use crate::{
    fetch,
    meeting::{Meeting, Notes, Speaker},
};
use anyhow::{anyhow, bail, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    fs,
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};

struct Download {
    url: &'static str,
    size: u64,
    sha256: &'static str,
}

const ENGINE_NAME: &str = "llama-b13833";
const ENGINE: Download = Download {
    url: "https://github.com/ggml-org/llama.cpp/releases/download/b13833/llama-b13833-bin-win-cpu-x64.zip",
    size: 27_825_834,
    sha256: "b86e7b5691e792a8ea4686eb2039edab8cb44b50ae84700313e3fd9f7242becf",
};
const MODEL_NAME: &str = "Qwen3.5-4B-Q4_K_M.gguf";
const MODEL: Download = Download {
    url: "https://huggingface.co/ggml-org/Qwen3.5-4B-GGUF/resolve/8d43d974efc48399cb58957ad49c8b26bf5a109c/Qwen3.5-4B-Q4_K_M.gguf",
    size: 3_032_091_584,
    sha256: "217002fa8008ef4fc6d548353a3aebef055a96e6ff8e0e2c0953ef8254a89c14",
};

/// Tokens the model can hold at once, including its answer.
const CONTEXT: u32 = 16_384;
/// Characters of transcript per request. Leaves room for languages that use more tokens.
const CHUNK: usize = 24_000;

pub fn is_installed(folder: &Path) -> bool {
    folder.join(ENGINE_NAME).is_dir() && folder.join(MODEL_NAME).is_file()
}

/// Downloads the engine and the model, reporting progress as a percentage.
pub fn install(folder: &Path, mut on_progress: impl FnMut(u8)) -> Result<()> {
    fs::create_dir_all(folder)?;
    let total = ENGINE.size + MODEL.size;
    let mut shown = 0;
    let mut report = |done: u64| {
        let percent = (done * 100 / total) as u8;
        if percent != shown {
            shown = percent;
            on_progress(percent);
        }
    };
    let engine = folder.join(ENGINE_NAME);
    if !engine.is_dir() {
        let zip = folder.join("engine.zip");
        fetch::file(ENGINE.url, ENGINE.size, ENGINE.sha256, &zip, &mut report)?;
        let staging = folder.join(".incoming");
        let _ = fs::remove_dir_all(&staging);
        zip::ZipArchive::new(fs::File::open(&zip)?)?.extract(&staging)?;
        fs::rename(&staging, &engine)?;
        fs::remove_file(&zip)?;
    }
    let model = folder.join(MODEL_NAME);
    if !model.is_file() {
        fetch::file(MODEL.url, MODEL.size, MODEL.sha256, &model, |n| {
            report(ENGINE.size + n)
        })?;
    }
    Ok(())
}

const RULES: &str = "You write notes for a meeting from its automatic transcript. \"You\" is the \
person the notes are for; \"Others\" is everyone else on the call, possibly several people. Use \
only what the transcript says. Never invent names, dates or tasks, and leave out anything unclear. \
The transcript may contain recognition mistakes. Write in the language the meeting was held in.";

/// Summarises the meeting. `on_start` gets the model's process, so the caller can make sure it is
/// stopped if the app closes. Returns a title and the notes.
pub fn summarize(
    folder: &Path,
    meeting: &Meeting,
    on_start: impl FnOnce(&Child),
) -> Result<(String, Notes)> {
    let mut parts = chunks(&transcript(meeting), CHUNK);
    if parts.is_empty() {
        bail!("Nothing was said in this meeting");
    }
    let model = Model::start(folder, on_start)?;
    // Too long to read in one go: take notes on each part, then summarise those.
    while parts.len() > 1 {
        let count = parts.len();
        let mut notes = String::new();
        for (i, part) in parts.iter().enumerate() {
            let task = format!(
                "This is part {} of {count} of the transcript. List the topics, decisions and \
                 tasks in it as short bullet points.\n\n{part}",
                i + 1
            );
            notes += &model.ask(&task, 600, None)?;
            notes.push('\n');
        }
        parts = chunks(&notes, CHUNK);
        if parts.len() >= count {
            parts.truncate(1);
        }
    }

    let list = json!({"type": "array", "items": {"type": "string"}, "maxItems": 12});
    let schema = json!({
        "type": "object",
        "properties": {
            "title": {"type": "string", "maxLength": 80},
            "summary": {"type": "string"},
            "key_points": list, "decisions": list, "action_items": list
        },
        "required": ["title", "summary", "key_points", "decisions", "action_items"]
    });
    let task = format!(
        "Write notes for this meeting as JSON:\n\
         - title: what it was about, in 3 to 8 words\n\
         - summary: 2 to 4 sentences\n\
         - key_points: the main things discussed\n\
         - decisions: only what was clearly agreed; empty if nothing was\n\
         - action_items: who will do what, and by when if said. Start each with the person's \
         name, or \"You\" for the person these notes are for; empty if there are none\n\n{}",
        parts[0]
    );
    parse(&model.ask(&task, 1500, Some(schema))?)
}

fn parse(answer: &str) -> Result<(String, Notes)> {
    #[derive(Deserialize)]
    struct Answer {
        title: String,
        #[serde(flatten)]
        notes: Notes,
    }
    let answer: Answer =
        serde_json::from_str(answer).context("The summary came out garbled. Please try again")?;
    Ok((answer.title.trim().to_owned(), answer.notes))
}

fn transcript(meeting: &Meeting) -> String {
    let mut out = String::new();
    let mut last = None;
    for line in &meeting.lines {
        if last == Some(line.speaker) {
            out.push(' ');
        } else {
            out += match line.speaker {
                Speaker::You => "\nYou: ",
                Speaker::Others => "\nOthers: ",
            };
        }
        out += &line.text;
        last = Some(line.speaker);
    }
    out.trim().to_owned()
}

/// Splits text into parts of at most about `limit` bytes, between words.
fn chunks(text: &str, limit: usize) -> Vec<String> {
    let mut parts: Vec<String> = Vec::new();
    for word in text.split_inclusive(char::is_whitespace) {
        match parts.last_mut() {
            Some(part) if part.len() + word.len() <= limit => part.push_str(word),
            _ => parts.push(word.to_owned()),
        }
    }
    parts
}

/// A running language model. Stops when dropped.
struct Model {
    process: Child,
    url: String,
    key: String,
    agent: ureq::Agent,
}

impl Model {
    fn start(folder: &Path, on_start: impl FnOnce(&Child)) -> Result<Self> {
        // Ask Windows for a free port, then hand it to the server.
        let port = TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
        // Other programs on this PC can reach the port, so they'd need to know this.
        let key = format!("{:x}", random());
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get());

        let mut command = Command::new(engine_path(folder));
        command
            .arg("--model")
            .arg(folder.join(MODEL_NAME))
            .args(["--host", "127.0.0.1", "--port", &port.to_string()])
            .args(["--ctx-size", &CONTEXT.to_string(), "--parallel", "1"])
            .args(["--threads", &(cores / 2).clamp(2, 8).to_string()])
            .args([
                "--reasoning",
                "off",
                "--no-ui",
                "--offline",
                "--log-disable",
            ])
            .env("LLAMA_API_KEY", &key)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
            command.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
        }
        let process = command
            .spawn()
            .context("Could not start the summary model")?;
        on_start(&process);
        let mut model = Self {
            process,
            url: format!("http://127.0.0.1:{port}"),
            key,
            agent: ureq::AgentBuilder::new()
                .timeout_read(Duration::from_secs(30 * 60))
                .build(),
        };
        model.wait_until_ready()?;
        Ok(model)
    }

    fn wait_until_ready(&mut self) -> Result<()> {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(180) {
            if let Some(status) = self.process.try_wait()? {
                // STATUS_DLL_NOT_FOUND
                if status.code() == Some(0xC000_0135_u32 as i32) {
                    bail!(
                        "Windows is missing the Visual C++ runtime that summaries need. Install \
                         it from https://aka.ms/vs/17/release/vc_redist.x64.exe, then try again"
                    );
                }
                bail!("The summary model stopped unexpectedly ({status})");
            }
            if self
                .agent
                .get(&format!("{}/health", self.url))
                .call()
                .is_ok()
            {
                return Ok(());
            }
            sleep(Duration::from_millis(250));
        }
        bail!("The summary model took too long to start")
    }

    fn ask(&self, task: &str, max_tokens: u32, schema: Option<Value>) -> Result<String> {
        let mut request = json!({
            "messages": [
                {"role": "system", "content": RULES},
                {"role": "user", "content": task}
            ],
            "max_tokens": max_tokens,
            "temperature": 0.2
        });
        if let Some(schema) = schema {
            request["response_format"] =
                json!({"type": "json_schema", "json_schema": {"name": "notes", "schema": schema}});
        }
        let answer: Value = self
            .agent
            .post(&format!("{}/v1/chat/completions", self.url))
            .set("Authorization", &format!("Bearer {}", self.key))
            .send_json(request)
            .context("The summary model didn't answer")?
            .into_json()?;
        answer["choices"][0]["message"]["content"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| anyhow!("The summary model gave no answer"))
    }
}

impl Drop for Model {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

fn engine_path(folder: &Path) -> PathBuf {
    folder
        .join(ENGINE_NAME)
        .join(format!("llama-server{}", std::env::consts::EXE_SUFFIX))
}

/// Unpredictable enough for a key that lives for a few minutes on this PC.
fn random() -> u128 {
    use std::hash::{BuildHasher, Hasher, RandomState};
    let half = || RandomState::new().build_hasher().finish() as u128;
    half() << 64 | half()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meeting::Line;

    #[test]
    fn writes_transcript_by_speaker() {
        let mut m = Meeting::new(1);
        for (speaker, text) in [
            (Speaker::You, "Hi."),
            (Speaker::You, "Ready?"),
            (Speaker::Others, "Yes."),
        ] {
            let start_ms = m.lines.len() as u64 * 10_000;
            m.add(Line {
                speaker,
                start_ms,
                end_ms: start_ms + 1,
                text: text.into(),
            });
        }
        assert_eq!(transcript(&m), "You: Hi. Ready?\nOthers: Yes.");
    }

    #[test]
    fn splits_long_text_without_losing_any() {
        let text = "word ".repeat(1000);
        let parts = chunks(&text, 600);
        assert!(parts.len() > 8 && parts.iter().all(|p| p.len() <= 600));
        assert_eq!(parts.concat(), text);
        assert!(chunks("", 10).is_empty());
    }

    #[test]
    fn reads_the_answer() {
        let (title, notes) = parse(
            r#"{"title":" Launch ","summary":"S","key_points":["a"],"decisions":[],"action_items":["You: b"]}"#,
        )
        .unwrap();
        assert_eq!(title, "Launch");
        assert_eq!(notes.action_items, ["You: b"]);
        assert!(parse("oops").is_err());
    }
}
