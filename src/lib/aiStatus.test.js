import { describe, expect, it } from "vitest";
import { summaryButton, summaryErrorKey } from "./aiStatus.js";
import { translations } from "./i18n.js";

describe("summaryButton", () => {
    it("is disabled without a reason while the status is unknown", () => {
        expect(summaryButton(null)).toEqual({ action: "disabled", reasonKey: null });
    });

    it("summarizes when a backend is ready", () => {
        expect(summaryButton({ resolution: "ready", reason: null })).toEqual({
            action: "summarize",
            reasonKey: null,
        });
    });

    it("asks for a choice when both backends are installed and none was chosen", () => {
        expect(summaryButton({ resolution: "needs_choice", reason: null })).toEqual({
            action: "choose",
            reasonKey: "aiChooseFirst",
        });
    });

    it("is disabled with the reason when the backend is unavailable", () => {
        expect(summaryButton({ resolution: "unavailable", reason: "ollama_not_running" })).toEqual({
            action: "disabled",
            reasonKey: "aiReason_ollama_not_running",
        });
        expect(summaryButton({ resolution: "unavailable", reason: "no_backend" })).toEqual({
            action: "disabled",
            reasonKey: "aiReason_no_backend",
        });
    });
});

describe("summaryErrorKey", () => {
    it("maps a reason code from the backend to its message key", () => {
        expect(summaryErrorKey("model_missing")).toBe("aiReason_model_missing");
        expect(summaryErrorKey("needs_choice")).toBe("aiChooseFirst");
    });

    it("maps an empty answer from the model to its message key", () => {
        expect(summaryErrorKey("empty_summary")).toBe("summaryEmpty");
    });

    it("leaves any other error alone", () => {
        expect(summaryErrorKey("Ollama failed (500): boom")).toBeNull();
    });
});

describe("translations", () => {
    const keys = [
        "aiChooseFirst",
        "aiReason_claude_missing",
        "aiReason_ollama_not_running",
        "aiReason_model_missing",
        "aiReason_no_backend",
        "summaryEmpty",
    ];

    it.each(["pt", "en"])("has every AI reason message in %s", (lang) => {
        for (const key of keys) expect(translations[lang][key], key).toBeTruthy();
    });
});

describe("aiSettingsVersion", () => {
    it("changes every time the AI settings are saved", async () => {
        const { get } = await import("svelte/store");
        const { aiSettingsVersion, aiSettingsSaved } = await import("./aiStatus.js");
        const before = get(aiSettingsVersion);
        aiSettingsSaved();
        aiSettingsSaved();
        expect(get(aiSettingsVersion)).toBe(before + 2);
    });
});
