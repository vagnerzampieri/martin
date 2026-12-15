/**
 * Why a pending recording cannot be transcribed now, as an i18n key, or null.
 * The backend runs one job at a time and refuses to stop a dictation while
 * another job runs.
 * @param {string} finalizePhase
 * @param {string} dictationPhase
 */
export function transcribeBlockedKey(finalizePhase, dictationPhase) {
    if (finalizePhase !== "idle") return "transcribeBusy";
    if (dictationPhase !== "idle") return "transcribeDictating";
    return null;
}
