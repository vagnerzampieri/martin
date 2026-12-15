<script>
    import { t } from "./i18n.js";
    import { isSuper, shortcutFromKeydown } from "./shortcut.js";

    /** @type {{ desktopAsks: boolean, busy: boolean, changing: boolean, onPick: (shortcut: string) => void }} */
    let { desktopAsks, busy, changing, onPick } = $props();

    let capturing = $state(false);
    let asking = $derived(desktopAsks && changing);
    // WebKitGTK does not report Super in metaKey.
    let superDown = false;

    function start() {
        if (desktopAsks) {
            onPick("");
            return;
        }
        superDown = false;
        capturing = true;
    }

    /** @param {KeyboardEvent} e */
    function capture(e) {
        if (!capturing) return;
        e.preventDefault();
        e.stopPropagation();
        if (e.key === "Escape") {
            capturing = false;
            return;
        }
        if (e.repeat) return;
        if (isSuper(e)) superDown = true;
        const shortcut = shortcutFromKeydown(e, superDown);
        if (!shortcut) return;
        capturing = false;
        onPick(shortcut);
    }

    /** @param {KeyboardEvent} e */
    function release(e) {
        if (isSuper(e)) superDown = false;
    }
</script>

<svelte:window onkeydowncapture={capture} onkeyupcapture={release} onblur={() => (capturing = false)} />

<div class="picker">
    {#if capturing || asking}
        <span role="status">
            {t(asking ? "globalDictation.desktopAsks" : "globalDictation.pressShortcut")}
        </span>
    {:else}
        <button onclick={start} disabled={busy}>{t("globalDictation.changeShortcut")}</button>
    {/if}
</div>

<style>
    .picker {
        margin-top: 8px;
        font-size: 0.85rem;
        color: var(--text-muted);
    }

    button {
        padding: 4px 10px;
        font-size: 0.85rem;
        background: transparent;
        color: var(--text-muted);
        border: 1px solid var(--border);
    }
</style>
