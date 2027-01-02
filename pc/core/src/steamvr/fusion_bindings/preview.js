try {
    if (l.controller_type === "psvrp_gestures" && l.save_type === "autosave" && l.binding.category === "steamvr_input") {
        const preview = new WebSocket("ws://localhost:ENDPOINT" + "?" + (performance.timeOrigin + performance.now()));
        const timer = setTimeout(() => preview.close(), 1500);
        preview.onopen = () => {
            try { preview.send(r); } catch { preview.close(); }
        };
        preview.onclose = () => clearTimeout(timer);
    }
} catch {}
