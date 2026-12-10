import { describe, it, expect } from "vitest";
import { get } from "svelte/store";
import { templateErrorKey, templatesChanged, templatesVersion } from "./promptTemplates.js";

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
