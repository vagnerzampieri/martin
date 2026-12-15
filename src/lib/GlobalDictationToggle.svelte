<script>
    import { invoke } from "@tauri-apps/api/core";
    import { listen } from "@tauri-apps/api/event";
    import { onMount, onDestroy } from "svelte";
    import { t, locale } from "./i18n.js";
    import { shortcutLabel } from "./shortcut.js";
    import ShortcutPicker from "./ShortcutPicker.svelte";

    let enabled = $state(false);
    let busy = $state(false);
    let shortcut = $state("");
    /** @type {string | null} */
    let backend = $state(null);
    let changing = $state(false);
    let error = $state("");
    /** @type {"idle" | "recording" | "transcribing" | "waiting" | "error"} */
    let phase = $state("idle");
    let message = $state("");
    /** @type {(() => void)[]} */
    let unlisteners = [];
    let destroyed = false;

    /** @param {{ enabled: boolean, backend: string | null, shortcut: string, changing: boolean, error: string | null }} status */
    function applyStatus(status) {
        enabled = status.enabled;
        backend = status.backend;
        shortcut = status.shortcut;
        changing = status.changing;
        error = status.error ?? "";
    }

    /** @param {Promise<() => void>} listening */
    async function keep(listening) {
        const un = await listening;
        if (destroyed) un();
        else unlisteners.push(un);
    }

    onMount(async () => {
        try {
            await keep(
                listen("global-dictation://state", (event) => {
                    phase = event.payload.state;
                    message = event.payload.message ?? "";
                }),
            );
            // Startup restore and other toggles change the status behind our back.
            await keep(
                listen("global-dictation://status", (event) =>
                    applyStatus(event.payload),
                ),
            );
        } catch (e) {
            error = String(e);
        }
        // Read after listening, so a change in between is not missed.
        try {
            applyStatus(await invoke("get_global_dictation_status"));
        } catch (e) {
            error = String(e);
        }
    });

    onDestroy(() => {
        destroyed = true;
        unlisteners.forEach((un) => un());
    });

    /** @param {Event & { currentTarget: HTMLInputElement }} e */
    async function toggle(e) {
        const input = e.currentTarget;
        const wanted = input.checked;
        input.checked = enabled;
        error = "";
        busy = true;
        try {
            applyStatus(
                await invoke("set_global_dictation", {
                    enabled: wanted,
                    language: locale,
                }),
            );
        } catch (err) {
            error = String(err);
        } finally {
            busy = false;
            input.checked = enabled;
        }
    }

    /** @param {string} wanted */
    async function changeShortcut(wanted) {
        error = "";
        busy = true;
        try {
            applyStatus(
                await invoke("change_global_dictation_shortcut", {
                    shortcut: wanted,
                    language: locale,
                }),
            );
        } catch (err) {
            error = String(err);
        } finally {
            busy = false;
        }
    }

    const stateKeys = {
        idle: "globalDictation.stateIdle",
        recording: "globalDictation.stateRecording",
        transcribing: "globalDictation.stateTranscribing",
        waiting: "globalDictation.stateWaiting",
        error: "globalDictation.stateError",
    };
</script>

<div class="global-dictation">
    <label>
        <input
            type="checkbox"
            checked={enabled}
            disabled={busy || changing}
            onchange={toggle}
        />
        {t("globalDictation.label")}{shortcut ? ` (${shortcutLabel(shortcut)})` : ""}
    </label>
    {#if enabled}
        <ShortcutPicker
            desktopAsks={backend === "portal"}
            busy={busy || changing}
            {changing}
            onPick={changeShortcut}
        />
        <div class="status state-{phase}" role="status">
            {t(stateKeys[phase] ?? stateKeys.idle)}{message ? `: ${message}` : ""}
        </div>
    {/if}
    {#if error}
        <div class="error">{error}</div>
    {/if}
</div>

<style>
    .global-dictation {
        margin-top: 16px;
        padding-top: 12px;
        border-top: 1px solid var(--border);
    }

    label {
        display: flex;
        align-items: center;
        gap: 8px;
        cursor: pointer;
    }

    .status {
        margin-top: 8px;
        font-size: 0.85rem;
        color: var(--text-muted);
    }

    .state-recording {
        color: var(--accent);
    }

    .state-transcribing,
    .state-waiting {
        color: var(--info);
    }

    .state-error,
    .error {
        color: var(--accent);
    }

    .error {
        margin-top: 8px;
        font-size: 0.85rem;
    }
</style>
