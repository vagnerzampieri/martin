import { beforeEach, expect, it, vi } from "vitest";
import { render } from "svelte/server";
import { t } from "./i18n.js";

// The first frame is what the user sees on coming back to the tab.

const { state } = vi.hoisted(() => ({ state: { value: /** @type {any} */ ({}) } }));

vi.mock("./dictationSession.js", async (original) => {
    const { readable } = await import("svelte/store");
    return {
        .../** @type {object} */ (await original()),
        get dictation() {
            return readable(state.value);
        },
    };
});

const { default: Dictation } = await import("./Dictation.svelte");

beforeEach(() => {
    state.value = {
        phase: "idle", error: "", stableText: "", provisionalText: "",
        liveText: "", elapsed: 0, percent: 0, jobLabel: "", peak: 0,
        activity: "listening",
    };
});

it("shows the running dictation with Stop", () => {
    state.value = { ...state.value, phase: "recording", stableText: "Bom dia.", elapsed: 65 };
    const { body } = render(Dictation);
    expect(body).toContain("Bom dia.");
    expect(body).toContain("01:05");
    expect(body).toContain(t("stopDictation"));
    expect(body).not.toContain(t("startDictation"));
});

it("shows the progress of a dictation that is finalizing", () => {
    state.value = { ...state.value, phase: "finalizing", percent: 40, liveText: "Bom dia." };
    const { body } = render(Dictation);
    expect(body).toContain("40%");
    expect(body).toContain("Bom dia.");
    expect(body).toContain(t("cancelTranscription"));
});

it("cannot be started again while it starts", () => {
    state.value = { ...state.value, phase: "starting" };
    const { body } = render(Dictation);
    expect(body).toContain(t("startingDictation"));
    expect(body).toMatch(/<button[^>]*btn-start[^>]*disabled/);
});
