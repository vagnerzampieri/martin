/**
 * Wraps an async function so that only the most recent call's outcome is
 * delivered: a call that settles after a newer call (or after `cancel()`)
 * resolves to `{ current: false }`, even if it failed.
 * @template T
 * @param {(...args: any[]) => Promise<T>} fn
 */
export function keepLatest(fn) {
    let latest = 0;

    /** @param {any[]} args @returns {Promise<{ current: true, value: T } | { current: false }>} */
    async function call(...args) {
        const mine = ++latest;
        try {
            const value = await fn(...args);
            return mine === latest ? { current: true, value } : { current: false };
        } catch (error) {
            if (mine === latest) throw error;
            return { current: false };
        }
    }

    call.cancel = () => {
        latest++;
    };

    return call;
}
