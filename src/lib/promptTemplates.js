// Shared state and error messages for the summary prompt templates.

import { writable } from "svelte/store";

/**
 * Bumped whenever a template is saved or deleted, so every open template
 * picker reloads its list.
 */
export const templatesVersion = writable(0);

export function templatesChanged() {
    templatesVersion.update((version) => version + 1);
}

/** @type {Record<string, string>} */
const ERROR_KEYS = {
    template_name_empty: "templateNameEmpty",
    template_prompt_empty: "templatePromptEmpty",
    template_name_taken: "templateNameTaken",
    template_not_found: "templateNotFound",
};

/**
 * The message key for an error code from the template commands; null for any
 * other error, which is shown as it came.
 * @param {unknown} error
 * @returns {string | null}
 */
export function templateErrorKey(error) {
    if (typeof error !== "string") return null;
    return Object.hasOwn(ERROR_KEYS, error) ? ERROR_KEYS[error] : null;
}

/**
 * Which template the summary picker shows after its list (re)loads: the
 * user's current pick while it exists, else the one the backend would use.
 * @param {number | null} currentId
 * @param {{ templates: Array<{ id: number }>, selected_id: number | null }} list
 * @returns {number | null}
 */
export function pickerSelection(currentId, list) {
    if (list.templates.some((template) => template.id === currentId)) return currentId;
    return list.selected_id;
}

/**
 * Deleting a template takes two clicks on its button: the first arms it, the
 * second deletes. A prompt can take a while to write, so one stray click must
 * not lose it.
 * @param {number | null} armedId the template whose delete button is armed
 * @param {number} clickedId
 * @returns {{ armedId: number | null, remove: boolean }}
 */
export function deleteClick(armedId, clickedId) {
    if (armedId === clickedId) return { armedId: null, remove: true };
    return { armedId: clickedId, remove: false };
}

/**
 * Whether the templates form holds text that closing the modal would lose:
 * any text in a new template, or a change to the one being edited.
 * @param {{ editingId: number | null, name: string, prompt: string }} form
 * @param {Array<{ id: number, name: string, prompt: string }>} templates
 * @returns {boolean}
 */
export function hasUnsavedChanges(form, templates) {
    if (form.editingId === null) return Boolean(form.name.trim() || form.prompt.trim());
    const saved = templates.find((template) => template.id === form.editingId);
    return !saved || saved.name !== form.name || saved.prompt !== form.prompt;
}
