import { t } from "./i18n.js";

const MODIFIER_KEYS = ["Control", "Alt", "AltGraph", "Shift", "Meta", "Super", "Hyper", "OS"];

/** What each key types on a US keyboard, the one the backend names keys after. */
const PUNCTUATION = {
    Minus: "-_",
    Equal: "=+",
    Comma: ",<",
    Period: ".>",
    Slash: "/?",
    Semicolon: ";:",
    Quote: "'\"",
    Backquote: "`~",
    BracketLeft: "[{",
    BracketRight: "]}",
    Backslash: "\\|",
};

/** @param {{ key: string, code: string }} event */
export function isSuper({ key, code }) {
    return /^(Meta|OS|Super)/.test(code) || key === "Super" || key === "Meta";
}

/**
 * The backend looks a key up by what it types, so on other layouts the
 * position (`code`) alone would name a different key. Null when the backend
 * has no name for it, such as Ç.
 * @param {{ key: string, code: string }} event
 */
function keyName({ key, code }) {
    if (/^[a-z]$/i.test(key)) return key.toUpperCase();
    const typed = Object.entries(PUNCTUATION).find(([, chars]) => chars.includes(key));
    if (typed) return typed[0];
    if (code in PUNCTUATION || code.startsWith("Intl")) return null;
    return code.replace(/^(Key|Digit)/, "") || null;
}

/**
 * The combination a keydown makes, as the backend writes it (`Ctrl+Shift+F9`),
 * or null while there is none to use yet.
 * @param {{ key: string, code: string, ctrlKey: boolean, altKey: boolean, shiftKey: boolean, metaKey: boolean }} event
 * @param {boolean} [superDown] for webviews that leave Super out of `metaKey`
 */
export function shortcutFromKeydown(event, superDown = false) {
    if (MODIFIER_KEYS.includes(event.key) || isSuper(event)) return null;
    const key = keyName(event);
    if (!key) return null;
    return [
        event.ctrlKey && "Ctrl",
        event.altKey && "Alt",
        event.shiftKey && "Shift",
        (event.metaKey || superDown) && "Super",
        key,
    ]
        .filter(Boolean)
        .join("+");
}

/**
 * In the UI language.
 * @param {string} shortcut
 */
export function shortcutLabel(shortcut) {
    return shortcut.replace(/\bSpace\b/g, t("key.space"));
}
