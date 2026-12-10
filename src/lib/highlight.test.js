import { describe, it, expect } from "vitest";
import { queryWords, findMatches, splitHighlighted, splitSnippet } from "./highlight.js";

/** @param {string} text @param {string} query */
const marked = (text, query) => findMatches(text, query).map(([s, e]) => text.slice(s, e));

describe("queryWords", () => {
    it("folds accents and case", () => {
        expect(queryWords("Reunião CAFÉ")).toEqual(["reuniao", "cafe"]);
    });

    it("returns no words for symbols only", () => {
        expect(queryWords(' "*-() ')).toEqual([]);
    });
});

describe("findMatches", () => {
    it("matches an unaccented query against accented text", () => {
        expect(marked("A Reunião de hoje", "reuniao")).toEqual(["Reunião"]);
    });

    it("matches an accented query against unaccented text", () => {
        expect(marked("a reuniao de hoje", "reunião")).toEqual(["reuniao"]);
    });

    it("matches the last word as a prefix", () => {
        expect(marked("transcrição e transcrever", "transcr")).toEqual(["transcrição", "transcrever"]);
    });

    it("matches other words whole", () => {
        expect(marked("aula e aulas de prova", "aula prova")).toEqual(["aula", "prova"]);
    });

    it("returns ranges in text order for every occurrence", () => {
        expect(findMatches("aula x aula", "aula")).toEqual([[0, 4], [7, 11]]);
    });

    it("returns nothing when no word matches", () => {
        expect(findMatches("nada aqui", "aula")).toEqual([]);
    });

    it("returns nothing for a symbols-only query", () => {
        expect(findMatches("aula", '"*')).toEqual([]);
    });
});

describe("splitHighlighted", () => {
    it("round-trips to the original text", () => {
        const text = "aula x aula fim";
        const parts = splitHighlighted(text, findMatches(text, "aula"));
        expect(parts.map((p) => p.text).join("")).toBe(text);
        expect(parts.filter((p) => p.mark).map((p) => p.text)).toEqual(["aula", "aula"]);
    });

    it("returns one unmarked part without ranges", () => {
        expect(splitHighlighted("texto", [])).toEqual([{ text: "texto", mark: false }]);
    });
});

describe("splitSnippet", () => {
    it("marks the text between STX and ETX", () => {
        expect(splitSnippet("…a \u0002aula\u0003 de…")).toEqual([
            { text: "…a ", mark: false },
            { text: "aula", mark: true },
            { text: " de…", mark: false },
        ]);
    });

    it("keeps HTML-like text as plain text", () => {
        expect(splitSnippet("<b>\u0002x\u0003</b>").map((p) => p.text).join("")).toBe("<b>x</b>");
    });
});
