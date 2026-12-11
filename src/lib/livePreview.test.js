import { describe, expect, it } from "vitest";
import {
    applySegment,
    applyStatus,
    committedText,
    emptyPreview,
    endRun,
} from "./livePreview.js";

describe("live preview state", () => {
    it("starts with no text", () => {
        const state = emptyPreview();
        expect(committedText(state)).toBe("");
        expect(state.provisional).toBe("");
        expect(state.waiting).toBe(false);
    });

    it("replaces stable and provisional text and clears waiting", () => {
        const waiting = { ...emptyPreview(), waiting: true };
        const state = applySegment(waiting, {
            stableText: "Bom dia.",
            provisionalText: "Vamos começar",
        });
        expect(state.stable).toBe("Bom dia.");
        expect(state.provisional).toBe("Vamos começar");
        expect(state.waiting).toBe(false);
    });

    it("follows the waiting and live status", () => {
        const waiting = applyStatus(emptyPreview(), { state: "waiting" });
        expect(waiting.waiting).toBe(true);
        expect(applyStatus(waiting, { state: "live" }).waiting).toBe(false);
    });

    it("moves a finished run into the runs and skips an empty one", () => {
        const state = applySegment(emptyPreview(), {
            stableText: "Bom dia.",
            provisionalText: "Vamos lá",
        });
        const ended = endRun(state);
        expect(ended.runs).toEqual(["Bom dia. Vamos lá"]);
        expect(ended.stable).toBe("");
        expect(ended.provisional).toBe("");
        expect(endRun(ended).runs).toEqual(["Bom dia. Vamos lá"]);
    });

    it("joins earlier runs and the current stable text with blank lines", () => {
        const state = {
            ...emptyPreview(),
            runs: ["Primeira.", "Segunda."],
            stable: "Terceira.",
        };
        expect(committedText(state)).toBe("Primeira.\n\nSegunda.\n\nTerceira.");
    });
});
