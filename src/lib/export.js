import { formatDate, formatDuration } from "./format.js";

/** @typedef {"markdown" | "text" | "srt"} ExportFormat */
/** @typedef {{ start_ms: number, end_ms: number, text: string }} Segment */
/**
 * @typedef {{ title: string, text: string, language: string, duration_secs: number,
 *   created_at: string, summary?: string | null }} ExportableTranscription
 */

export const EXTENSIONS = { markdown: "md", text: "txt", srt: "srt" };

/** @param {number} n @param {number} width */
const pad = (n, width) => String(n).padStart(width, "0");

/** @param {number} ms */
export function formatSrtTime(ms) {
  const hours = Math.floor(ms / 3_600_000);
  const minutes = Math.floor((ms % 3_600_000) / 60_000);
  const seconds = Math.floor((ms % 60_000) / 1000);
  return `${pad(hours, 2)}:${pad(minutes, 2)}:${pad(seconds, 2)},${pad(ms % 1000, 3)}`;
}

/** @param {Segment[]} segments */
export function toSrt(segments) {
  return segments
    .map(
      (s, i) =>
        `${i + 1}\n${formatSrtTime(s.start_ms)} --> ${formatSrtTime(s.end_ms)}\n${s.text.trim()}\n`,
    )
    .join("\n");
}

/**
 * @param {ExportableTranscription} t
 * @param {{ summary: string, transcription: string }} labels translated section headings
 */
export function toMarkdown(t, labels) {
  const meta = `${formatDate(t.created_at)} · ${t.language} · ${formatDuration(t.duration_secs)}`;
  const parts = [`# ${t.title}`, meta];
  if (t.summary) parts.push(`## ${labels.summary}`, t.summary);
  parts.push(`## ${labels.transcription}`, t.text);
  return parts.join("\n\n") + "\n";
}

/** @param {ExportableTranscription} t */
export function toPlainText(t) {
  return `${t.text}\n`;
}

/** @param {string} title */
function slugify(title) {
  return title
    .normalize("NFD")
    .replace(/\p{Diacritic}/gu, "")
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "");
}

/**
 * @param {string} title
 * @param {string} createdAt SQLite timestamp, "YYYY-MM-DD HH:MM:SS"
 * @param {ExportFormat} format
 */
export function defaultExportFilename(title, createdAt, format) {
  const slug = slugify(title) || "martin";
  return `${slug}-${createdAt.slice(0, 10)}.${EXTENSIONS[format]}`;
}

/**
 * The save dialog may hand back a bare name when the user types one without the extension.
 * @param {string} path
 * @param {ExportFormat} format
 */
export function ensureExtension(path, format) {
  const ext = `.${EXTENSIONS[format]}`;
  return path.toLowerCase().endsWith(ext) ? path : path + ext;
}
