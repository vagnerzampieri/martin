<script>
    import { listen } from "@tauri-apps/api/event";
    import { onMount, onDestroy, tick } from "svelte";
    import { t } from "./i18n.js";
    import {
        livePreview,
        applySegment,
        applyStatus,
        committedText,
    } from "./livePreview.js";

    /** @type {Array<() => void>} */
    let unlisteners = [];
    /** @type {HTMLElement | undefined} */
    let panel = $state();

    const committed = $derived(committedText($livePreview));

    onMount(async () => {
        unlisteners.push(
            await listen("preview://segment", (event) => {
                livePreview.update((s) => applySegment(s, event.payload));
            }),
            await listen("preview://status", (event) => {
                livePreview.update((s) => applyStatus(s, event.payload));
            }),
        );
    });

    onDestroy(() => {
        for (const unlisten of unlisteners) unlisten();
    });

    $effect(() => {
        void $livePreview;
        tick().then(() => {
            if (panel) panel.scrollTop = panel.scrollHeight;
        });
    });
</script>

<div class="live-preview" bind:this={panel}>
    {#if committed}<span class="stable">{committed}</span>{/if}
    {#if $livePreview.waiting}
        <span class="waiting">{t("livePreviewWaiting")}</span>
    {:else if $livePreview.provisional}
        <span class="provisional">{" "}{$livePreview.provisional}</span>
    {/if}
</div>

<style>
    .live-preview {
        max-height: 16rem;
        overflow-y: auto;
        white-space: pre-wrap;
        padding: 0.75rem 1rem;
        border: 1px solid var(--border);
        border-radius: var(--radius);
        background: var(--surface);
        color: var(--text);
        line-height: 1.5;
    }

    .provisional,
    .waiting {
        color: var(--text-muted);
    }

    .waiting {
        display: block;
        font-style: italic;
    }
</style>
