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
