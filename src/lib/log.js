// Frontend lines for the same log file the Rust side writes. Like the Rust
// logs, they carry context, ids and errors, never transcript text.

import { error, info } from "@tauri-apps/plugin-log";

/**
 * @param {string} context
 * @param {unknown} value
 * @returns {string}
 */
export function formatLogLine(context, value) {
    return `[${context}] ${describe(value)}`;
}

/** @param {unknown} value */
function describe(value) {
    if (typeof value === "string" || value instanceof Error) return String(value);
    try {
        return JSON.stringify(value) ?? String(value);
    } catch {
        return String(value);
    }
}

/**
 * Sends a line without waiting: a logging failure must never break the UI
 * path it sits on.
 * @param {(message: string) => Promise<void>} write
 * @param {string} line
 */
function send(write, line) {
    try {
        write(line).catch(() => {});
    } catch {
        // No Tauri runtime (server rendering, tests): nothing to log to.
    }
}

/**
 * @param {string} context
 * @param {unknown} err
 */
export function logError(context, err) {
    send(error, formatLogLine(context, err));
}

/**
 * @param {string} context
 * @param {unknown} message
 */
export function logInfo(context, message) {
    send(info, formatLogLine(context, message));
}
