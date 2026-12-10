// Titles shown in History and the transcription view: AI titles arriving
// late, and the user's renames.

/**
 * The list with one item retitled, as the `transcription://title` event says.
 * @template {{ id: number, title: string }} T
 * @param {T[]} list
 * @param {{ id: number, title: string }} payload
 * @returns {T[]}
 */
export function applyTitle(list, { id, title }) {
    return list.map((item) => (item.id === id ? { ...item, title } : item));
}

/**
 * The message key for a rename error code; null for any other error.
 * @param {unknown} error
 * @returns {string | null}
 */
export function titleErrorKey(error) {
    return error === "title_empty" ? "titleEmpty" : null;
}

/** @param {string} draft */
export function canSaveTitle(draft) {
    return draft.trim() !== "";
}
