/**
 * The live text after one `transcription://text` event. The first event of a
 * run carries everything up to it; later ones carry only what was added.
 * @param {string} current
 * @param {{ text?: string, first?: boolean } | undefined} payload
 * @returns {string}
 */
export function appendLiveText(current, payload) {
    if (!payload?.text) return current;
    return payload.first ? payload.text : current + payload.text;
}
