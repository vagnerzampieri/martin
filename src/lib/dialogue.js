// Groups labelled segments into the turns of a dialogue, with the same
// rules as the dialogue the backend sends to summaries and the chat.

/** @typedef {{ start_ms: number, end_ms: number, text: string, speaker: "you" | "others" | null }} Segment */
/** @typedef {{ speaker: "you" | "others" | null, text: string }} Turn */

/**
 * Consecutive segments of a speaker form one turn; a segment without a
 * speaker continues the current turn. Empty when nothing is labelled.
 * @param {Segment[]} segments
 * @returns {Turn[]}
 */
export function toTurns(segments) {
    if (!segments.some((s) => s.speaker)) return [];
    /** @type {Turn[]} */
    const turns = [];
    for (const segment of segments) {
        const last = turns[turns.length - 1];
        if (last && (!segment.speaker || segment.speaker === last.speaker)) {
            last.text = `${last.text} ${segment.text}`;
        } else {
            turns.push({ speaker: segment.speaker ?? null, text: segment.text });
        }
    }
    return turns;
}
