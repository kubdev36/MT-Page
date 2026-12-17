"use client";

import { useSyncExternalStore } from "react";

const STORAGE_KEY = "mtm.sound";
/** Many customers writing at once must not become a continuous noise. */
const MIN_GAP_MS = 3000;

const listeners = new Set<() => void>();
const enabled = () => localStorage.getItem(STORAGE_KEY) !== "off";

export const useSound = () =>
  useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    enabled,
    () => true,
  );

export function setSound(on: boolean) {
  localStorage.setItem(STORAGE_KEY, on ? "on" : "off");
  listeners.forEach((l) => l());
  if (on) void ring();
}

let lastAt = -Infinity;

export function alertNewMessage() {
  if (!enabled() || performance.now() - lastAt < MIN_GAP_MS) return;
  lastAt = performance.now();
  void ring();
}

let audio: AudioContext | undefined;

/** Two short notes. Silent until the agent has clicked somewhere on the page: browsers require it. */
async function ring() {
  audio ??= new AudioContext();
  // Without a click so far this never settles, and the notes must not all play at the first one.
  if (audio.state !== "running") await Promise.race([audio.resume(), new Promise((r) => setTimeout(r, 300))]);
  if (audio.state !== "running") return;
  [880, 1175].forEach((frequency, i) => {
    const at = audio!.currentTime + i * 0.13;
    const note = audio!.createOscillator();
    const volume = audio!.createGain();
    note.frequency.value = frequency;
    volume.gain.setValueAtTime(0.0001, at);
    volume.gain.exponentialRampToValueAtTime(0.18, at + 0.015);
    volume.gain.exponentialRampToValueAtTime(0.0001, at + 0.25);
    note.connect(volume).connect(audio!.destination);
    note.start(at);
    note.stop(at + 0.26);
  });
}
