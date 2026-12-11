import { describe, expect, it } from "vitest";
import { appendExchange, chatErrorKey, isSendKey, pendingQuestion, trackPending } from "./chat.js";
import { translations } from "./i18n.js";

describe("chatErrorKey", () => {
    it("maps the chat error codes", () => {
        expect(chatErrorKey("empty_answer")).toBe("chatEmptyAnswer");
        expect(chatErrorKey("empty_question")).toBe("chatEmptyQuestion");
        expect(chatErrorKey("empty_transcript")).toBe("chatNothingToAsk");
    });

    it("maps backend reason codes like the summary does", () => {
        expect(chatErrorKey("no_backend")).toBe("aiReason_no_backend");
        expect(chatErrorKey("needs_choice")).toBe("aiChooseFirst");
    });

    it("returns null for any other error", () => {
        expect(chatErrorKey("Failed to reach Ollama: boom")).toBeNull();
    });
});

describe("appendExchange", () => {
    it("returns the old messages followed by the saved ones, leaving the input alone", () => {
        const before = [{ id: 1, role: "user", content: "Q1" }, { id: 2, role: "assistant", content: "A1" }];
        const saved = [{ id: 3, role: "user", content: "Q2" }, { id: 4, role: "assistant", content: "A2" }];
        const after = appendExchange(before, saved);
        expect(after.map((m) => m.id)).toEqual([1, 2, 3, 4]);
        expect(before.map((m) => m.id)).toEqual([1, 2]);
    });
});

describe("isSendKey", () => {
    it("sends on Enter", () => {
        expect(isSendKey({ key: "Enter", shiftKey: false, isComposing: false })).toBe(true);
    });

    it("keeps Shift+Enter for a new line", () => {
        expect(isSendKey({ key: "Enter", shiftKey: true, isComposing: false })).toBe(false);
    });

    it("ignores Enter while an input method is composing", () => {
        expect(isSendKey({ key: "Enter", shiftKey: false, isComposing: true })).toBe(false);
    });

    it("ignores other keys", () => {
        expect(isSendKey({ key: "a", shiftKey: false, isComposing: false })).toBe(false);
    });
});

describe("translations", () => {
    const keys = [
        "chatHeading",
        "chatPlaceholder",
        "chatAsk",
        "chatThinking",
        "chatSlowNote",
        "chatClear",
        "chatConfirmClear",
        "chatEmptyAnswer",
        "chatEmptyQuestion",
        "chatNothingToAsk",
        "chatError",
    ];

    it.each(["pt", "en"])("has every chat message in %s", (lang) => {
        for (const key of keys) expect(translations[lang][key], key).toBeTruthy();
    });
});

describe("pending questions", () => {
    /** @returns {{ promise: Promise<any>, resolve: (v: any) => void, reject: (e: any) => void }} */
    function deferred() {
        let resolve = (/** @type {any} */ _v) => {};
        let reject = (/** @type {any} */ _e) => {};
        const promise = new Promise((res, rej) => { resolve = res; reject = rej; });
        return { promise, resolve, reject };
    }

    it("remembers a question until its answer arrives, for a view opened again", async () => {
        const answer = deferred();
        const tracked = trackPending(101, "Quem falou?", answer.promise);
        expect(pendingQuestion(101)?.question).toBe("Quem falou?");
        answer.resolve(["q", "a"]);
        await expect(tracked).resolves.toEqual(["q", "a"]);
        expect(pendingQuestion(101)).toBeNull();
    });

    it("forgets a failed question and still reports the failure", async () => {
        const answer = deferred();
        const tracked = trackPending(102, "Quando?", answer.promise);
        answer.reject("no_backend");
        await expect(tracked).rejects.toBe("no_backend");
        expect(pendingQuestion(102)).toBeNull();
    });

    it("keeps questions apart per transcription", () => {
        trackPending(103, "A?", deferred().promise);
        expect(pendingQuestion(104)).toBeNull();
    });
});
