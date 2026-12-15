import { get, writable } from "svelte/store";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { logError } from "./log.js";
import { appendLiveText } from "./liveText.js";
import { t } from "./i18n.js";

// Global, single-source-of-truth state for the pending-file finalize that
// the chunked/sequential transcription path produces. The dictation finalize
// keeps its own modal flow.
//
// Shape:
//   id:                   number | null  — transcription row id
//   percent:              number         — 0-100
//   liveText:             string         — accumulated text emitted by whisper
//   phase:                'idle' | 'finalizing' | 'cancelling'
//   jobLabel:             string         — short caption (e.g. "Recorded: 23m 37s")
//   startedFromPendingId: number | null  — the pending row id this came from
//   failure:              string         — why the last one failed, until closed
/** @type {{ id: number|null, percent: number, liveText: string, phase: string, jobLabel: string, startedFromPendingId: number|null, failure: string }} */
const initial = {
    id: null,
    percent: 0,
    liveText: "",
    phase: "idle",
    jobLabel: "",
    startedFromPendingId: null,
    failure: "",
};

export const finalizeProgress = writable(initial);

let initialized = false;

/**
 * Register the Tauri event listeners that drive the store. Idempotent — safe
 * to call multiple times; only the first call subscribes.
 */
export async function initFinalizeListeners() {
    if (initialized) return;
    initialized = true;

    await listen("transcription://text", (event) => {
        finalizeProgress.update((s) => {
            if (s.phase === "idle") return s;
            return { ...s, liveText: appendLiveText(s.liveText, event.payload) };
        });
    });

    await listen("transcription://progress", (event) => {
        finalizeProgress.update((s) => {
            if (s.phase === "idle") return s;
            return { ...s, percent: event.payload?.percent ?? s.percent };
        });
    });

    await listen("transcription://complete", (event) => {
        const transcription = event.payload?.transcription;
        // Idle means a dictation finished; a notice on screen is not its own.
        if (get(finalizeProgress).phase !== "idle") {
            finalizeProgress.update((s) => ({ ...s, percent: 100 }));
            // Reset to idle after a brief moment so the bar can show 100% briefly.
            setTimeout(() => finalizeProgress.set({ ...initial }), 250);
        }
        // Broadcast for side effects (remove pending from list, navigate).
        window.dispatchEvent(
            new CustomEvent("finalize:complete", { detail: transcription }),
        );
    });

    await listen("transcription://cancelled", () => {
        finalizeProgress.update((s) => (s.phase === "idle" ? s : { ...initial }));
        window.dispatchEvent(new CustomEvent("finalize:cancelled"));
    });

    await listen("transcription://error", (event) => {
        const failure = event.payload?.error ?? "Unknown error";
        // Idle means the error belongs to a dictation, which shows its own.
        finalizeProgress.update((s) =>
            s.phase === "idle" ? s : { ...initial, failure },
        );
    });
}

/** Back to idle: the job never started, or the user closed its failure. */
export function resetFinalize() {
    finalizeProgress.set({ ...initial });
}

/**
 * What to tell the user about a failed recording. Whatever the reason, the
 * recording is still in the pending list.
 * @param {string} failure
 */
export function failureMessage(failure) {
    return failure === "transcription_incomplete"
        ? t("transcriptionIncomplete")
        : `${t("transcriptionFailed")} (${failure})`;
}

/**
 * Flip the store into the finalizing phase. Call this from the action that
 * invokes `transcribe_pending_recording`, BEFORE awaiting the invoke, so the
 * banner appears immediately.
 * @param {{ id?: number|null, pendingId?: number|null, jobLabel?: string }} opts
 */
export function beginFinalize({ id, pendingId, jobLabel } = {}) {
    finalizeProgress.set({
        id: id ?? null,
        percent: 0,
        liveText: "",
        phase: "finalizing",
        jobLabel: jobLabel ?? "",
        startedFromPendingId: pendingId ?? null,
        failure: "",
    });
}

/**
 * Ask the backend to cancel the in-progress finalize. The terminal
 * `cancelled` event will reset the store. Without a running job no event
 * would come, so a request that arrives too late does nothing.
 */
export async function requestCancel() {
    if (get(finalizeProgress).phase !== "finalizing") return;
    finalizeProgress.update((s) => ({ ...s, phase: "cancelling" }));
    try {
        await invoke("cancel_job");
    } catch (e) {
        logError("finalize", `cancel_job failed: ${e}`);
    }
}
