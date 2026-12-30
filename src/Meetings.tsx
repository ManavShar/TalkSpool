import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { type Meeting, type MeetingsOverview, type Run, useEvent } from "./api";

const date = new Intl.DateTimeFormat(undefined, { weekday: "short", month: "short", day: "numeric", hour: "numeric", minute: "2-digit" });

function clock(ms: number) {
  const total = Math.floor(ms / 1000);
  const [h, m, s] = [Math.floor(total / 3600), Math.floor(total / 60) % 60, total % 60];
  return `${h ? `${h}:${String(m).padStart(2, "0")}` : m}:${String(s).padStart(2, "0")}`;
}

const titleOf = (meeting: { id: number; title: string }) => meeting.title || `Meeting on ${date.format(meeting.id)}`;

export function Meetings({ overview, ready, run }: { overview: MeetingsOverview; ready: boolean; run: Run }) {
  const { recording, finishing, summarizing } = overview;
  const active = recording ?? finishing;
  const [open, setOpen] = useState<number | null>(active);
  // A meeting that starts while this is showing opens by itself.
  useEffect(() => { if (recording) setOpen(recording); }, [recording]);

  const shown = overview.meetings.find((m) => m.id === open);
  if (shown) {
    return <Detail key={shown.id} id={shown.id} overview={overview} run={run} onClose={() => setOpen(null)} />;
  }

  return (
    <>
      <div className="lead">
        <p className="intro">
          Records your microphone and the sound of the call, from any app. Nothing joins the call, so tell people you're recording.
          Your microphone is recorded even while you're muted in the call.
        </p>
        <button className="primary" disabled={!ready || active !== null} onClick={() => run("start_meeting")}>Start meeting</button>
      </div>
      <SummaryModel overview={overview} />
      {overview.meetings.length > 0 && (
        <ul className="rows">
          {overview.meetings.map((meeting) => (
            <li key={meeting.id}>
              <button className="open" onClick={() => setOpen(meeting.id)}>
                <span className="said">{titleOf(meeting)}</span>
                <span className="meta">
                  {meeting.title && <span>{date.format(meeting.id)}</span>}
                  <span>{clock(meeting.duration_ms)}</span>
                  <span>
                    {meeting.id === recording ? "Recording" : meeting.id === finishing ? "Finishing the transcript"
                      : meeting.id === summarizing ? "Writing summary" : meeting.has_notes ? "Summary ready" : "Transcript only"}
                  </span>
                </span>
              </button>
            </li>
          ))}
        </ul>
      )}
    </>
  );
}

function SummaryModel({ overview: { model } }: { overview: MeetingsOverview }) {
  if (model.state === "ready") return null;
  return (
    <div className="offer">
      {model.state === "downloading" ? (
        <>
          <p>Downloading the summary model: {model.percent}%</p>
          <progress max={100} value={model.percent} />
        </>
      ) : (
        <>
          <p>
            Want summaries too?
            <small>They need a second model, which also runs on this PC: a 3 GB download that uses about 4 GB of memory while it writes.</small>
          </p>
          <button className="primary" onClick={() => invoke("install_summary_model")}>Download</button>
        </>
      )}
    </div>
  );
}

function Detail({ id, overview, run, onClose }: { id: number; overview: MeetingsOverview; run: Run; onClose: () => void }) {
  const [meeting, setMeeting] = useState<Meeting>();
  const [title, setTitle] = useState<string>();
  const [copied, setCopied] = useState(false);
  const [confirming, setConfirming] = useState(false);
  const live = overview.recording === id;
  const busy = overview.summarizing === id;

  // The overview changes whenever a meeting is renamed, finished or summarised.
  useEffect(() => {
    invoke<Meeting>("get_meeting", { id }).then(setMeeting, () => onClose());
  }, [id, overview]);
  useEvent<Meeting>("meeting", (m) => { if (m.id === id) setMeeting(m); });
  if (!meeting) return null;

  const { notes, lines } = meeting;
  const copy = () =>
    navigator.clipboard.writeText(asText(meeting)).then(() => {
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    });
  const rename = () => {
    if (title !== undefined && title !== meeting.title) run("rename_meeting", { id, title });
    setTitle(undefined);
  };

  return (
    <article className="meeting">
      <button className="plain" onClick={onClose}>All meetings</button>
      <input
        className="title"
        aria-label="Meeting title"
        value={title ?? titleOf(meeting)}
        onFocus={() => setTitle(meeting.title)}
        onChange={(e) => setTitle(e.target.value)}
        onBlur={rename}
        onKeyDown={(e) => e.key === "Enter" && e.currentTarget.blur()}
      />
      <p className="meta">
        <span>{date.format(id)}</span>
        {!live && <span>{clock(meeting.duration_ms)}</span>}
      </p>

      {live ? (
        <button className="primary stop" onClick={() => run("stop_meeting")}>Stop meeting</button>
      ) : overview.finishing === id ? (
        <p className="working" role="status">Transcribing the last few words…</p>
      ) : (
        <div className="actions">
          {confirming ? (
            <>
              <button className="danger" onClick={() => { run("delete_meeting", { id }); onClose(); }}>Delete for good</button>
              <button onClick={() => setConfirming(false)}>Keep it</button>
            </>
          ) : (
            <>
              <button onClick={copy}>{copied ? "Copied" : notes ? "Copy summary and transcript" : "Copy transcript"}</button>
              {overview.model.state === "ready" && !busy && (
                <button disabled={overview.summarizing !== null} onClick={() => run("summarize_meeting", { id })}>
                  {notes ? "Summarize again" : "Summarize"}
                </button>
              )}
              {!busy && <button onClick={() => setConfirming(true)}>Delete…</button>}
            </>
          )}
        </div>
      )}

      {busy && <p className="working" role="status">Writing the summary. Long meetings can take several minutes, and you can keep working.</p>}
      {!live && !notes && <SummaryModel overview={overview} />}

      {notes && !busy && (
        <section className="notes">
          <h2>Summary</h2>
          <p>{notes.summary}</p>
          <List heading="Action items" items={notes.action_items} />
          <List heading="Decisions" items={notes.decisions} />
          <List heading="Key points" items={notes.key_points} />
          <small>Written by a small AI model. Check anything important against the transcript.</small>
        </section>
      )}

      <section>
        <h2>Transcript</h2>
        {lines.length === 0 && <p className="working">{live ? "Listening. Words appear here after each pause." : "No speech was found."}</p>}
        <ol className="transcript">
          {lines.map((line) => (
            <li key={`${line.speaker}${line.start_ms}`} className={line.speaker}>
              <span className="who">{line.speaker === "you" ? "You" : "Others"}<time>{clock(line.start_ms)}</time></span>
              <p>{line.text}</p>
            </li>
          ))}
        </ol>
      </section>
    </article>
  );
}

function List({ heading, items }: { heading: string; items: string[] }) {
  if (!items.length) return null;
  return (
    <>
      <h3>{heading}</h3>
      <ul>{items.map((item, i) => <li key={i}>{item}</li>)}</ul>
    </>
  );
}

function asText(meeting: Meeting) {
  const { notes, lines } = meeting;
  const list = (heading: string, items: string[]) => (items.length ? [`${heading}\n${items.map((i) => `- ${i}`).join("\n")}`] : []);
  return [
    `${titleOf(meeting)}\n${date.format(meeting.id)}`,
    ...(notes ? [
      `Summary\n${notes.summary}`,
      ...list("Action items", notes.action_items),
      ...list("Decisions", notes.decisions),
      ...list("Key points", notes.key_points),
    ] : []),
    `Transcript\n${lines.map((l) => `[${clock(l.start_ms)}] ${l.speaker === "you" ? "You" : "Others"}: ${l.text}`).join("\n")}`,
  ].join("\n\n");
}
