import { describe, it, expect } from "vitest";
import { get } from "svelte/store";
import { deleteClick, hasUnsavedChanges, pickerSelection, templateErrorKey, templatesChanged, templatesVersion } from "./promptTemplates.js";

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

describe("deleteClick", () => {
    it("arms the first click instead of deleting", () => {
        expect(deleteClick(null, 3)).toEqual({ armedId: 3, remove: false });
    });

    it("deletes on a second click on the same template", () => {
        expect(deleteClick(3, 3)).toEqual({ armedId: null, remove: true });
    });

    it("moves the arming to another template without deleting", () => {
        expect(deleteClick(3, 4)).toEqual({ armedId: 4, remove: false });
    });
});

describe("hasUnsavedChanges", () => {
    const templates = [{ id: 1, name: "Ata", prompt: "Faça a ata" }];

    it("is false for an untouched new-template form", () => {
        expect(hasUnsavedChanges({ editingId: null, name: " ", prompt: "" }, templates)).toBe(false);
    });

    it("is true once a new template has text", () => {
        expect(hasUnsavedChanges({ editingId: null, name: "", prompt: "Liste" }, templates)).toBe(true);
    });

    it("is false while an edited template matches what is saved", () => {
        expect(hasUnsavedChanges({ editingId: 1, name: "Ata", prompt: "Faça a ata" }, templates)).toBe(false);
    });

    it("is true when an edited template differs from what is saved", () => {
        expect(hasUnsavedChanges({ editingId: 1, name: "Ata", prompt: "Faça a ata já" }, templates)).toBe(true);
    });
});
