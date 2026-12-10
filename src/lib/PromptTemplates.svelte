<script>
    import { invoke } from "@tauri-apps/api/core";
    import { onMount, tick } from "svelte";
    import { t } from "./i18n.js";
    import { deleteClick, hasUnsavedChanges, templateErrorKey, templatesChanged } from "./promptTemplates.js";

    /** @typedef {{ id: number, name: string, prompt: string }} PromptTemplate */

    let { onClose } = $props();

    /** @type {PromptTemplate[]} */
    let templates = $state([]);
    /** @type {number | null} null while writing a new template */
    let editingId = $state(null);
    let name = $state("");
    let prompt = $state("");
    let error = $state("");
    /** @type {number | null} the template whose delete is waiting for a second click */
    let armedDeleteId = $state(null);

    /** @type {HTMLElement | null} */
    let lastFocused = null;
    /** @type {HTMLInputElement | null} */
    let nameEl = null;

    onMount(async () => {
        lastFocused = /** @type {HTMLElement | null} */ (document.activeElement);
        await loadTemplates();
        await tick();
        nameEl?.focus();
    });

    async function loadTemplates() {
        try {
            const list = await invoke("list_prompt_templates");
            templates = list.templates;
        } catch (e) {
            error = String(e);
        }
    }

    /** @param {unknown} e */
    function showError(e) {
        const key = templateErrorKey(e);
        error = key ? t(key) : String(e);
    }

    function close() {
        lastFocused?.focus?.();
        onClose?.();
    }

    // Esc and a click outside are easy to hit by accident, so they keep a
    // draft open; the Close button is the deliberate way to discard it.
    function closeUnlessDraft() {
        if (hasUnsavedChanges({ editingId, name, prompt }, templates)) {
            error = t("templateUnsavedChanges");
            return;
        }
        close();
    }

    function startNew() {
        editingId = null;
        name = "";
        prompt = "";
        error = "";
        nameEl?.focus();
    }

    /** @param {PromptTemplate} template */
    function startEdit(template) {
        editingId = template.id;
        name = template.name;
        prompt = template.prompt;
        error = "";
        nameEl?.focus();
    }

    async function save() {
        try {
            if (editingId === null) {
                await invoke("create_prompt_template", { name, prompt });
            } else {
                await invoke("update_prompt_template", { id: editingId, name, prompt });
            }
            templatesChanged();
            startNew();
            await loadTemplates();
        } catch (e) {
            showError(e);
        }
    }

    /** @param {PromptTemplate} template */
    async function onDeleteClick(template) {
        const step = deleteClick(armedDeleteId, template.id);
        armedDeleteId = step.armedId;
        if (step.remove) await remove(template);
    }

    /** @param {PromptTemplate} template */
    async function remove(template) {
        try {
            await invoke("delete_prompt_template", { id: template.id });
            templatesChanged();
            if (editingId === template.id) startNew();
            await loadTemplates();
        } catch (e) {
            showError(e);
        }
    }

    /** @param {KeyboardEvent} e */
    function onWindowKeydown(e) {
        if (e.key === "Escape") closeUnlessDraft();
    }
</script>

<svelte:window onkeydown={onWindowKeydown} />

<div
    class="overlay"
    role="presentation"
    onclick={(e) => e.target === e.currentTarget && closeUnlessDraft()}
>
    <div class="modal" role="dialog" aria-modal="true" aria-label={t("promptTemplates")}>
        <header>
            <h2>{t("promptTemplates")}</h2>
        </header>

        {#if templates.length === 0}
            <p class="empty">{t("templatesEmpty")}</p>
        {:else}
            <ul>
                {#each templates as template (template.id)}
                    <li class:editing={editingId === template.id}>
                        <button class="name" onclick={() => startEdit(template)} title={t("editTemplate")}>
                            {template.name}
                        </button>
                        <button
                            class="remove"
                            class:armed={armedDeleteId === template.id}
                            onclick={() => onDeleteClick(template)}
                            onblur={() => armedDeleteId === template.id && (armedDeleteId = null)}
                            title={t("deleteTemplate")}
                            aria-label={`${t("deleteTemplate")} ${template.name}`}
                        >
                            {armedDeleteId === template.id ? t("confirmDeleteTemplate") : "×"}
                        </button>
                    </li>
                {/each}
            </ul>
        {/if}

        <div class="form">
            <label>
                {t("templateName")}
                <input type="text" bind:this={nameEl} bind:value={name} />
            </label>
            <label>
                {t("templatePrompt")}
                <textarea rows="6" bind:value={prompt}></textarea>
            </label>
            <p class="hint">{t("templatePlaceholderHint")}</p>
        </div>

        {#if error}
            <p class="error">{error}</p>
        {/if}

        <footer>
            {#if editingId !== null}
                <button onclick={startNew}>{t("newTemplate")}</button>
            {/if}
            <button class="primary" onclick={save} disabled={!name.trim() || !prompt.trim()}>
                {t("saveTemplate")}
            </button>
            <button class="close" onclick={close}>{t("close")}</button>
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
        width: min(560px, 90vw);
        max-height: 85vh;
        display: flex;
        flex-direction: column;
        overflow-y: auto;
    }

    h2 {
        font-size: 1.2rem;
        margin: 0;
    }

    .empty {
        color: var(--text-muted);
        text-align: center;
        margin: 16px 0;
    }

    ul {
        list-style: none;
        margin: 12px 0 0;
        padding: 0;
    }

    li {
        display: flex;
        align-items: center;
        justify-content: space-between;
        padding: 2px 4px;
        border-bottom: 1px solid var(--border);
    }

    li.editing .name {
        font-weight: 600;
    }

    .name {
        background: none;
        border: none;
        color: var(--text);
        text-align: left;
        flex: 1;
        padding: 6px 0;
        cursor: pointer;
    }

    .remove {
        background: none;
        border: none;
        color: var(--text-muted);
        font-size: 1.1rem;
        cursor: pointer;
        padding: 0 6px;
    }

    .remove:hover,
    .remove.armed {
        color: var(--danger, #c0392b);
    }

    .remove.armed {
        font-size: 0.85rem;
        font-weight: 600;
    }

    .form {
        display: flex;
        flex-direction: column;
        gap: 10px;
        margin-top: 16px;
    }

    label {
        display: flex;
        flex-direction: column;
        gap: 4px;
        font-size: 0.9rem;
    }

    textarea {
        font: inherit;
        resize: vertical;
    }

    .hint {
        color: var(--text-muted);
        font-size: 0.85rem;
        margin: 0;
    }

    .error {
        color: var(--danger, #c0392b);
        font-size: 0.85rem;
        margin: 8px 0 0;
    }

    footer {
        margin-top: 16px;
        display: flex;
        justify-content: flex-end;
        gap: 8px;
    }
</style>
