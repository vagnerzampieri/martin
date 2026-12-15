import { it, expect } from "vitest";
import { shortcutFromKeydown, shortcutLabel } from "./shortcut.js";
import { t } from "./i18n.js";

/** @param {object} over @param {boolean} [superDown] */
const press = (over, superDown = false) =>
    shortcutFromKeydown({
        key: "", code: "", ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, ...over,
    }, superDown);

it("writes the combination the way the backend reads it", () => {
    expect(press({ key: "F9", code: "F9", ctrlKey: true, shiftKey: true })).toBe("Ctrl+Shift+F9");
    expect(press({ key: "j", code: "KeyJ", metaKey: true, altKey: true })).toBe("Alt+Super+J");
    expect(press({ key: " ", code: "Space", ctrlKey: true })).toBe("Ctrl+Space");
});

it("uses the physical key when Shift changes the character", () => {
    expect(press({ key: "!", code: "Digit1", ctrlKey: true, shiftKey: true })).toBe("Ctrl+Shift+1");
});

it("waits while only modifiers are down", () => {
    expect(press({ key: "Control", code: "ControlLeft", ctrlKey: true })).toBeNull();
    expect(press({ key: "AltGraph", code: "AltRight" })).toBeNull();
    expect(press({ key: "Dead", code: "" })).toBeNull();
});

it("shows the space bar in the UI language", () => {
    expect(shortcutLabel("Ctrl+Alt+Space")).toBe(`Ctrl+Alt+${t("key.space")}`);
    expect(shortcutLabel("Ctrl+Backspace")).toBe("Ctrl+Backspace");
});

it("keeps Super when the webview leaves it out of metaKey", () => {
    expect(press({ key: "j", code: "KeyJ", ctrlKey: true }, true)).toBe("Ctrl+Super+J");
    expect(press({ key: "Super", code: "MetaLeft" }, true)).toBeNull();
});

it("names the key by what it types, not by where it is", () => {
    expect(press({ key: "a", code: "KeyQ", ctrlKey: true })).toBe("Ctrl+A");
    expect(press({ key: ";", code: "Slash", ctrlKey: true })).toBe("Ctrl+Semicolon");
    expect(press({ key: "∆", code: "KeyJ", altKey: true })).toBe("Alt+J");
});

it("does not take a key the backend cannot name for another one", () => {
    expect(press({ key: "ç", code: "Semicolon", ctrlKey: true })).toBeNull();
});
