import { writable } from "svelte/store";

// Text of the live preview for the recording in progress. It lives in a
// store so it survives leaving the Record tab, and is never saved.

/** @typedef {{ runs: string[], stable: string, provisional: string, waiting: boolean }} PreviewState */

/** @returns {PreviewState} */
export function emptyPreview() {
    return { runs: [], stable: "", provisional: "", waiting: false };
}

export const livePreview = writable(emptyPreview());

/**
 * @param {PreviewState} state
 * @param {{ stableText?: string, provisionalText?: string }} payload
 * @returns {PreviewState}
 */
export function applySegment(state, payload) {
    return {
        ...state,
        stable: payload.stableText ?? "",
        provisional: payload.provisionalText ?? "",
        waiting: false,
    };
}

/**
 * @param {PreviewState} state
 * @param {{ state?: string }} payload
 * @returns {PreviewState}
 */
export function applyStatus(state, payload) {
    return { ...state, waiting: payload.state === "waiting" };
}

/**
 * The preview was turned off or the recording stopped: keep what it showed.
 * @param {PreviewState} state
 * @returns {PreviewState}
 */
export function endRun(state) {
    const text = `${state.stable} ${state.provisional}`.trim();
    return {
        ...emptyPreview(),
        runs: text ? [...state.runs, text] : state.runs,
    };
}

/**
 * @param {PreviewState} state
 * @returns {string}
 */
export function committedText(state) {
    return [...state.runs, state.stable].filter((t) => t).join("\n\n");
}
