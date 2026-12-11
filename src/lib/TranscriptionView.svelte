<script>
    import { invoke } from "@tauri-apps/api/core";
    import { listen } from "@tauri-apps/api/event";
    import { onMount, tick } from "svelte";
    import { t } from "./i18n.js";
    import ExportMenu from "./ExportMenu.svelte";
    import { findMatches, splitHighlighted } from "./highlight.js";
    import { aiSettingsVersion, summaryButton, summaryErrorKey } from "./aiStatus.js";
    import AiSettings from "./AiSettings.svelte";
    import TranscriptChat from "./TranscriptChat.svelte";
    import { toTurns } from "./dialogue.js";
    import { pickerSelection, templatesVersion } from "./promptTemplates.js";
    import { canSaveTitle, titleErrorKey } from "./titles.js";
    import { logError } from "./log.js";

    let { transcription, onBack, highlight = "" } = $props();

    let copied = $state(false);
    let copyFailed = $state(false);
    let summaryCopied = $state(false);
    let summaryCopyFailed = $state(false);
    let summarizing = $state(false);
    /** @type {string | null} null until a summary is made in this view */
    let localSummary = $state(null);
    let summaryText = $derived(localSummary ?? transcription.summary ?? "");
    /** @type {string | null} null until renamed or titled by the AI in this view */
    let localTitle = $state(null);
    let shownTitle = $derived(localTitle ?? transcription.title);
    let editingTitle = $state(false);
    let titleDraft = $state("");
    let savingTitle = $state(false);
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
    /** @type {import("./dialogue.js").Turn[]} empty unless the segments have speakers */
    let turns = $state([]);
    let turnParts = $derived(
        turns.map((turn) => ({
            speaker: turn.speaker,
            parts: splitHighlighted(turn.text, findMatches(turn.text, highlight)),
        }))
    );

    /** A recording of both sources shows as a dialogue of You and Others. */
    async function loadTurns() {
        if (!transcription.has_segments) return;
        try {
            turns = toTurns(await invoke("list_segments", { id: transcription.id }));
        } catch (e) {
            logError("segments", e);
            return;
        }
        if (turns.length === 0) return;
        await tick();
        root?.querySelector("mark")?.scrollIntoView({ block: "center" });
    }

    onMount(() => {
        root?.querySelector("mark")?.scrollIntoView({ block: "center" });
        loadTurns();

        // The AI title can arrive minutes after this view opened.
        /** @type {(() => void) | null} */
        let unlisten = null;
        let destroyed = false;
        listen("transcription://title", (event) => {
            const payload = /** @type {{ id: number, title: string }} */ (event.payload);
            if (payload.id === transcription.id) localTitle = payload.title;
        }).then((stop) => {
            if (destroyed) stop();
            else unlisten = stop;
        });
        return () => {
            destroyed = true;
            unlisten?.();
        };
    });

    function startRename() {
        titleDraft = shownTitle;
        editingTitle = true;
    }

    function cancelRename() {
        editingTitle = false;
    }

    async function saveTitle() {
        if (!canSaveTitle(titleDraft) || savingTitle) return;
        savingTitle = true;
        try {
            error = "";
            localTitle = await invoke("rename_transcription", {
                id: transcription.id,
                title: titleDraft,
            });
            editingTitle = false;
        } catch (e) {
            const key = titleErrorKey(e);
            error = `${t("rename")}: ${key ? t(key) : e}`;
        } finally {
            savingTitle = false;
        }
    }

    /** @param {KeyboardEvent} e */
    function onTitleKeydown(e) {
        if (e.key === "Enter") saveTitle();
        else if (e.key === "Escape") cancelRename();
    }

    /** @param {HTMLInputElement} node */
    function focusAndSelect(node) {
        node.focus();
        node.select();
    }

    async function loadAiStatus() {
        try {
            aiStatus = await invoke("ai_status");
        } catch (e) {
            logError("ai status", e);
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
            logError("prompt templates", e);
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
            <ExportMenu transcription={{ ...transcription, title: shownTitle, summary: summaryText }} />
        </div>
    </div>

    {#if error}
        <div class="error">{error}</div>
    {/if}

    {#if editingTitle}
        <div class="title-edit">
            <input
                class="title-input"
                bind:value={titleDraft}
                onkeydown={onTitleKeydown}
                use:focusAndSelect
                disabled={savingTitle}
                aria-label={t("rename")}
            />
            <button class="btn-action" onclick={saveTitle} disabled={!canSaveTitle(titleDraft) || savingTitle}>
                {t("aiSave")}
            </button>
            <button class="btn-action" onclick={cancelRename} disabled={savingTitle}>{t("cancel")}</button>
        </div>
    {:else}
        <div class="title-row">
            <h2>{shownTitle}</h2>
            <button class="btn-rename" onclick={startRename}>{t("rename")}</button>
        </div>
    {/if}
    <p class="meta">{transcription.created_at} · {transcription.language}</p>

    <div class="section-header">
        <h3 class="transcription-heading">{t("transcription")}</h3>
        <button class="btn-copy-section" class:copy-success={copied} class:copy-failed={copyFailed} onclick={copyToClipboard}>
            {copied ? t("copied") : copyFailed ? t("copyFailed") : t("copyText")}
        </button>
    </div>
    {#if turnParts.length > 0}
        <div class="transcript dialogue">
            {#each turnParts as turn}
                <p class="turn" class:you={turn.speaker === "you"} class:others={turn.speaker === "others"}>
                    {#if turn.speaker}<span class="speaker">{turn.speaker === "you" ? t("speakerYou") : t("speakerOthers")}</span>{/if}
                    <span class="turn-text">{#each turn.parts as part}{#if part.mark}<mark>{part.text}</mark>{:else}{part.text}{/if}{/each}</span>
                </p>
            {/each}
        </div>
    {:else}
        <pre class="transcript">{#each textParts as part}{#if part.mark}<mark>{part.text}</mark>{:else}{part.text}{/if}{/each}</pre>
    {/if}

    {#if summaryText}
        <div class="section-header summary-section">
            <h3 class="summary-heading">{t("summary")}</h3>
            <button class="btn-copy-section" class:copy-success={summaryCopied} class:copy-failed={summaryCopyFailed} onclick={copySummary}>
                {summaryCopied ? t("copied") : summaryCopyFailed ? t("copyFailed") : t("copyText")}
            </button>
        </div>
        <pre class="transcript summary">{#each summaryParts as part}{#if part.mark}<mark>{part.text}</mark>{:else}{part.text}{/if}{/each}</pre>
    {/if}

    <TranscriptChat
        transcriptionId={transcription.id}
        transcriptText={transcription.text}
        {aiStatus}
        onChooseBackend={() => (showAiSettings = true)}
    />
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

    .title-row,
    .title-edit {
        display: flex;
        align-items: center;
        gap: 8px;
    }

    .title-edit {
        margin: 16px 0 4px;
    }

    .title-input {
        flex: 1;
        font-size: 1.2rem;
    }

    .btn-rename {
        background: none;
        border: none;
        color: var(--text-muted);
        font-size: 0.85rem;
        padding: 4px 8px;
        text-decoration: underline;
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

    .dialogue {
        white-space: normal;
    }

    .turn {
        margin: 0 0 12px;
        padding-left: 10px;
        border-left: 3px solid var(--border);
    }

    .turn:last-child {
        margin-bottom: 0;
    }

    .turn.you {
        border-left-color: var(--info);
    }

    .turn.others {
        border-left-color: var(--success);
    }

    .speaker {
        display: block;
        font-size: 0.8rem;
        font-weight: 600;
        color: var(--text-muted);
        margin-bottom: 2px;
    }

    .turn-text {
        white-space: pre-wrap;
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
