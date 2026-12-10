<script>
    import { invoke } from "@tauri-apps/api/core";
    import { onMount } from "svelte";
    import { t } from "./i18n.js";
    import { aiSettingsSaved } from "./aiStatus.js";

    let { onClose } = $props();

    /** @typedef {{ claude_available: boolean, ollama_running: boolean, ollama_models: string[], backend: string | null, ollama_model: string | null }} AiStatus */
    let status = $state(/** @type {AiStatus | null} */ (null));
    let backend = $state("");
    let model = $state("");
    let autoTitles = $state(false);
    let error = $state("");
    let saving = $state(false);

    /** @type {HTMLElement | null} */
    let lastFocused = null;

    let ollamaUsable = $derived(!!status?.ollama_running && status.ollama_models.length > 0);
    let canSave = $derived(backend === "claude" || (backend === "ollama" && !!model));

    onMount(async () => {
        lastFocused = /** @type {HTMLElement | null} */ (document.activeElement);
        try {
            const [loaded, auto] = await Promise.all([
                /** @type {Promise<AiStatus>} */ (invoke("ai_status")),
                /** @type {Promise<boolean>} */ (invoke("get_auto_titles")),
            ]);
            autoTitles = auto;
            status = loaded;
            backend = loaded.backend ?? (loaded.claude_available || !ollamaUsable ? "claude" : "ollama");
            const models = loaded.ollama_models;
            const saved = loaded.ollama_model;
            model = saved && models.includes(saved) ? saved : (models[0] ?? "");
        } catch (e) {
            error = String(e);
        }
    });

    function close() {
        lastFocused?.focus?.();
        onClose?.();
    }

    async function save() {
        saving = true;
        error = "";
        try {
            await invoke("set_ai_backend", {
                backend,
                ollamaModel: backend === "ollama" ? model : null,
            });
            await invoke("set_auto_titles", { enabled: autoTitles });
            aiSettingsSaved();
            close();
        } catch (e) {
            error = String(e);
        } finally {
            saving = false;
        }
    }

    /** @param {KeyboardEvent} e */
    function onOverlayKeydown(e) {
        if (e.key === "Escape") close();
    }
</script>

<svelte:window onkeydown={onOverlayKeydown} />

<div
    class="overlay"
    role="presentation"
    onclick={(e) => e.target === e.currentTarget && close()}
>
    <div class="modal" role="dialog" aria-modal="true" aria-label={t("aiSettingsTitle")}>
        <h2>{t("aiSettingsTitle")}</h2>

        {#if status}
            <label class="option">
                <input type="radio" name="ai-backend" value="claude" bind:group={backend} />
                <span>{t("aiClaude")}</span>
                {#if !status.claude_available}
                    <span class="missing">{t("aiNotInstalled")}</span>
                {/if}
            </label>
            <label class="option">
                <input type="radio" name="ai-backend" value="ollama" bind:group={backend} />
                <span>{t("aiOllama")}</span>
                {#if !ollamaUsable}
                    <span class="missing">{t("aiNotInstalled")}</span>
                {/if}
            </label>

            {#if backend === "ollama"}
                {#if ollamaUsable}
                    <label class="model">
                        <span>{t("aiModel")}</span>
                        <select bind:value={model}>
                            {#each status.ollama_models as name (name)}
                                <option value={name}>{name}</option>
                            {/each}
                        </select>
                    </label>
                {:else}
                    <p class="hint">{t("aiOllamaHint")}</p>
                {/if}
            {/if}

            <label class="option auto-titles">
                <input type="checkbox" bind:checked={autoTitles} />
                <span>{t("autoTitles")}</span>
            </label>
            <p class="hint">{t("autoTitlesHint")}</p>
        {/if}

        {#if error}
            <p class="error">{error}</p>
        {/if}

        <footer>
            <button class="secondary" onclick={close}>{t("close")}</button>
            <button onclick={save} disabled={!canSave || saving}>{t("aiSave")}</button>
        </footer>
    </div>
</div>

<style>
    .overlay {
        position: fixed;
        inset: 0;
        background: rgba(0, 0, 0, 0.5);
        display: flex;
        align-items: center;
        justify-content: center;
        z-index: 100;
    }

    .modal {
        background: var(--surface);
        border: 1px solid var(--border);
        border-radius: 8px;
        padding: 20px;
        width: min(440px, 90vw);
        display: flex;
        flex-direction: column;
        gap: 10px;
        text-align: left;
    }

    h2 {
        font-size: 1.2rem;
        margin: 0 0 6px;
    }

    .option {
        display: flex;
        align-items: center;
        gap: 8px;
        cursor: pointer;
    }

    .auto-titles {
        margin-top: 8px;
    }

    .missing {
        color: var(--text-muted);
        font-size: 0.85rem;
    }

    .model {
        display: flex;
        align-items: center;
        gap: 8px;
        margin-left: 24px;
    }

    .model select {
        flex: 1;
    }

    .hint {
        color: var(--text-muted);
        font-size: 0.9rem;
        margin: 0 0 0 24px;
    }

    .error {
        color: var(--danger, #c0392b);
        font-size: 0.85rem;
        margin: 0;
    }

    footer {
        margin-top: 8px;
        display: flex;
        justify-content: flex-end;
        gap: 8px;
    }
</style>
