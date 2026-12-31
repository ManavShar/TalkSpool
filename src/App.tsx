import { invoke } from "@tauri-apps/api/core";
import { type FormEvent, useState } from "react";
import { type Entry, type Library, type MeetingsOverview, type Run, type Status, type Term, useLive } from "./api";
import { Deck } from "./Deck";
import { Meetings } from "./Meetings";

const TABS = ["History", "Meetings", "Dictionary", "Settings"] as const;

export function App() {
  const status = useLive<Status>("status", "get_status");
  const library = useLive<Library>("library", "get_library");
  const meetings = useLive<MeetingsOverview>("meetings", "get_meetings");
  const [tab, setTab] = useState<(typeof TABS)[number]>("History");
  const [problem, setProblem] = useState<string>();
  if (!status || !library || !meetings) return null;

  const run = (command: string, args?: Record<string, unknown>) => {
    setProblem(undefined);
    invoke(command, args).catch((error) => setProblem(String(error)));
  };
  const error = problem ?? status.error ?? meetings.error;
  const settingUp = ["needs_model", "downloading", "failed"].includes(status.phase);

  return (
    <>
      <Deck status={status} meeting={meetings.recording} onMeeting={() => setTab("Meetings")} />
      <main>
        {error && <p className="error" role="alert">{error}</p>}
        {settingUp ? <Setup status={status} /> : (
          <>
            <nav>
              {TABS.map((name) => (
                <button key={name} aria-current={tab === name ? "page" : undefined} onClick={() => setTab(name)}>
                  {name}
                </button>
              ))}
            </nav>
            {tab === "History" && <History entries={library.history} run={run} />}
            {tab === "Meetings" && <Meetings overview={meetings} ready={status.phase !== "loading"} run={run} />}
            {tab === "Dictionary" && <Dictionary terms={library.dictionary} run={run} />}
            {tab === "Settings" && <Settings library={library} run={run} />}
          </>
        )}
      </main>
    </>
  );
}

function Setup({ status }: { status: Status }) {
  if (status.phase === "downloading") {
    return (
      <section className="setup">
        <h1>Downloading the speech model</h1>
        <progress max={100} value={status.percent} />
        <p>{status.percent}% of 490 MB</p>
      </section>
    );
  }
  const failed = status.phase === "failed";
  return (
    <section className="setup">
      <h1>{failed ? "The speech model didn't load" : "One download to go"}</h1>
      <p>TalkSpool transcribes on this PC, so your voice never leaves it. It needs a 490 MB speech model, which takes about 670 MB of disk space.</p>
      <button className="primary" onClick={() => invoke("install_model")}>
        {failed ? "Try again" : "Download speech model"}
      </button>
    </section>
  );
}

const when = new Intl.DateTimeFormat(undefined, { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" });
const seconds = (ms: number) => `${(ms / 1000).toFixed(1)} s`;

function History({ entries, run }: { entries: Entry[]; run: Run }) {
  const [copied, setCopied] = useState<number>();
  const [draft, setDraft] = useState<{ id: number; text: string }>();
  if (!entries.length) {
    return <p className="empty">Nothing recorded yet. Press Record, or hold Ctrl and Win in any app and start talking.</p>;
  }
  const copy = (entry: Entry) =>
    navigator.clipboard.writeText(entry.text).then(() => {
      setCopied(entry.id);
      setTimeout(() => setCopied(undefined), 1500);
    });
  return (
    <ul className="rows">
      {entries.map((entry) => (
        <li key={entry.id}>
          <div>
            {draft?.id === entry.id ? (
              <form className="correct" onSubmit={(e) => { e.preventDefault(); run("edit_entry", draft); setDraft(undefined); }}>
                <textarea aria-label="Corrected text" autoFocus rows={3} value={draft.text} onChange={(e) => setDraft({ ...draft, text: e.target.value })} />
                <div className="actions">
                  <button>Save</button>
                  <button type="button" onClick={() => setDraft(undefined)}>Cancel</button>
                </div>
              </form>
            ) : <p className="said">{entry.text}</p>}
            {entry.corrections.map((c, i) => (
              <p className="fixed" key={i}>Corrected “{c.heard}” to {c.used}</p>
            ))}
            <p className="meta">
              {when.format(entry.at)}
              <span title="Time taken to transcribe">{seconds(entry.audio_ms)} transcribed in {seconds(entry.transcribe_ms)}</span>
            </p>
          </div>
          <div className="actions">
            <button onClick={() => copy(entry)}>{copied === entry.id ? "Copied" : "Copy"}</button>
            <button onClick={() => setDraft({ id: entry.id, text: entry.text })}>Correct</button>
            <button onClick={() => run("delete_entry", { id: entry.id })}>Delete</button>
          </div>
        </li>
      ))}
    </ul>
  );
}

function Dictionary({ terms, run }: { terms: Term[]; run: Run }) {
  const [word, setWord] = useState("");
  const [heard, setHeard] = useState("");
  const save = (event: FormEvent) => {
    event.preventDefault();
    run("save_term", { word, heardAs: heard.split(",") });
    setWord("");
    setHeard("");
  };
  return (
    <>
      <p className="intro">When you fix a misheard name or term right after dictating, it's added here. You can also add words yourself, with what the recorder writes instead.</p>
      <form onSubmit={save}>
        <label>Spell it like this<input value={word} onChange={(e) => setWord(e.target.value)} placeholder="Claude Code" required /></label>
        <label>It hears (optional)<input value={heard} onChange={(e) => setHeard(e.target.value)} placeholder="claw code, clod code" /></label>
        <button className="primary">Save word</button>
      </form>
      {terms.length > 0 && (
        <ul className="rows">
          {terms.map((term) => (
            <li key={term.word}>
              <div>
                <p className="said">{term.word}{term.learned && <span className="tag">Learned</span>}</p>
                {term.heard_as.length > 0 && <p className="meta">Also fixes {term.heard_as.join(", ")}</p>}
              </div>
              <div className="actions">
                <button onClick={() => { setWord(term.word); setHeard(term.heard_as.join(", ")); }}>Edit</button>
                <button onClick={() => run("delete_term", { word: term.word })}>Delete</button>
              </div>
            </li>
          ))}
        </ul>
      )}
    </>
  );
}

function Settings({ library, run }: { library: Library; run: Run }) {
  const [confirming, setConfirming] = useState(false);
  const count = library.history.length;
  return (
    <div className="settings">
      <label className="check">
        <input
          type="checkbox"
          checked={library.show_bar}
          onChange={(e) => run("set_show_bar", { on: e.target.checked })}
        />
        <span>
          Keep the floating button on screen
          <small>Click it to dictate hands-free in any app. It hides during full-screen videos, games and presentations.</small>
        </span>
      </label>
      <label className="check">
        <input
          type="checkbox"
          checked={library.remove_fillers}
          onChange={(e) => run("set_remove_fillers", { on: e.target.checked })}
        />
        <span>
          Remove “um” and “uh”
          <small>Turn this off if you dictate in German or Portuguese, where “um” is a real word.</small>
        </span>
      </label>
      <label className="check">
        <input
          type="checkbox"
          checked={library.learn_words}
          onChange={(e) => run("set_learn_words", { on: e.target.checked })}
        />
        <span>
          Learn from my corrections
          <small>For a few minutes after pasting, TalkSpool checks that text field for words you fix. It never reads password fields, and nothing leaves this PC. Some apps don't allow it; there, use Correct in History.</small>
        </span>
      </label>
      <div>
        <p>History<small>The last 500 dictations are kept in a file on this PC. Audio is never saved.</small></p>
        {confirming ? (
          <div className="actions">
            <button className="danger" onClick={() => { run("clear_history"); setConfirming(false); }}>
              Delete {count} {count === 1 ? "dictation" : "dictations"}
            </button>
            <button onClick={() => setConfirming(false)}>Keep them</button>
          </div>
        ) : (
          <button className="plain" disabled={!count} onClick={() => setConfirming(true)}>Clear history…</button>
        )}
      </div>
    </div>
  );
}
