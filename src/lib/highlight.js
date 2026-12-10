// Mirrors how the search index (SQLite FTS5, unicode61 with
// remove_diacritics) matches words, so the opened transcription highlights
// what the search found. It is an approximation: a mismatch on unusual
// characters changes what gets marked, never which transcriptions are found.

const STX = "\u0002";
const ETX = "\u0003";

/** @param {string} word */
function fold(word) {
    return word.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();
}

/**
 * Accent-free, lowercased words of a search query.
 * @param {string} query
 * @returns {string[]}
 */
export function queryWords(query) {
    return fold(query).match(/[\p{L}\p{N}]+/gu) ?? [];
}

/**
 * Ranges of `text` that the search matched: whole words for every query word
 * but the last, which matches as a prefix.
 * @param {string} text
 * @param {string} query
 * @returns {Array<[number, number]>}
 */
export function findMatches(text, query) {
    const words = queryWords(query);
    if (words.length === 0) return [];
    const whole = new Set(words.slice(0, -1));
    const prefix = words[words.length - 1];
    /** @type {Array<[number, number]>} */
    const ranges = [];
    for (const match of text.matchAll(/[\p{L}\p{N}\p{M}]+/gu)) {
        const word = fold(match[0]);
        if (whole.has(word) || word.startsWith(prefix)) {
            const start = match.index ?? 0;
            ranges.push([start, start + match[0].length]);
        }
    }
    return ranges;
}

/**
 * @param {string} text
 * @param {Array<[number, number]>} ranges in text order, not overlapping
 * @returns {Array<{ text: string, mark: boolean }>}
 */
export function splitHighlighted(text, ranges) {
    /** @type {Array<{ text: string, mark: boolean }>} */
    const parts = [];
    let cursor = 0;
    for (const [start, end] of ranges) {
        if (start > cursor) parts.push({ text: text.slice(cursor, start), mark: false });
        parts.push({ text: text.slice(start, end), mark: true });
        cursor = end;
    }
    if (cursor < text.length) parts.push({ text: text.slice(cursor), mark: false });
    return parts;
}

/**
 * Splits a search snippet whose matches are wrapped in STX and ETX.
 * @param {string} snippet
 * @returns {Array<{ text: string, mark: boolean }>}
 */
export function splitSnippet(snippet) {
    /** @type {Array<{ text: string, mark: boolean }>} */
    const parts = [];
    for (const chunk of snippet.split(STX)) {
        const end = chunk.indexOf(ETX);
        if (end === -1) {
            if (chunk) parts.push({ text: chunk, mark: false });
            continue;
        }
        if (end > 0) parts.push({ text: chunk.slice(0, end), mark: true });
        const rest = chunk.slice(end + 1);
        if (rest) parts.push({ text: rest, mark: false });
    }
    return parts;
}
