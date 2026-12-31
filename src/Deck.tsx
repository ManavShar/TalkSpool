import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { type Status, useEvent } from "./api";

const SEGMENTS = 14;

const LABELS: Record<Status["phase"], string> = {
  needs_model: "Set up",
  downloading: "Downloading",
  loading: "Warming up",
  failed: "Not available",
  ready: "Ready",
  recording: "Recording",
  transcribing: "Transcribing",
};

/** The recorder itself: cassette, level meter and the talk button. */
export function Deck({ status, meeting, onMeeting }: { status: Status; meeting: number | null; onMeeting: () => void }) {
  const { phase } = status;
  const recording = phase === "recording";
  const [level, setLevel] = useState(0);
  const [meetingLevel, setMeetingLevel] = useState(0);
  const [seconds, setSeconds] = useState(0);
  useEvent<number>("level", setLevel);
  useEvent<number>("meeting-level", (level) => setMeetingLevel(level));

  useEffect(() => {
    if (!recording) return setLevel(0);
    const start = Date.now();
    setSeconds(0);
    const timer = setInterval(() => setSeconds(Math.floor((Date.now() - start) / 1000)), 200);
    return () => clearInterval(timer);
  }, [recording]);

  const shownLevel = recording ? level : meeting ? meetingLevel : 0;
  return (
    <aside className={`deck ${phase} ${meeting ? "in-meeting" : ""}`}>
      <div className="brand">TalkSpool</div>

      <div className="window" aria-hidden="true">
        <svg viewBox="0 0 240 150">
          <rect className="shell" x="4" y="4" width="232" height="142" rx="9" />
          <rect className="label" x="18" y="16" width="204" height="88" rx="5" />
          <path className="rule" d="M30 34H210" />
          <rect className="stripe" x="18" y="84" width="204" height="10" />
          <rect className="hub" x="50" y="44" width="140" height="36" rx="18" />
          {[73, 167].map((x) => (
            <g key={x} className="reel" style={{ transformOrigin: `${x}px 62px` }}>
              <circle cx={x} cy="62" r="13" />
              {[0, 60, 120, 180, 240, 300].map((angle) => (
                <rect key={angle} x={x - 1.5} y="50" width="3" height="5" transform={`rotate(${angle} ${x} 62)`} />
              ))}
            </g>
          ))}
          <path className="shell-edge" d="M52 146 60 116H180L188 146" />
        </svg>
      </div>

      <div className="readout">
        <span role="status">{LABELS[phase]}</span>
        <span className="counter" aria-label={`${seconds} seconds`}>{String(seconds).padStart(3, "0")}</span>
      </div>
      <div className="meter" aria-hidden="true">
        {Array.from({ length: SEGMENTS }, (_, i) => (
          <i key={i} className={shownLevel * SEGMENTS > i ? "on" : ""} />
        ))}
      </div>

      <button
        className="talk"
        aria-pressed={recording}
        disabled={!recording && phase !== "ready"}
        onClick={() => invoke("press_record")}
      >
        {recording ? "Stop" : "Record"}
      </button>
      {meeting && <button className="on-air" onClick={onMeeting}>Recording a meeting</button>}
      <p className="hint">
        In any app, hold <kbd>Ctrl</kbd> <kbd>Win</kbd> and talk. Let go to paste. Or click the floating button.
      </p>
    </aside>
  );
}
