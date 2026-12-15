<script>
    import { t } from "./i18n.js";
    import {
        cancelDictation,
        dictation,
        formatTime,
        isFinalizing,
        startDictation,
        stopDictation,
    } from "./dictationSession.js";
    import { finalizeProgress } from "./finalizeProgress.js";
    import FinalizingProgress from "./FinalizingProgress.svelte";
    import VuMeter from "./VuMeter.svelte";
    import GlobalDictationToggle from "./GlobalDictationToggle.svelte";

    const ACTIVITY = {
        listening: { class: "state-listening", label: "stateListening" },
        processing: { class: "state-processing", label: "stateProcessing" },
        paused: { class: "state-paused", label: "statePaused" },
    };
    let activity = $derived(ACTIVITY[$dictation.activity] ?? ACTIVITY.listening);
</script>

<div class="dictation">
    {#if $dictation.phase === "recording"}
        <div class="status {activity.class}">
            <span class="dot"></span>
            {t(activity.label)} · {formatTime($dictation.elapsed)}
        </div>
        <VuMeter peak={$dictation.peak} />
        <button class="btn-stop" onclick={stopDictation}>
            {t("stopDictation")}
        </button>
        {#if $dictation.stableText || $dictation.provisionalText}
            <div class="live-text">
                <pre><span class="stable">{$dictation.stableText}</span>{#if $dictation.stableText && $dictation.provisionalText}{" "}{/if}<span class="provisional">{$dictation.provisionalText}</span></pre>
                <small class="hint">{t("provisionalHint")}</small>
            </div>
        {/if}
    {:else if isFinalizing($dictation.phase)}
        <FinalizingProgress
            percent={$dictation.percent}
            liveText={$dictation.liveText}
            cancelling={$dictation.phase === "cancelling"}
            jobLabel={$dictation.jobLabel}
            onCancel={cancelDictation}
        />
    {:else if $dictation.phase === "starting"}
        <button class="btn-start" disabled>{t("startingDictation")}</button>
    {:else}
        <button
            class="btn-start"
            onclick={startDictation}
            disabled={$finalizeProgress.phase !== "idle"}
            aria-disabled={$finalizeProgress.phase !== "idle"}
            title={$finalizeProgress.phase !== "idle" ? t("dictationBusy") : ""}
        >
            {t("startDictation")}
        </button>
    {/if}

    {#if $dictation.error}
        <div class="error">{$dictation.error}</div>
    {/if}

    <GlobalDictationToggle />
</div>

<style>
    .dictation {
        display: flex;
        flex-direction: column;
        align-items: center;
        gap: 16px;
        padding: 32px;
    }

    .status {
        font-size: 1.2rem;
        display: flex;
        align-items: center;
        gap: 8px;
    }

    .status .dot {
        width: 12px;
        height: 12px;
        border-radius: 50%;
    }

    @keyframes pulse {
        0%, 100% { opacity: 1; }
        50% { opacity: 0.3; }
    }

    .btn-start {
        background: var(--info);
        color: white;
        font-size: 1.3rem;
        padding: 16px 48px;
    }

    .btn-stop {
        background: var(--primary);
        color: white;
        font-size: 1.3rem;
        padding: 16px 48px;
    }

    .error {
        color: var(--accent);
        background: rgba(233, 69, 96, 0.1);
        padding: 12px 16px;
        border-radius: var(--radius);
        max-width: 400px;
        text-align: center;
    }

    .live-text {
        width: 100%;
        max-width: 600px;
        margin-top: 8px;
    }

    .live-text pre {
        background: var(--surface);
        border: 1px solid var(--border);
        border-radius: var(--radius);
        padding: 20px;
        white-space: pre-wrap;
        word-wrap: break-word;
        font-family: inherit;
        font-size: 0.95rem;
        line-height: 1.6;
        max-height: 50vh;
        overflow-y: auto;
    }

    .state-listening .dot {
        background: var(--info);
        animation: pulse 1.4s infinite;
    }
    .state-processing .dot {
        background: var(--accent);
        animation: pulse 0.7s infinite;
    }
    .state-paused .dot {
        background: var(--border);
        animation: none;
        opacity: 0.6;
    }

    .live-text pre .stable {
        color: var(--text);
    }
    .live-text pre .provisional {
        color: var(--muted, #888);
        font-style: italic;
    }
    .live-text .hint {
        display: block;
        margin-top: 8px;
        font-size: 0.8rem;
        color: var(--muted, #888);
    }
</style>
