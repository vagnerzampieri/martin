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

/**
 * Questions still waiting for an answer, by transcription. They outlive the
 * panel: the first answer from a local model can take minutes, and a person
 * who leaves and comes back must see the question is still being answered
 * rather than ask it again.
 * @type {Map<number, { question: string, answer: Promise<any> }>}
 */
const pending = new Map();

/**
 * @template T
 * @param {number} transcriptionId
 * @param {string} question
 * @param {Promise<T>} answer
 * @returns {Promise<T>} the same answer, for the caller to await
 */
export function trackPending(transcriptionId, question, answer) {
    const entry = { question, answer };
    pending.set(transcriptionId, entry);
    const forget = () => {
        if (pending.get(transcriptionId) === entry) pending.delete(transcriptionId);
    };
    answer.then(forget, forget);
    return answer;
}

/**
 * @param {number} transcriptionId
 * @returns {{ question: string, answer: Promise<any> } | null}
 */
export function pendingQuestion(transcriptionId) {
    return pending.get(transcriptionId) ?? null;
}
