import { it, expect } from "vitest";
import { keepLatest } from "./keepLatest.js";

function deferred() {
    /** @type {(value: any) => void} */
    let resolve = () => {};
    /** @type {(error: any) => void} */
    let reject = () => {};
    const promise = new Promise((res, rej) => {
        resolve = res;
        reject = rej;
    });
    return { promise, resolve, reject };
}

it("delivers only the newest call when an older one settles later", async () => {
    const slow = deferred();
    const fast = deferred();
    const call = keepLatest((/** @type {any} */ d) => d.promise);
    const first = call(slow);
    const second = call(fast);
    fast.resolve("new");
    slow.resolve("old");
    expect(await second).toEqual({ current: true, value: "new" });
    expect(await first).toEqual({ current: false });
});

it("cancel makes a pending call stale", async () => {
    const d = deferred();
    const call = keepLatest(() => d.promise);
    const pending = call();
    call.cancel();
    d.resolve("x");
    expect(await pending).toEqual({ current: false });
});

it("rethrows the error of a current call", async () => {
    const call = keepLatest(() => Promise.reject(new Error("boom")));
    await expect(call()).rejects.toThrow("boom");
});

it("swallows the error of a stale call", async () => {
    const d = deferred();
    const call = keepLatest((/** @type {any} */ x) => x ?? d.promise);
    const stale = call();
    call(Promise.resolve(1));
    d.reject(new Error("late"));
    expect(await stale).toEqual({ current: false });
});
