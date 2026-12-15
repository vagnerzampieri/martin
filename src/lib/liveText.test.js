import { describe, expect, it } from "vitest";
import { appendLiveText } from "./liveText.js";

describe("appendLiveText", () => {
    it("replaces what is shown with the first piece of a run", () => {
        const shown = appendLiveText("Antes.", {
            text: "Antes.\n\ndepois",
            first: true,
        });
        expect(shown).toBe("Antes.\n\ndepois");
    });

    it("appends later pieces as they come, separator included", () => {
        const shown = appendLiveText("Olá", { text: " mundo", first: false });
        expect(shown).toBe("Olá mundo");
    });

    it("keeps the text when an event has none", () => {
        expect(appendLiveText("Olá", { first: true })).toBe("Olá");
        expect(appendLiveText("Olá", undefined)).toBe("Olá");
    });
});
