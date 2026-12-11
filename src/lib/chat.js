// Helpers for the chat panel of a transcription.

import { summaryErrorKey } from "./aiStatus.js";

/** @type {Record<string, string>} */
const CHAT_ERROR_KEYS = {
    empty_answer: "chatEmptyAnswer",
    empty_question: "chatEmptyQuestion",
    empty_transcript: "chatNothingToAsk",
};

/**
 * The message key for an error from `ask_about_transcription`; null when
 * the error is a raw message to show as is.
 * @param {unknown} error
 * @returns {string | null}
 */
export function chatErrorKey(error) {
    if (typeof error === "string" && error in CHAT_ERROR_KEYS) return CHAT_ERROR_KEYS[error];
    return summaryErrorKey(error);
}

/**
 * @template T
 * @param {T[]} messages
 * @param {T[]} saved the question and answer the backend stored
 * @returns {T[]}
 */
export function appendExchange(messages, saved) {
    return [...messages, ...saved];
}

/**
 * Enter sends; Shift+Enter makes a new line; Enter that confirms an input
 * method's composition (accents, for instance) must not send.
 * @param {{ key: string, shiftKey: boolean, isComposing: boolean }} event
 */
export function isSendKey(event) {
    return event.key === "Enter" && !event.shiftKey && !event.isComposing;
}
