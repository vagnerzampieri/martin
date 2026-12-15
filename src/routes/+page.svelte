<script>
    import "../styles/global.css";
    import { t } from "../lib/i18n.js";
    import Recorder from "../lib/Recorder.svelte";
    import Dictation from "../lib/Dictation.svelte";
    import History from "../lib/History.svelte";
    import TranscriptionView from "../lib/TranscriptionView.svelte";
    import { invoke } from "@tauri-apps/api/core";
    import { logError } from "../lib/log.js";
    import { onMount } from "svelte";
    import ModelDownload from "../lib/ModelDownload.svelte";
    import { dictation, isFinalizing } from "../lib/dictationSession.js";
    import FinalizeBanner from "../lib/FinalizeBanner.svelte";
    import { initFinalizeListeners } from "../lib/finalizeProgress.js";
    import { recordingState } from "../lib/recordingState.js";
    import Glossary from "../lib/Glossary.svelte";
    import AiSettings from "../lib/AiSettings.svelte";
    import PromptTemplates from "../lib/PromptTemplates.svelte";

    let currentView = $state("recorder");
    let recordLocked = $derived(isFinalizing($dictation.phase));
    let showGlossary = $state(false);
    let showAiSettings = $state(false);
    let showPromptTemplates = $state(false);
    /** @type {object | null} */
    let selectedTranscription = $state(null);
    let selectedId = $derived(/** @type {{ id?: number } | null} */ (selectedTranscription)?.id);
    // Kept while a search result is open, so Back returns to the same results.
    let searchQuery = $state("");
    let modelReady = $state(true);
    let checkingModel = $state(true);
    let cpuError = $state("");

    onMount(() => {
        (async () => {
            try {
                await invoke("check_cpu");
            } catch (e) {
                cpuError = String(e);
            }
            try {
                modelReady = await invoke("check_model_exists");
            } catch {
                modelReady = false;
            }
            checkingModel = false;

            await initFinalizeListeners();
        })().catch((e) => logError("startup", e));

        /** @param {Event} e */
        const onComplete = (e) => {
            // Don't yank the user away from an active recording — the backend
            // keeps capturing, but the next mount of <Recorder> would lose the
            // visible "Recording…" UI. The new transcription shows up in
            // History when the user navigates there.
            const watchingDictation = currentView === "dictation" && recordLocked;
            if ($recordingState.recording && !watchingDictation) return;
            const detail = /** @type {CustomEvent} */ (e).detail;
            if (detail) showTranscription(detail);
        };
        window.addEventListener("finalize:complete", onComplete);
        return () => {
            window.removeEventListener("finalize:complete", onComplete);
        };
    });

    function onModelDownloaded() {
        modelReady = true;
    }

    function onModelError(/** @type {string} */ _err) {
        // error is displayed inside ModelDownload; nothing to do here
    }

    /**
     * @param {object} transcription
     * @param {string} [query] the search that found it, if any
     */
    function showTranscription(transcription, query = "") {
        selectedTranscription = transcription;
        searchQuery = query;
        currentView = "view";
    }

    function showRecorder() {
        currentView = "recorder";
        selectedTranscription = null;
        searchQuery = "";
    }

    function showDictation() {
        currentView = "dictation";
        selectedTranscription = null;
        searchQuery = "";
    }

    function showHistory() {
        currentView = "history";
        selectedTranscription = null;
        searchQuery = "";
    }

    function backToHistory() {
        currentView = "history";
        selectedTranscription = null;
    }
</script>

<main>
    <FinalizeBanner />
    {#if showGlossary}
        <Glossary onClose={() => (showGlossary = false)} />
    {/if}
    {#if showAiSettings}
        <AiSettings onClose={() => (showAiSettings = false)} />
    {/if}
    {#if showPromptTemplates}
        <PromptTemplates onClose={() => (showPromptTemplates = false)} />
    {/if}
    {#if cpuError}
        <div class="cpu-error" role="alert">
            {t("cpuUnsupported")} ({cpuError})
        </div>
    {:else if !checkingModel && !modelReady}
        <ModelDownload onComplete={onModelDownloaded} onError={onModelError} />
    {/if}
    <header>
        <h1>martin</h1>
        <nav>
            <button
                class:active={currentView === "recorder"}
                onclick={() => (recordLocked ? null : showRecorder())}
                aria-disabled={recordLocked}
                title={recordLocked ? t("navLockedTooltip") : ""}
            >
                {t("record")}
            </button>
            <button
                class:active={currentView === "dictation"}
                onclick={showDictation}
            >
                {t("dictation")}
            </button>
            <button
                class:active={currentView === "history"}
                onclick={showHistory}
            >
                {t("history")}
            </button>
            <button onclick={() => (showGlossary = true)}>
                {t("glossary")}
            </button>
            <button onclick={() => (showAiSettings = true)}>
                {t("aiSettings")}
            </button>
            <button onclick={() => (showPromptTemplates = true)}>
                {t("promptTemplates")}
            </button>
        </nav>
    </header>

    {#if currentView === "recorder"}
        <Recorder />
    {:else if currentView === "dictation"}
        <Dictation />
    {:else if currentView === "history"}
        <History onSelect={showTranscription} initialQuery={searchQuery} />
    {:else if currentView === "view" && selectedTranscription}
        <!-- A finished job can swap the open transcription; a fresh view keeps
             one transcription's rename, title and summary off the next. -->
        {#key selectedId}
            <TranscriptionView
                transcription={selectedTranscription}
                highlight={searchQuery}
                onBack={backToHistory}
            />
        {/key}
    {/if}
</main>

<style>
    .cpu-error {
        margin-bottom: 16px;
        padding: 12px;
        border: 1px solid var(--accent);
        border-radius: var(--radius);
        color: var(--accent);
    }

    main {
        max-width: 700px;
        margin: 0 auto;
        padding: 20px;
    }

    header {
        text-align: center;
        margin-bottom: 32px;
    }

    h1 {
        font-size: 2rem;
        margin-bottom: 12px;
    }

    nav {
        display: flex;
        justify-content: center;
        gap: 8px;
    }

    nav button {
        background: var(--surface);
        color: var(--text-muted);
        border: 1px solid var(--border);
        padding: 8px 20px;
    }

    nav button.active {
        background: var(--primary);
        color: var(--text);
        border-color: var(--primary);
    }

    nav button[aria-disabled="true"] {
        opacity: 0.4;
        cursor: not-allowed;
    }
</style>
