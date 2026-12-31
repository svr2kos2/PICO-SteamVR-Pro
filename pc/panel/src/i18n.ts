import { messages } from "./messages.ts";

export const languages = ["en", "zh", "ja", "ko"] as const;
export type Language = typeof languages[number];
export const storageKey = "psvrp.language";

export function resolveLanguage(choice: string | null, system: string): Language {
  const code = choice || system.toLowerCase().split(/[-_]/)[0];
  return languages.find(item => item === code) ?? "en";
}

export const preference = typeof window === "undefined" ? "" : localStorage.getItem(storageKey) ?? "";
export const locale = resolveLanguage(preference, typeof window === "undefined" ? "zh" : navigator.language);
if (typeof document !== "undefined") document.documentElement.lang = locale === "zh" ? "zh-Hans" : locale;

export function translate(language: Language, key: keyof typeof messages, ...args: unknown[]): string {
  const row = messages[key];
  return (row[languages.indexOf(language)] || row[0]).replace(/\{(\d+)\}/g, (_, index) => String(args[index]));
}

export function msg(key: keyof typeof messages, ...args: unknown[]): string {
  return translate(locale, key, ...args);
}

const plural = new Intl.PluralRules(locale);
export function quantity(count: number, one: keyof typeof messages, other: keyof typeof messages) {
  return msg(plural.select(count) === "one" ? one : other);
}

// Core and third-party diagnostics are free-form. Keep them intact after the localized action.
export function diagnostic(detail: unknown, action: string) {
  const reason = typeof detail === "string" ? detail.trim() : "";
  if (!reason || reason === action) return action;
  return locale === "zh" ? reason : action + " · " + reason;
}
