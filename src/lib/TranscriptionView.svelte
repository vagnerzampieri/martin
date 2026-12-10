<script>
    import { invoke } from "@tauri-apps/api/core";
    import { onMount } from "svelte";
    import { t } from "./i18n.js";
    import ExportMenu from "./ExportMenu.svelte";
    import { findMatches, splitHighlighted } from "./highlight.js";
    import { aiSettingsVersion, summaryButton, summaryErrorKey } from "./aiStatus.js";
    import AiSettings from "./AiSettings.svelte";
    import { pickerSelection, templatesVersion } from "./promptTemplates.js";

    let { transcription, onBack, highlight = "" } = $props();

    let copied = $state(false);
    let copyFailed = $state(false);
    let summaryCopied = $state(false);
    let summaryCopyFailed = $state(false);
    let summarizing = $state(false);
    /** @type {string | null} null until a summary is made in this view */
    let localSummary = $state(null);
    let summaryText = $derived(localSummary ?? transcription.summary ?? "");
    /** @type {any} */
    let aiStatus = $state(null);
    let summaryAction = $derived(summaryButton(aiStatus));
    let showAiSettings = $state(false);
    /** @type {Array<{ id: number, name: string, prompt: string }>} */
    let templates = $state([]);
    /** @type {number | null} */
    let selectedTemplateId = $state(null);
    let error = $state("");
    /** @type {HTMLElement | undefined} */
    let root = $state();

    let textParts = $derived(
        splitHighlighted(transcription.text, findMatches(transcription.text, highlight))
    );
    let summaryParts = $derived(splitHighlighted(summaryText, findMatches(summaryText, highlight)));

    onMount(() => {
        root?.querySelector("mark")?.scrollIntoView({ block: "center" });
    });

    async function loadAiStatus() {
        try {
            aiStatus = await invoke("ai_status");
        } catch (e) {
            console.error("Failed to check the AI backend:", e);
            aiStatus = null;
        }
    }

    // Runs on mount and again whenever the AI settings are saved, from this
    // view's modal or the header's.
    $effect(() => {
        $aiSettingsVersion;
        loadAiStatus();
    });

    async function loadTemplates() {
        try {
            const list = await invoke("list_prompt_templates");
            templates = list.templates;
            selectedTemplateId = pickerSelection(selectedTemplateId, list);
        } catch (e) {
            console.error("Failed to load prompt templates:", e);
            templates = [];
            selectedTemplateId = null;
        }
    }

    // Runs on mount and again whenever templates are saved or deleted.
    $effect(() => {
        $templatesVersion;
        loadTemplates();
    });

    function closeAiSettings() {
        showAiSettings = false;
    }

    function onSummarizeClick() {
        if (summaryAction.action === "choose") showAiSettings = true;
        else summarize();
    }

    async function copyToClipboard() {
        try {
            await navigator.clipboard.writeText(transcription.text);
            copied = true;
            copyFailed = false;
            setTimeout(() => { copied = false; }, 2000);
        } catch (e) {
            copyFailed = true;
            setTimeout(() => { copyFailed = false; }, 2000);
        }
    }

    async function copySummary() {
        try {
            await navigator.clipboard.writeText(summaryText);
            summaryCopied = true;
            summaryCopyFailed = false;
            setTimeout(() => { summaryCopied = false; }, 2000);
        } catch (e) {
            summaryCopyFailed = true;
            setTimeout(() => { summaryCopyFailed = false; }, 2000);
        }
    }

    async function summarize() {
        try {
            error = "";
            summarizing = true;
            const summary = await invoke("summarize_transcription", {
                id: transcription.id,
                templateId: selectedTemplateId,
            });
            localSummary = summary;
        } catch (e) {
            const key = summaryErrorKey(e);
            error = `${t("summarize")}: ${key ? t(key) : e}`;
        } finally {
            summarizing = false;
        }
    }
</script>

{#if showAiSettings}
    <AiSettings onClose={closeAiSettings} />
{/if}

<div class="view" bind:this={root}>
    <div class="header">
        <button class="btn-back" onclick={onBack}>← {t("back")}</button>
        <div class="header-actions">
            {#if templates.length > 0}
                <select
                    class="template-select"
                    bind:value={selectedTemplateId}
                    disabled={summarizing}
                    aria-label={t("promptTemplates")}
                >
                    {#each templates as template (template.id)}
                        <option value={template.id}>{template.name}</option>
                    {/each}
                </select>
            {/if}
            <button
                class="btn-action"
                onclick={onSummarizeClick}
                disabled={summarizing || summaryAction.action === "disabled"}
                title={summaryAction.reasonKey ? t(summaryAction.reasonKey) : ""}
            >
                {summarizing ? t("summarizing") : summaryText ? t("redoSummary") : t("summarize")}
            </button>
            <ExportMenu transcription={{ ...transcription, summary: summaryText }} />
        </div>
    </div>

    {#if error}
        <div class="error">{error}</div>
    {/if}

    <h2>{transcription.title}</h2>
    <p class="meta">{transcription.created_at} · {transcription.language}</p>

    <div class="section-header">
        <h3 class="transcription-heading">{t("transcription")}</h3>
        <button class="btn-copy-section" class:copy-success={copied} class:copy-failed={copyFailed} onclick={copyToClipboard}>
            {copied ? t("copied") : copyFailed ? t("copyFailed") : t("copyText")}
        </button>
    </div>
    <pre class="transcript">{#each textParts as part}{#if part.mark}<mark>{part.text}</mark>{:else}{part.text}{/if}{/each}</pre>

    {#if summaryText}
        <div class="section-header summary-section">
            <h3 class="summary-heading">{t("summary")}</h3>
            <button class="btn-copy-section" class:copy-success={summaryCopied} class:copy-failed={summaryCopyFailed} onclick={copySummary}>
                {summaryCopied ? t("copied") : summaryCopyFailed ? t("copyFailed") : t("copyText")}
            </button>
        </div>
        <pre class="transcript summary">{#each summaryParts as part}{#if part.mark}<mark>{part.text}</mark>{:else}{part.text}{/if}{/each}</pre>
    {/if}
</div>

<style>
    .view {
        text-align: left;
        padding: 20px;
    }

    .header {
        display: flex;
        justify-content: space-between;
        align-items: center;
        margin-bottom: 16px;
    }

    .header-actions {
        display: flex;
        gap: 8px;
        align-items: center;
    }

    .btn-back {
        background: var(--primary);
        color: white;
        padding: 8px 16px;
    }

    .template-select {
        max-width: 200px;
    }

    .btn-action {
        background: var(--surface);
        color: var(--text);
        border: 1px solid var(--border);
        padding: 8px 16px;
    }

    .btn-action:disabled {
        opacity: 0.5;
        cursor: not-allowed;
    }

    h2 {
        margin-bottom: 4px;
    }

    .meta {
        color: var(--text-muted);
        font-size: 0.85rem;
        margin-bottom: 16px;
    }

    .transcript {
        background: var(--surface);
        border: 1px solid var(--border);
        border-radius: var(--radius);
        padding: 20px;
        white-space: pre-wrap;
        word-wrap: break-word;
        font-family: inherit;
        font-size: 0.95rem;
        line-height: 1.6;
        max-height: 60vh;
        overflow-y: auto;
    }

    .section-header {
        display: flex;
        align-items: center;
        justify-content: space-between;
        margin-bottom: 8px;
    }

    .transcription-heading {
        color: var(--info);
        margin: 0;
    }

    .summary-section {
        margin-top: 24px;
    }

    .summary-heading {
        color: var(--success);
        margin: 0;
    }

    .btn-copy-section {
        background: var(--surface);
        color: var(--text);
        border: 1px solid var(--border);
        padding: 4px 12px;
        font-size: 0.8rem;
    }

    .summary {
        border-color: var(--success);
    }

    mark {
        background: rgba(255, 193, 7, 0.35);
        color: var(--text);
        border-radius: 2px;
    }

    .copy-success {
        border-color: var(--success);
        color: var(--success);
    }

    .copy-failed {
        border-color: var(--accent);
        color: var(--accent);
    }

    .error {
        color: var(--accent);
        background: rgba(233, 69, 96, 0.1);
        padding: 12px 16px;
        border-radius: var(--radius);
        margin-bottom: 16px;
    }
</style>
