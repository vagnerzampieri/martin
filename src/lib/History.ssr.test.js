import { it, expect } from "vitest";
import { render } from "svelte/server";
import History from "./History.svelte";
import { t } from "./i18n.js";

// Server rendering shows the first frame, before onMount and effects run:
// what the user sees the instant they come back to History.

it("first frame after Back shows the search, not the loading list", () => {
    const { body } = render(History, { props: { onSelect: () => {}, initialQuery: "aula" } });
    expect(body).toContain('value="aula"');
    expect(body).not.toContain(t("loading"));
});

it("first frame without a search shows the loading list", () => {
    const { body } = render(History, { props: { onSelect: () => {} } });
    expect(body).toContain(t("loading"));
});
