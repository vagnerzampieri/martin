import { describe, it, expect } from "vitest";
import { applyTitle, titleErrorKey, canSaveTitle } from "./titles.js";

describe("applyTitle", () => {
    it("renames the matching item", () => {
        const list = [{ id: 1, title: "a" }, { id: 2, title: "b" }];
        const next = applyTitle(list, { id: 2, title: "Orçamento" });
        expect(next.map((t) => t.title)).toEqual(["a", "Orçamento"]);
        expect(next[0]).toBe(list[0]);
    });
    it("leaves a list without the id unchanged", () => {
        const list = [{ id: 1, title: "a" }];
        expect(applyTitle(list, { id: 9, title: "x" })).toEqual(list);
    });
});

describe("titleErrorKey", () => {
    it("maps title_empty", () => expect(titleErrorKey("title_empty")).toBe("titleEmpty"));
    it("is null for anything else", () => expect(titleErrorKey("boom")).toBeNull());
});

describe("canSaveTitle", () => {
    it("rejects blank drafts", () => expect(canSaveTitle("  ")).toBe(false));
    it("accepts text", () => expect(canSaveTitle(" x ")).toBe(true));
});
