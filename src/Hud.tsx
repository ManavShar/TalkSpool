import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { type HudView, useEvent, useLive } from "./api";

const BARS = 28;
const SILENT: number[] = Array(BARS).fill(0);

/** The floating bar shown over other apps. */
export function Hud() {
  const hud = useLive<HudView>("hud", "get_hud");
  const [levels, setLevels] = useState(SILENT);
  useEvent<number>("level", (level) => setLevels((old) => [...old.slice(1), level]));
  useEffect(() => { if (hud?.view === "recording") setLevels(SILENT); }, [hud?.view]);

  // Runs before any click, while the app being typed in still has focus.
  const hover = () => invoke("hover_bar");

  if (!hud || hud.view === "hidden") return null;
  if (hud.view === "notice") return <div className="pill notice">{hud.message}</div>;
  if (hud.view === "idle") {
    return (
      <button
        className="rest"
        aria-label="Start dictating"
        title="Click to dictate, or hold Ctrl + Win"
        onPointerEnter={hover}
        onClick={() => invoke("press_bar")}
      />
    );
  }

  const wave = (
    <div className="wave">
      {levels.map((level, i) => <i key={i} style={{ height: `${10 + level * 90}%` }} />)}
    </div>
  );
  if (hud.view === "recording" && hud.hands_free) {
    return (
      <div className="pill hands-free" onPointerEnter={hover}>
        <button className="round" aria-label="Cancel" title="Cancel" onClick={() => invoke("cancel_dictation")}>
          <svg viewBox="0 0 14 14"><path d="M2 2l10 10M12 2L2 12" /></svg>
        </button>
        {wave}
        <button className="round done" aria-label="Finish" title="Finish" onClick={() => invoke("press_bar")}>
          <svg viewBox="0 0 14 14"><rect x="2" y="2" width="10" height="10" rx="1.5" /></svg>
        </button>
      </div>
    );
  }
  return (
    <div className={hud.view === "transcribing" ? "pill busy" : "pill"}>
      <span className="lamp" />
      {wave}
    </div>
  );
}
