import { createSubscriber } from "svelte/reactivity";
import { messages } from "./messages.ts";

export const languages = ["en", "zh", "ja", "ko"] as const;
export type Language = typeof languages[number];
const storageKey = "psvrp.language";

export function resolveLanguage(choice: string | null, system: string): Language {
  const code = choice || system.toLowerCase().split(/[-_]/)[0];
  return languages.find(item => item === code) ?? "en";
}

// Track reads from both Svelte templates and plain TS model helpers.
const saved = typeof window === "undefined" ? null : localStorage.getItem(storageKey);
export const preference = languages.find(code => code === saved) ?? "";
let active = resolveLanguage(preference, typeof window === "undefined" ? "zh" : navigator.language);
let invalidate: (() => void) | undefined;
const subscribe = createSubscriber(update => {
  invalidate = update;
  return () => { invalidate = undefined; };
});

export function locale() {
  subscribe();
  return active;
}

export function setLanguage(value: string) {
  if (value) localStorage.setItem(storageKey, value);
  else localStorage.removeItem(storageKey);
  active = resolveLanguage(value, navigator.language);
  document.documentElement.lang = active === "zh" ? "zh-Hans" : active;
  invalidate?.();
}

type Message = keyof typeof messages;
export function translate(language: Language, key: Message, ...args: unknown[]): string {
  const row = messages[key];
  return (row[languages.indexOf(language)] || row[0]).replace(/\{(\d+)\}/g, (_, index) => String(args[index]));
}

export function msg(key: Message, ...args: unknown[]): string {
  return translate(locale(), key, ...args);
}

export function quantity(count: number, one: Message, other: Message) {
  return msg(new Intl.PluralRules(locale()).select(count) === "one" ? one : other);
}

export function diagnostic(detail: unknown, action: string) {
  const reason = typeof detail === "string" ? detail.trim() : "";
  return reason || action;
}
