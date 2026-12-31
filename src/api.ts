import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useState } from "react";

// These mirror the Rust types in status.rs, library.rs, text.rs, meeting.rs, meetings.rs and hud.rs.
export type Status = { error: string | null } & (
  | { phase: "downloading"; percent: number }
  | { phase: "needs_model" | "loading" | "failed" | "ready" | "recording" | "transcribing" }
);
export type Term = { word: string; heard_as: string[]; learned: boolean };
export type Entry = {
  id: number;
  at: number;
  text: string;
  corrections: { heard: string; used: string }[];
  audio_ms: number;
  transcribe_ms: number;
};
export type Library = { history: Entry[]; dictionary: Term[]; remove_fillers: boolean; learn_words: boolean; show_bar: boolean };
export type HudView =
  | { view: "hidden" | "idle" | "transcribing" }
  | { view: "recording"; hands_free: boolean }
  | { view: "notice"; message: string };
export type MeetingsOverview = {
  recording: number | null;
  finishing: number | null;
  summarizing: number | null;
  model: { state: "missing" | "ready" } | { state: "downloading"; percent: number };
  error: string | null;
  meetings: { id: number; title: string; duration_ms: number; has_notes: boolean }[];
};
export type Meeting = {
  id: number;
  title: string;
  duration_ms: number;
  lines: { speaker: "you" | "others"; start_ms: number; end_ms: number; text: string }[];
  notes: { summary: string; key_points: string[]; decisions: string[]; action_items: string[] } | null;
};

/** Sends a command to the Rust side, showing any error in the window. */
export type Run = (command: string, args?: Record<string, unknown>) => void;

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
