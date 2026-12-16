// A world the page serves itself (crates/m2-web/src/server_worker.rs): the
// page's module, started by the Singleplayer page. Its first message
// carries the module the page compiled, so it is neither fetched nor
// compiled again, the world's name and the port the page's game reaches it
// through; then the page tells it when to stop.
import init, { server_worker } from "./pkg/m2_web.js";

onmessage = async (event) => {
  onmessage = null;
  try {
    await init({ module_or_path: event.data.module });
  } catch (error) {
    postMessage({ kind: "failed", text: `the page's module didn't start: ${error}` });
    return;
  }
  server_worker(event.data);
};
