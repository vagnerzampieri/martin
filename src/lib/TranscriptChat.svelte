<script>
    import { invoke } from "@tauri-apps/api/core";
    import { t } from "./i18n.js";
    import { summaryButton } from "./aiStatus.js";
    import { appendExchange, chatErrorKey, isSendKey, pendingQuestion, trackPending } from "./chat.js";
    import { logError } from "./log.js";

    let { transcriptionId, transcriptText, aiStatus, onChooseBackend } = $props();

    /** @type {Array<{ id: number, role: "user" | "assistant", content: string, createdAt: string }>} */
    let messages = $state([]);
    let question = $state("");
    let asking = $state(false);
    /** The question being answered, shown until its answer arrives. */
    let pendingText = $state("");
    let armedClear = $state(false);
    let error = $state("");

    let action = $derived(summaryButton(aiStatus));
    let hasText = $derived(transcriptText.trim() !== "");
    let blockedReason = $derived(
        !hasText ? t("chatNothingToAsk") : action.action === "disabled" && action.reasonKey ? t(action.reasonKey) : ""
    );
    let canType = $derived(hasText && action.action !== "disabled" && !asking);

    /** @param {number} id */
    function loadMessages(id) {
        invoke("list_chat_messages", { transcriptionId: id })
            .then((list) => {
                if (id === transcriptionId) messages = list;
            })
            .catch((e) => logError("chat messages", e));
    }

    // Loads again when the view switches to another transcription. A question
    // asked before the panel was last closed may still be on its way.
    $effect(() => {
        const id = transcriptionId;
        messages = [];
        error = "";
        armedClear = false;
        loadMessages(id);
        const waiting = pendingQuestion(id);
        if (waiting) awaitEarlierQuestion(id, waiting);
    });

    /**
     * @param {number} id
     * @param {{ question: string, answer: Promise<any> }} waiting
     */
    async function awaitEarlierQuestion(id, waiting) {
        asking = true;
        pendingText = waiting.question;
        try {
            await waiting.answer;
            if (id === transcriptionId) loadMessages(id);
        } catch (e) {
            if (id !== transcriptionId) return;
            error = describe(e);
            if (question.trim() === "") question = waiting.question;
        } finally {
            asking = false;
        }
    }

    /** @param {unknown} e */
    function describe(e) {
        const key = chatErrorKey(e);
        return `${t("chatError")}: ${key ? t(key) : e}`;
    }

    async function ask() {
        if (action.action === "choose") {
            onChooseBackend();
            return;
        }
        if (!canType || question.trim() === "") return;
        const id = transcriptionId;
        asking = true;
        pendingText = question;
        error = "";
        try {
            const saved = await trackPending(
                id,
                question,
                invoke("ask_about_transcription", { transcriptionId: id, question })
            );
            if (id !== transcriptionId) return;
            messages = appendExchange(messages, saved);
            question = "";
        } catch (e) {
            if (id === transcriptionId) error = describe(e);
        } finally {
            asking = false;
        }
    }

    /** @param {KeyboardEvent} event */
    function onKeydown(event) {
        if (!isSendKey(event)) return;
        event.preventDefault();
        ask();
    }

    async function onClearClick() {
        if (!armedClear) {
            armedClear = true;
            return;
        }
        armedClear = false;
        try {
            await invoke("clear_chat", { transcriptionId });
            messages = [];
            error = "";
        } catch (e) {
            error = String(e);
        }
    }
</script>

<section class="chat">
    <div class="chat-header">
        <h3 class="chat-heading">{t("chatHeading")}</h3>
        {#if messages.length > 0}
            <button
                class="btn-clear"
                class:armed={armedClear}
                onclick={onClearClick}
                onblur={() => (armedClear = false)}
                disabled={asking}
            >
                {armedClear ? t("chatConfirmClear") : t("chatClear")}
            </button>
        {/if}
    </div>

    {#if messages.length > 0 || asking}
        <ol class="messages">
            {#each messages as message (message.id)}
                <li class="message {message.role}">{message.content}</li>
            {/each}
            {#if asking}
                <li class="message user">{pendingText}</li>
                <li class="message assistant thinking">
                    {t("chatThinking")}
                    <small>{t("chatSlowNote")}</small>
                </li>
            {/if}
        </ol>
    {/if}

    {#if error}
        <div class="error">{error}</div>
    {/if}

    {#if blockedReason}
        <p class="blocked">{blockedReason}</p>
    {/if}

    <div class="ask">
        <textarea
            rows="2"
            bind:value={question}
            onkeydown={onKeydown}
            placeholder={t("chatPlaceholder")}
            disabled={!canType}
        ></textarea>
        <button
            class="btn-ask"
            onclick={ask}
            disabled={asking || !hasText || action.action === "disabled" || (action.action !== "choose" && question.trim() === "")}
            title={action.reasonKey ? t(action.reasonKey) : ""}
        >
            {t("chatAsk")}
        </button>
    </div>
</section>

<style>
    .chat {
        margin-top: 24px;
    }

    .chat-header {
        display: flex;
        justify-content: space-between;
        align-items: center;
        margin-bottom: 8px;
    }

    .chat-heading {
        color: var(--primary);
        margin: 0;
    }

    .messages {
        list-style: none;
        margin: 0 0 12px;
        padding: 0;
        display: flex;
        flex-direction: column;
        gap: 8px;
    }

    .message {
        white-space: pre-wrap;
        word-wrap: break-word;
        line-height: 1.5;
        padding: 10px 14px;
        border-radius: var(--radius);
        border: 1px solid var(--border);
        max-width: 85%;
    }

    .message.user {
        align-self: flex-end;
        background: var(--surface);
    }

    .message.assistant {
        align-self: flex-start;
        border-color: var(--primary);
    }

    .thinking {
        color: var(--text-muted);
        display: flex;
        flex-direction: column;
        gap: 4px;
    }

    .thinking small {
        font-size: 0.8rem;
    }

    .blocked {
        color: var(--text-muted);
        font-size: 0.85rem;
        margin: 0 0 8px;
    }

    .ask {
        display: flex;
        gap: 8px;
        align-items: flex-end;
    }

    textarea {
        flex: 1;
        resize: vertical;
        font: inherit;
        padding: 8px 10px;
        border-radius: var(--radius);
        border: 1px solid var(--border);
        background: var(--surface);
        color: var(--text);
    }

    .btn-ask,
    .btn-clear {
        background: var(--surface);
        color: var(--text);
        border: 1px solid var(--border);
        border-radius: var(--radius);
        padding: 6px 12px;
        cursor: pointer;
    }

    .btn-ask:disabled,
    .btn-clear:disabled,
    textarea:disabled {
        opacity: 0.5;
        cursor: not-allowed;
    }

    .btn-clear.armed {
        border-color: var(--accent);
        color: var(--accent);
    }

    .error {
        color: var(--accent);
        margin-bottom: 8px;
    }
</style>
