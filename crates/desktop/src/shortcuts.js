// Run once in the desktop window. Handle Ctrl+N before the browser's
// default action, including when no element inside the app has focus.
function shortcut(event) {
    if (event.isComposing || event.altKey || event.metaKey || event.shiftKey) return;
    if (event.ctrlKey && (event.code === "KeyN" || event.key.toLowerCase() === "n")) {
        event.preventDefault();
        if (!event.repeat) dioxus.send("new");
    } else if (event.key === "Escape" && !event.ctrlKey && !event.repeat) {
        dioxus.send("escape");
    }
}

window.addEventListener("keydown", shortcut, true);
try {
    await dioxus.recv();
} finally {
    window.removeEventListener("keydown", shortcut, true);
}
