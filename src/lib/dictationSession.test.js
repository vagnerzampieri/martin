import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { get } from "svelte/store";
import { invoke } from "@tauri-apps/api/core";

/** @type {Record<string, (event: { payload: any }) => void>} */
const handlers = {};

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({
    listen: vi.fn(async (name, handler) => {
        handlers[name] = handler;
        return () => {};
    }),
}));

/** @param {string} name @param {any} [payload] */
const emit = (name, payload = {}) => handlers[name]?.({ payload });

/** @type {typeof import("./dictationSession.js")} */
let session;
const state = () => get(session.dictation);

beforeEach(async () => {
    vi.useFakeTimers();
    vi.resetModules();
    vi.mocked(invoke).mockReset().mockResolvedValue(7);
    for (const name of Object.keys(handlers)) delete handlers[name];
    session = await import("./dictationSession.js");
});

afterEach(() => vi.useRealTimers());

const segment = (/** @type {string} */ text) =>
    emit("dictation://segment", {
        stableText: text,
        provisionalText: "",
        fullText: text,
    });

describe("dictation session", () => {
    it("keeps text and time while recording, with no screen involved", async () => {
        await session.startDictation();
        segment("Olá");
        vi.advanceTimersByTime(3000);

        expect(state()).toMatchObject({
            phase: "recording",
            stableText: "Olá",
            elapsed: 3,
        });
    });

    it("stops with the row id and the dictated time", async () => {
        await session.startDictation();
        vi.advanceTimersByTime(5000);
        await session.stopDictation();

        expect(state().phase).toBe("finalizing");
        expect(invoke).toHaveBeenLastCalledWith(
            "stop_dictation",
            expect.objectContaining({ partialId: 7, durationSecs: 5 }),
        );
        vi.advanceTimersByTime(5000);
        expect(state().elapsed).toBe(5);
    });

    it("joins the live text of the finalize run", async () => {
        await session.startDictation();
        segment("Antes.");
        await session.stopDictation();
        emit("transcription://progress", { percent: 40 });
        emit("transcription://text", { text: "Antes.\n\nDepois", first: true });
        emit("transcription://text", { text: " fim", first: false });

        expect(state()).toMatchObject({
            percent: 40,
            liveText: "Antes.\n\nDepois fim",
        });
    });

    it.each(["complete", "cancelled"])("is idle and clean after %s", async (end) => {
        await session.startDictation();
        segment("Olá");
        await session.stopDictation();
        emit(`transcription://${end}`);
        vi.advanceTimersByTime(250);

        expect(state()).toMatchObject({
            phase: "idle",
            stableText: "",
            liveText: "",
            error: "",
        });
    });

    it("is idle after a failed job and keeps its error until the next start", async () => {
        await session.startDictation();
        segment("Olá");
        await session.stopDictation();
        emit("transcription://error", { error: "boom" });
        expect(state()).toMatchObject({ phase: "idle", error: "boom", stableText: "" });

        await session.startDictation();
        expect(state()).toMatchObject({ phase: "recording", error: "" });
    });

    it("ignores the events of a pending recording", async () => {
        await session.startDictation();
        segment("Olá");
        emit("transcription://text", { text: "outra", first: true });
        emit("transcription://complete");
        vi.advanceTimersByTime(250);

        expect(state()).toMatchObject({ phase: "recording", liveText: "Olá" });
    });

    it("stays idle when it cannot start", async () => {
        vi.mocked(invoke).mockRejectedValueOnce("no mic");
        await session.startDictation();

        expect(state()).toMatchObject({ phase: "idle", error: "no mic" });
    });

    it("is idle with the error when it cannot stop", async () => {
        await session.startDictation();
        vi.mocked(invoke).mockRejectedValueOnce("disk full");
        await session.stopDictation();

        expect(state()).toMatchObject({ phase: "idle", error: "disk full" });
    });

    it("asks the backend to cancel", async () => {
        await session.startDictation();
        await session.stopDictation();
        await session.cancelDictation();

        expect(state().phase).toBe("cancelling");
        expect(invoke).toHaveBeenLastCalledWith("cancel_job");
    });
});
