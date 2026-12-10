import { describe, it, expect } from "vitest";

// A zone away from UTC, so reading local time as UTC shows up as a shifted hour.
process.env.TZ = "America/Sao_Paulo";
const { formatDate } = await import("./format.js");

describe("formatDate", () => {
  it("reads SQLite's created_at as local time, the way Martin stores it", () => {
    expect(formatDate("2026-12-09 21:24:59")).toBe("09/12/2026, 21:24:59");
  });
});
