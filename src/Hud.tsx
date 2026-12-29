import { useEffect, useState } from "react";
import { type Status, useEvent, useLive } from "./api";

const BARS = 28;
const SILENT: number[] = Array(BARS).fill(0);

/** The recording pill shown over other apps. */
export function Hud() {
  const status = useLive<Status>("status", "get_status");
  const [levels, setLevels] = useState(SILENT);
  const [notice, setNotice] = useState<string>();

  useEvent<number>("level", (level) => setLevels((old) => [...old.slice(1), level]));
  useEvent<string>("notice", setNotice);
  useEffect(() => {
    if (status?.phase === "recording") {
      setLevels(SILENT);
      setNotice(undefined);
    }
  }, [status?.phase]);

  const busy = status?.phase === "transcribing";
  if (notice && status?.phase !== "recording" && !busy) return <div className="pill notice">{notice}</div>;
  return (
    <div className={busy ? "pill busy" : "pill"}>
      <span className="lamp" />
      <div className="wave">
        {levels.map((level, i) => <i key={i} style={{ height: `${10 + level * 90}%` }} />)}
      </div>
    </div>
  );
}
