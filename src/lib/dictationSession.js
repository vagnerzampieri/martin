import { readonly, writable } from "svelte/store";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { locale, t } from "./i18n.js";
import { appendLiveText } from "./liveText.js";

// The in-app dictation outlives its tab: the backend keeps going when the
// user opens History, so the state and the listeners live here.

/**
 * @typedef {"idle" | "starting" | "recording" | "finalizing" | "cancelling"} Phase
 * @typedef {"listening" | "processing" | "paused"} Activity
 * @type {{ phase: Phase, error: string, stableText: string, provisionalText: string, liveText: string, elapsed: number, percent: number, jobLabel: string, peak: number, activity: Activity }}
 */
const initial = {
    phase: "idle",
    error: "",
    stableText: "",
    provisionalText: "",
    liveText: "",
    elapsed: 0,
    percent: 0,
    jobLabel: "",
    peak: 0,
    activity: "listening",
};

const state = writable(initial);
export const dictation = readonly(state);

let current = initial;
state.subscribe((value) => (current = value));

/** @type {number | null} */
let partialId = null;
/** @type {ReturnType<typeof setInterval> | undefined} */
let timer;
/** @type {Promise<unknown> | undefined} */
let listening;

/** @param {Partial<typeof initial>} changes */
function update(changes) {
    state.update((s) => ({ ...s, ...changes }));
}

/** @param {Phase} phase */
export function isFinalizing(phase) {
    return phase === "finalizing" || phase === "cancelling";
}

/**
 * Events of a pending recording share these names, so each one counts only
 * in the phases where it can be about the dictation.
 * @param {string} event
 * @param {(phase: Phase) => boolean} applies
 * @param {(payload: any) => void} handle
 */
function on(event, applies, handle) {
    return listen(event, ({ payload }) => {
        if (applies(current.phase)) handle(payload);
    });
}

/** @param {Phase} phase */
const isRecording = (phase) => phase === "recording";

function listenOnce() {
    listening ??= Promise.all([
        on("dictation://segment", isRecording, (p) =>
            update({
                stableText: p.stableText ?? "",
                provisionalText: p.provisionalText ?? "",
                liveText: p.fullText ?? "",
            }),
        ),
        on("dictation://level", isRecording, (p) => update({ peak: p.peak ?? 0 })),
        on("dictation://state", isRecording, (p) =>
            update({ activity: p.state ?? "listening" }),
        ),
        on("transcription://text", isFinalizing, (p) =>
            update({ liveText: appendLiveText(current.liveText, p) }),
        ),
        on("transcription://progress", isFinalizing, (p) =>
            update({ percent: p.percent }),
        ),
        on("transcription://complete", isFinalizing, () => {
            update({ percent: 100 });
            // Long enough to see the full ring.
            setTimeout(() => state.set(initial), 250);
        }),
        on("transcription://cancelled", isFinalizing, () => state.set(initial)),
        on("transcription://error", isFinalizing, (p) =>
            state.set({ ...initial, error: p.error }),
        ),
    ]).catch((e) => {
        listening = undefined;
        throw e;
    });
    return listening;
}

export async function startDictation() {
    if (current.phase !== "idle") return;
    // The backend opens the mic and then loads the model, which takes seconds.
    state.set({ ...initial, phase: "starting" });
    try {
        await listenOnce();
        partialId = await invoke("start_dictation", { language: locale });
        state.set({ ...initial, phase: "recording" });
        startTimer();
    } catch (e) {
        state.set({ ...initial, error: String(e) });
    }
}

function startTimer() {
    const startedAt = Date.now();
    clearInterval(timer);
    timer = setInterval(() => {
        update({ elapsed: Math.floor((Date.now() - startedAt) / 1000) });
    }, 1000);
}

export async function stopDictation() {
    clearInterval(timer);
    const { elapsed } = current;
    const now = new Date().toLocaleString(locale === "pt" ? "pt-BR" : "en-US");
    update({
        phase: "finalizing",
        jobLabel: `${t("recordedDuration")} ${formatTime(elapsed)}`,
    });
    try {
        await invoke("stop_dictation", {
            partialId: partialId ?? 0,
            title: `${t("dictation")} ${now}`,
            language: locale,
            durationSecs: elapsed,
        });
    } catch (e) {
        state.set({ ...initial, error: String(e) });
    }
}

export async function cancelDictation() {
    update({ phase: "cancelling" });
    try {
        await invoke("cancel_job");
    } catch (e) {
        update({ error: String(e) });
    }
}

/** @param {number} secs */
export function formatTime(secs) {
    const m = Math.floor(secs / 60).toString().padStart(2, "0");
    const s = (secs % 60).toString().padStart(2, "0");
    return `${m}:${s}`;
}
