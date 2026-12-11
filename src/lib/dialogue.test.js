import { describe, expect, it } from "vitest";
import { toTurns } from "./dialogue.js";
import { translations } from "./i18n.js";

/** @param {"you" | "others" | null} speaker @param {string} text */
const said = (speaker, text) => ({ start_ms: 0, end_ms: 0, text, speaker });

describe("toTurns", () => {
    it("is empty when no segment has a speaker", () => {
        expect(toTurns([said(null, "a"), said(null, "b")])).toEqual([]);
    });

    it("merges consecutive segments of a speaker into one turn", () => {
        expect(toTurns([said("you", "a"), said("you", "b"), said("others", "c")])).toEqual([
            { speaker: "you", text: "a b" },
            { speaker: "others", text: "c" },
        ]);
    });

    it("lets unlabelled segments continue the turn", () => {
        expect(toTurns([said("others", "a"), said(null, "b"), said("you", "c")])).toEqual([
            { speaker: "others", text: "a b" },
            { speaker: "you", text: "c" },
        ]);
    });

    it("keeps leading unlabelled segments as a turn without speaker", () => {
        expect(toTurns([said(null, "x"), said("you", "y")])).toEqual([
            { speaker: null, text: "x" },
            { speaker: "you", text: "y" },
        ]);
    });
});

describe("translations", () => {
    it.each(["pt", "en"])("names both speakers in %s", (lang) => {
        expect(translations[lang].speakerYou).toBeTruthy();
        expect(translations[lang].speakerOthers).toBeTruthy();
    });
});
