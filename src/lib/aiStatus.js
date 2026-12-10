// Maps the backend's AI status to what the summary button does.

import { writable } from "svelte/store";

/**
 * Bumped whenever the AI settings are saved, wherever the modal was opened,
 * so every view showing a summary button checks the status again.
 */
export const aiSettingsVersion = writable(0);

export function aiSettingsSaved() {
    aiSettingsVersion.update((version) => version + 1);
}

const CHOOSE_KEY = "aiChooseFirst";

/** @param {string} code */
function reasonKey(code) {
    return `aiReason_${code}`;
}

/**
 * @param {{ resolution: string, reason: string | null } | null} status
 * @returns {{ action: "summarize" | "choose" | "disabled", reasonKey: string | null }}
 */
export function summaryButton(status) {
    if (status?.resolution === "ready") return { action: "summarize", reasonKey: null };
    if (status?.resolution === "needs_choice") return { action: "choose", reasonKey: CHOOSE_KEY };
    if (status?.reason) return { action: "disabled", reasonKey: reasonKey(status.reason) };
    return { action: "disabled", reasonKey: null };
}

const REASON_CODES = ["claude_missing", "ollama_not_running", "model_missing", "no_backend"];

/**
 * The message key for a summary error that is a bare reason code (the backend
 * changed between the status check and the click); null for any other error.
 * @param {unknown} error
 * @returns {string | null}
 */
export function summaryErrorKey(error) {
    if (error === "needs_choice") return CHOOSE_KEY;
    if (error === "empty_summary") return "summaryEmpty";
    if (typeof error === "string" && REASON_CODES.includes(error)) return reasonKey(error);
    return null;
}
