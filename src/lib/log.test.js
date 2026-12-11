import { describe, it, expect } from "vitest";
import { formatLogLine } from "./log.js";

describe("formatLogLine", () => {
    it("prefixes the context", () => expect(formatLogLine("import", "failed")).toBe("[import] failed"));
    it("stringifies errors", () => expect(formatLogLine("ai", new Error("boom"))).toBe("[ai] Error: boom"));
});
