<script>
    import { invoke } from "@tauri-apps/api/core";
    import { listen } from "@tauri-apps/api/event";
    import { onMount, untrack } from "svelte";
    import { t } from "./i18n.js";
    import { formatDate, formatDuration } from "./format.js";
    import ExportMenu from "./ExportMenu.svelte";
    import { queryWords, splitSnippet } from "./highlight.js";
    import { keepLatest } from "./keepLatest.js";
    import { aiSettingsVersion, summaryButton, summaryErrorKey } from "./aiStatus.js";
    import AiSettings from "./AiSettings.svelte";
    import { applyTitle } from "./titles.js";
    import { logError } from "./log.js";

    let { onSelect, initialQuery = "" } = $props();

    /** @type {Array<{id: number, title: string, text: string, language: string, duration_secs: number, created_at: string, summary?: string, status: string, has_segments: boolean}>} */
    let transcriptions = $state([]);
    let loading = $state(true);
    let error = $state("");
    /** @type {any} */
    let aiStatus = $state(null);
    let summaryAction = $derived(summaryButton(aiStatus));
    let showAiSettings = $state(false);
    /** @type {number | null} */
    let summarizingId = $state(null);

    // The box starts from the query the page kept; after that it is ours.
    let query = $state(untrack(() => initialQuery));
    /** @type {Array<{transcription: typeof transcriptions[number], snippet: string}> | null} */
    let hits = $state(null);
    let searchFailure = $state("");
    let searching = $derived(queryWords(query).length > 0);
    // Coming back from a result: show nothing until that search answers,
    // instead of flashing the full list, and don't wait for the debounce.
    let restoring = $state(untrack(() => queryWords(initialQuery).length > 0));

    const searchTranscriptions = keepLatest((/** @type {string} */ q) =>
        invoke("search_transcriptions", { query: q })
    );

    $effect(() => {
        const q = query;
        if (queryWords(q).length === 0) {
            searchTranscriptions.cancel();
            restoring = false;
            hits = null;
            searchFailure = "";
            return;
        }
        const delay = untrack(() => restoring) ? 0 : 200;
        const timer = setTimeout(() => runSearch(q), delay);
        return () => clearTimeout(timer);
    });

    /** @param {string} q */
    async function runSearch(q) {
        try {
            const result = await searchTranscriptions(q);
            if (!result.current) return;
            hits = /** @type {any} */ (result.value);
            searchFailure = "";
        } catch (e) {
            searchFailure = `${t("searchError")}: ${e}`;
        } finally {
            restoring = false;
        }
    }

    /** @param {KeyboardEvent} e */
    function clearOnEscape(e) {
        if (e.key === "Escape") query = "";
    }

    /**
     * Runs `handler` on a Tauri event until the returned function is called.
     * @param {string} name
     * @param {(payload: any) => void} handler
     */
    function onEvent(name, handler) {
        const listening = listen(name, (event) => handler(event.payload));
        return () => void listening.then((stop) => stop());
    }

    // A title can land and a transcription can end while the list is open.
    onMount(() => {
        const stops = [
            onEvent("transcription://title", (payload) => {
                transcriptions = applyTitle(transcriptions, payload);
            }),
            ...["complete", "cancelled", "error"].map((end) =>
                onEvent(`transcription://${end}`, refresh),
            ),
        ];
        load();
        return () => stops.forEach((stop) => stop());
    });

    async function load() {
        try {
            transcriptions = await invoke("list_transcriptions");
        } catch (e) {
            error = `${t("loadError")}: ${e}`;
        }
        loading = false;
    }

    function refresh() {
        load();
        if (searching) runSearch(query);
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

    function closeAiSettings() {
        showAiSettings = false;
    }

    /** @param {number} id */
    function onSummarizeClick(id) {
        if (summaryAction.action === "choose") showAiSettings = true;
        else summarize(id);
    }

    /** @param {number} id */
    async function summarize(id) {
        summarizingId = id;
        error = "";
        try {
            const summary = await invoke("summarize_transcription", { id });
            transcriptions = transcriptions.map((item) =>
                item.id === id ? { ...item, summary } : item
            );
        } catch (e) {
            const key = summaryErrorKey(e);
            error = `${t("summarize")}: ${key ? t(key) : e}`;
        }
        summarizingId = null;
    }

    /** @param {number} id */
    async function remove(id) {
        try {
            await invoke("delete_transcription", { id });
            transcriptions = transcriptions.filter((item) => item.id !== id);
        } catch (e) {
            error = `${t("deleteError")}: ${e}`;
        }
    }

</script>

{#if showAiSettings}
    <AiSettings onClose={closeAiSettings} />
{/if}

<div class="history">
    <h2>{t("history")}</h2>

    <input
        class="search"
        type="search"
        bind:value={query}
        placeholder={t("searchPlaceholder")}
        onkeydown={clearOnEscape}
    />

    {#if error}
        <div class="error">{error}</div>
    {/if}
    {#if searchFailure}
        <div class="error">{searchFailure}</div>
    {/if}

    {#if searching && hits !== null}
        {#if hits.length === 0}
            <p class="muted">{t("noSearchResults")}</p>
        {:else}
            <ul>
                {#each hits as hit (hit.transcription.id)}
                    <li>
                        <button class="item result" onclick={() => onSelect?.(hit.transcription, query)}>
                            <span class="title">{hit.transcription.title}</span>
                            <span class="meta">{formatDate(hit.transcription.created_at)}</span>
                            <span class="snippet">{#each splitSnippet(hit.snippet) as part}{#if part.mark}<mark>{part.text}</mark>{:else}{part.text}{/if}{/each}</span>
                        </button>
                    </li>
                {/each}
            </ul>
        {/if}
    {:else if restoring}
        <!-- the restored search is on its way -->
    {:else if loading}
        <p class="muted">{t("loading")}</p>
    {:else if transcriptions.length === 0}
        <p class="muted">{t("noTranscriptions")}</p>
    {:else}
        <ul>
            {#each transcriptions as item}
                <li>
                    <button class="item" onclick={() => onSelect?.(item)}>
                        <span class="title">
                            {item.title}
                            {#if item.summary}
                                <span class="summary-badge" title={t("summary")}>S</span>
                            {/if}
                            {#if item.status === "partial"}
                                <span class="partial-badge">{t("partialBadge")}</span>
                            {/if}
                        </span>
                        <span class="meta">
                            {formatDate(item.created_at)} · {formatDuration(item.duration_secs)}
                        </span>
                    </button>
                    {#if !item.summary}
                        <button
                            class="summarize"
                            disabled={summaryAction.action === "disabled" || summarizingId === item.id}
                            title={summaryAction.reasonKey ? t(summaryAction.reasonKey) : t("summarize")}
                            onclick={(e) => { e.stopPropagation(); onSummarizeClick(item.id); }}
                        >
                            {summarizingId === item.id ? t("summarizing") : t("summarize")}
                        </button>
                    {/if}
                    <ExportMenu transcription={item} />
                    <button class="delete" onclick={(e) => { e.stopPropagation(); remove(item.id); }}>
                        ×
                    </button>
                </li>
            {/each}
        </ul>
    {/if}
</div>

<style>
    .history {
        text-align: left;
        padding: 20px;
    }

    h2 {
        margin-bottom: 16px;
    }

    .search {
        width: 100%;
        margin-bottom: 16px;
    }

    .result {
        border-radius: var(--radius);
    }

    .snippet {
        font-size: 0.85rem;
        color: var(--text-muted);
    }

    mark {
        background: rgba(255, 193, 7, 0.35);
        color: var(--text);
        border-radius: 2px;
    }

    .muted {
        color: var(--text-muted);
    }

    ul {
        list-style: none;
    }

    li {
        display: flex;
        align-items: center;
        border: 1px solid var(--border);
        border-radius: var(--radius);
        margin-bottom: 8px;
    }

    .item {
        flex: 1;
        background: var(--surface);
        color: var(--text);
        text-align: left;
        padding: 12px 16px;
        border-radius: var(--radius) 0 0 var(--radius);
        display: flex;
        flex-direction: column;
        gap: 4px;
    }

    .item:hover {
        background: var(--primary);
    }

    .title {
        font-weight: 600;
    }

    .meta {
        font-size: 0.85rem;
        color: var(--text-muted);
    }

    .summary-badge {
        display: inline-block;
        background: var(--primary);
        color: white;
        font-size: 0.65rem;
        font-weight: 700;
        width: 18px;
        height: 18px;
        line-height: 18px;
        text-align: center;
        border-radius: 50%;
        margin-left: 6px;
        vertical-align: middle;
    }

    .partial-badge {
        display: inline-block;
        background: rgba(255, 193, 7, 0.18);
        color: #7d5a00;
        font-size: 0.7rem;
        font-weight: 600;
        padding: 2px 8px;
        border-radius: 10px;
        margin-left: 6px;
        vertical-align: middle;
    }

    @media (prefers-color-scheme: dark) {
        .partial-badge {
            color: #ffd54f;
        }
    }

    .summarize {
        background: transparent;
        color: var(--success);
        padding: 8px 12px;
        font-size: 0.8rem;
        white-space: nowrap;
    }

    .summarize:hover:not(:disabled) {
        background: rgba(74, 222, 128, 0.15);
    }

    .summarize:disabled {
        opacity: 0.4;
        cursor: not-allowed;
    }

    .delete {
        background: transparent;
        color: var(--accent);
        padding: 12px 16px;
        font-size: 1.2rem;
        border-radius: 0 var(--radius) var(--radius) 0;
    }

    .delete:hover {
        background: rgba(233, 69, 96, 0.2);
    }

    .error {
        color: var(--accent);
        background: rgba(233, 69, 96, 0.1);
        padding: 12px 16px;
        border-radius: var(--radius);
        margin-bottom: 16px;
    }
</style>
