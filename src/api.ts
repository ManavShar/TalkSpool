import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useState } from "react";

// These mirror the Rust types in status.rs, library.rs and text.rs.
export type Status = { error: string | null } & (
  | { phase: "downloading"; percent: number }
  | { phase: "needs_model" | "loading" | "failed" | "ready" | "recording" | "transcribing" }
);
export type Term = { word: string; heard_as: string[] };
export type Entry = {
  id: number;
  at: number;
  text: string;
  corrections: { heard: string; used: string }[];
  audio_ms: number;
  transcribe_ms: number;
};
export type Library = { history: Entry[]; dictionary: Term[]; remove_fillers: boolean };

export function useEvent<T>(name: string, handler: (payload: T) => void) {
  useEffect(() => {
    const subscription = listen<T>(name, (event) => handler(event.payload));
    return () => void subscription.then((unlisten) => unlisten());
    // Handlers only use state setters, so the first one stays valid.
  }, [name]);
}

/** A value kept by the Rust side: fetched once, then updated by events. */
export function useLive<T>(event: string, command: string) {
  const [value, setValue] = useState<T>();
  useEffect(() => {
    // Subscribe first, then fetch, so no change is missed in between.
    const subscription = listen<T>(event, (e) => setValue(e.payload));
    subscription.then(() => invoke<T>(command)).then(setValue);
    return () => void subscription.then((unlisten) => unlisten());
  }, [event, command]);
  return value;
}
