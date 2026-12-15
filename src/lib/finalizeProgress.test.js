import { beforeEach, expect, it, vi } from "vitest";
import { get } from "svelte/store";
import { invoke } from "@tauri-apps/api/core";
import { t } from "./i18n.js";

/** @type {Record<string, (event: { payload: any }) => void>} */
const handlers = {};

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({
    listen: vi.fn(async (name, handler) => {
        handlers[name] = handler;
        return () => {};
    }),
}));

/** @param {string} error */
const fail = (error) => handlers["transcription://error"]({ payload: { id: 1, error } });

/** @type {typeof import("./finalizeProgress.js")} */
let finalize;
// Svelte is reset with the store, so the banner needs the same fresh copy.
const banner = async () => {
    const { render } = await import("svelte/server");
    const { default: FinalizeBanner } = await import("./FinalizeBanner.svelte");
    return render(FinalizeBanner).body;
};

beforeEach(async () => {
    vi.resetModules();
    vi.mocked(invoke).mockReset();
    vi.stubGlobal("window", new EventTarget());
    finalize = await import("./finalizeProgress.js");
    await finalize.initFinalizeListeners();
});

it("tells on every tab that a recording was only partly transcribed", async () => {
    finalize.beginFinalize({ pendingId: 3 });
    fail("transcription_incomplete");

    expect(get(finalize.finalizeProgress).phase).toBe("idle");
    expect(await banner()).toContain(t("transcriptionIncomplete"));
});

it("shows the reason of any other failure", async () => {
    finalize.beginFinalize({ pendingId: 3 });
    fail("disk full");

    const body = await banner();
    expect(body).toContain(t("transcriptionFailed"));
    expect(body).toContain("disk full");
});

it("leaves the failure of a dictation to the dictation tab", () => {
    fail("boom");

    expect(get(finalize.finalizeProgress).failure).toBe("");
});

it("drops the notice when it is closed or another transcription starts", () => {
    finalize.beginFinalize({ pendingId: 3 });
    fail("boom");
    finalize.beginFinalize({ pendingId: 3 });
    expect(get(finalize.finalizeProgress).failure).toBe("");

    fail("boom");
    finalize.resetFinalize();
    expect(get(finalize.finalizeProgress).failure).toBe("");
});

it("keeps the notice when a dictation ends", () => {
    vi.useFakeTimers();
    finalize.beginFinalize({ pendingId: 3 });
    fail("boom");

    handlers["transcription://complete"]({ payload: { id: 9 } });
    handlers["transcription://cancelled"]({ payload: { id: 9 } });
    vi.advanceTimersByTime(1000);
    vi.useRealTimers();

    expect(get(finalize.finalizeProgress).failure).toBe("boom");
});

it("ignores a cancel confirmed after the job ended", async () => {
    finalize.beginFinalize({ pendingId: 3 });
    fail("boom");

    await finalize.requestCancel();

    expect(get(finalize.finalizeProgress).phase).toBe("idle");
    expect(invoke).not.toHaveBeenCalled();
});
