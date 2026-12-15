import { expect, it, vi } from "vitest";
import { render } from "svelte/server";
import { t } from "../lib/i18n.js";

const { state } = vi.hoisted(() => ({ state: { phase: "idle" } }));

vi.mock("../lib/dictationSession.js", async (original) => {
    const { readable } = await import("svelte/store");
    return {
        .../** @type {object} */ (await original()),
        get dictation() {
            return readable({ phase: state.phase });
        },
    };
});

const { default: Page } = await import("./+page.svelte");

/** @param {string} label */
function navButton(label) {
    const nav = render(Page).body.match(/<nav.*?<\/nav>/s)?.[0] ?? "";
    return nav.match(/<button.*?<\/button>/gs)?.find((b) => b.includes(label)) ?? "";
}

it.each([
    ["idle", false],
    ["recording", false],
    ["finalizing", true],
    ["cancelling", true],
])("while a dictation is %s, Record locked is %s", (phase, locked) => {
    state.phase = phase;
    expect(navButton(t("record"))).toContain(`aria-disabled="${locked}"`);
    expect(navButton(t("dictation"))).not.toContain("aria-disabled");
    expect(navButton(t("history"))).not.toContain("aria-disabled");
});
