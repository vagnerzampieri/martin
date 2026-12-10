import { describe, it, expect } from "vitest";
import { formatSrtTime, toSrt, toMarkdown, toPlainText, defaultExportFilename, ensureExtension } from "./export.js";
import { formatDate, formatDuration } from "./format.js";

const labels = { summary: "Resumo", transcription: "Transcrição" };
const base = { title: "Aula 1", text: "Olá mundo.", language: "pt", duration_secs: 75, created_at: "2026-12-09 14:03:00", summary: null };

describe("formatSrtTime", () => {
  it("formats zero", () => expect(formatSrtTime(0)).toBe("00:00:00,000"));
  it("formats under a second", () => expect(formatSrtTime(450)).toBe("00:00:00,450"));
  it("formats over an hour", () => expect(formatSrtTime(3723004)).toBe("01:02:03,004"));
});

describe("toSrt", () => {
  it("formats one cue with trimmed text", () =>
    expect(toSrt([{ start_ms: 0, end_ms: 1500, text: " Olá." }])).toBe("1\n00:00:00,000 --> 00:00:01,500\nOlá.\n"));
  it("numbers cues and separates them with a blank line", () =>
    expect(toSrt([{ start_ms: 0, end_ms: 1000, text: " A" }, { start_ms: 1000, end_ms: 2500, text: " B" }]))
      .toBe("1\n00:00:00,000 --> 00:00:01,000\nA\n\n2\n00:00:01,000 --> 00:00:02,500\nB\n"));
});

describe("toMarkdown", () => {
  const meta = `${formatDate(base.created_at)} · pt · ${formatDuration(75)}`;
  it("omits the summary section without a summary", () =>
    expect(toMarkdown(base, labels)).toBe(`# Aula 1\n\n${meta}\n\n## Transcrição\n\nOlá mundo.\n`));
  it("omits the summary section for an empty summary", () =>
    expect(toMarkdown({ ...base, summary: "" }, labels)).not.toContain("## Resumo"));
  it("includes the summary before the text", () =>
    expect(toMarkdown({ ...base, summary: "Curto." }, labels))
      .toBe(`# Aula 1\n\n${meta}\n\n## Resumo\n\nCurto.\n\n## Transcrição\n\nOlá mundo.\n`));
});

describe("toPlainText", () => {
  it("returns the text with a trailing newline", () => expect(toPlainText(base)).toBe("Olá mundo.\n"));
});

describe("defaultExportFilename", () => {
  it("slugs accents and symbols", () =>
    expect(defaultExportFilename("Reunião: Café & Ação!", "2026-12-09 14:03:00", "markdown")).toBe("reuniao-cafe-acao-2026-12-09.md"));
  it("falls back to martin for an empty title", () =>
    expect(defaultExportFilename("", "2026-12-09 14:03:00", "text")).toBe("martin-2026-12-09.txt"));
  it("falls back to martin for a symbols-only title", () =>
    expect(defaultExportFilename("🎙️ !!!", "2026-12-09 14:03:00", "srt")).toBe("martin-2026-12-09.srt"));
});

describe("ensureExtension", () => {
  it("adds a missing extension", () => expect(ensureExtension("/home/a/notes", "markdown")).toBe("/home/a/notes.md"));
  it("keeps a present extension", () => expect(ensureExtension("/home/a/notes.srt", "srt")).toBe("/home/a/notes.srt"));
  it("is case-insensitive", () => expect(ensureExtension("/home/a/NOTES.TXT", "text")).toBe("/home/a/NOTES.TXT"));
});
