<script>
    import { invoke } from "@tauri-apps/api/core";
    import { save } from "@tauri-apps/plugin-dialog";
    import { t } from "./i18n.js";
    import {
        EXTENSIONS,
        defaultExportFilename,
        ensureExtension,
        toMarkdown,
        toPlainText,
        toSrt,
    } from "./export.js";

    /** @type {{ transcription: { id: number, title: string, text: string, language: string, duration_secs: number, created_at: string, summary?: string | null, has_segments: boolean } }} */
    let { transcription } = $props();

    let open = $state(false);
    /** @type {"idle" | "done" | "failed"} */
    let outcome = $state("idle");
    let failure = $state("");
    /** @type {HTMLElement | undefined} */
    let root = $state();

    /** @type {Array<{ format: "markdown" | "text" | "srt", label: string }>} */
    const options = [
        { format: "markdown", label: "exportMarkdown" },
        { format: "text", label: "exportText" },
        { format: "srt", label: "exportSrt" },
    ];

    /** @param {"markdown" | "text" | "srt"} format */
    async function contentsFor(format) {
        if (format === "markdown") {
            return toMarkdown(transcription, { summary: t("summary"), transcription: t("transcription") });
        }
        if (format === "text") return toPlainText(transcription);
        const segments = await invoke("list_segments", { id: transcription.id });
        if (segments.length === 0) throw new Error(t("srtUnavailable"));
        return toSrt(segments);
    }

    /** @param {"markdown" | "text" | "srt"} format */
    async function exportAs(format) {
        open = false;
        try {
            const path = await save({
                defaultPath: defaultExportFilename(transcription.title, transcription.created_at, format),
                filters: [{ name: t(options.find((o) => o.format === format)?.label ?? "export"), extensions: [EXTENSIONS[format]] }],
            });
            if (!path) return;
            const contents = await contentsFor(format);
            const target = ensureExtension(path, format);
            // The dialog confirmed overwriting `path`, not a name we extended ourselves.
            await invoke("write_export_file", { path: target, contents, overwrite: target === path });
            showOutcome("done");
        } catch (e) {
            failure = e instanceof Error ? e.message : String(e);
            showOutcome("failed");
        }
    }

    /** @param {"done" | "failed"} result */
    function showOutcome(result) {
        outcome = result;
        setTimeout(() => { outcome = "idle"; }, result === "failed" ? 4000 : 2000);
    }

    /** @param {MouseEvent} e */
    function closeOnOutsideClick(e) {
        if (open && root && !root.contains(/** @type {Node} */ (e.target))) open = false;
    }

    /** @param {KeyboardEvent} e */
    function closeOnEscape(e) {
        if (e.key === "Escape") open = false;
    }
</script>

<svelte:window onclickcapture={closeOnOutsideClick} onkeydown={closeOnEscape} />

<div class="export" bind:this={root}>
    <button
        class="btn-export"
        class:export-success={outcome === "done"}
        class:export-failed={outcome === "failed"}
        title={outcome === "failed" ? failure : undefined}
        onclick={(e) => { e.stopPropagation(); open = !open; }}
    >
        {outcome === "done" ? t("exported") : outcome === "failed" ? t("exportFailed") : t("export")}
    </button>
    {#if open}
        <ul class="menu">
            {#each options as option}
                {@const unavailable = option.format === "srt" && !transcription.has_segments}
                <li>
                    <button
                        disabled={unavailable}
                        title={unavailable ? t("srtUnavailable") : undefined}
                        onclick={(e) => { e.stopPropagation(); exportAs(option.format); }}
                    >
                        {t(option.label)}
                    </button>
                </li>
            {/each}
        </ul>
    {/if}
</div>

<style>
    .export {
        position: relative;
    }

    .btn-export {
        background: var(--surface);
        color: var(--text);
        border: 1px solid var(--border);
        padding: 8px 12px;
        font-size: 0.8rem;
        white-space: nowrap;
    }

    .export-success {
        border-color: var(--success);
        color: var(--success);
    }

    .export-failed {
        border-color: var(--accent);
        color: var(--accent);
    }

    .menu {
        position: absolute;
        right: 0;
        top: calc(100% + 4px);
        z-index: 10;
        list-style: none;
        min-width: 160px;
        background: var(--surface);
        border: 1px solid var(--border);
        border-radius: var(--radius);
        padding: 4px;
        margin: 0;
    }

    .menu button {
        width: 100%;
        text-align: left;
        background: transparent;
        color: var(--text);
        padding: 6px 10px;
        font-size: 0.85rem;
    }

    .menu button:hover:not(:disabled) {
        background: var(--primary);
        color: white;
    }

    .menu button:disabled {
        opacity: 0.5;
        cursor: not-allowed;
    }
</style>
