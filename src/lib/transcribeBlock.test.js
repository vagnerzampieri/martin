import { describe, expect, it } from "vitest";
import { transcribeBlockedKey } from "./transcribeBlock.js";

describe("transcribeBlockedKey", () => {
    it("is null when nothing runs", () => {
        expect(transcribeBlockedKey("idle", "idle")).toBeNull();
    });

    it("waits for the current transcription", () => {
        expect(transcribeBlockedKey("finalizing", "idle")).toBe("transcribeBusy");
    });

    it.each(["starting", "recording", "finalizing", "cancelling"])(
        "is blocked by a dictation that is %s",
        (phase) => {
            expect(transcribeBlockedKey("idle", phase)).toBe("transcribeDictating");
        },
    );
});
