import { describe, it, expect } from "vitest";
import { get } from "svelte/store";
import { pickerSelection, templateErrorKey, templatesChanged, templatesVersion } from "./promptTemplates.js";

describe("templateErrorKey", () => {
    it.each([
        ["template_name_empty", "templateNameEmpty"],
        ["template_prompt_empty", "templatePromptEmpty"],
        ["template_name_taken", "templateNameTaken"],
        ["template_not_found", "templateNotFound"],
    ])("maps %s to %s", (code, key) => {
        expect(templateErrorKey(code)).toBe(key);
    });

    it.each(["boom", "toString", undefined, 42])("returns null for %s", (error) => {
        expect(templateErrorKey(error)).toBeNull();
    });
});

describe("templatesChanged", () => {
    it("bumps the version so open pickers reload", () => {
        const before = get(templatesVersion);
        templatesChanged();
        expect(get(templatesVersion)).toBe(before + 1);
    });
});

describe("pickerSelection", () => {
    const list = {
        templates: [{ id: 1, name: "A", prompt: "a" }, { id: 2, name: "B", prompt: "b" }],
        selected_id: 1,
    };

    it("keeps the user's pick while it still exists", () => {
        expect(pickerSelection(2, list)).toBe(2);
    });

    it("starts on the backend's choice when nothing is picked", () => {
        expect(pickerSelection(null, list)).toBe(1);
    });

    it("moves to the backend's choice when the pick was deleted", () => {
        expect(pickerSelection(9, list)).toBe(1);
    });

    it("is null when there are no templates", () => {
        expect(pickerSelection(2, { templates: [], selected_id: null })).toBeNull();
    });
});
