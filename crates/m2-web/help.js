// A helper of the import (crates/m2-web/src/helpers.rs): the page's
// module, started by the import's worker. Its first message carries the
// module the import's worker compiled, so it is neither fetched nor
// compiled again, and the player's client; then it does the jobs it is
// sent.
import init, { import_helper } from "./pkg/m2_web.js";

onmessage = async (event) => {
  onmessage = null;
  try {
    await init({ module_or_path: event.data.module });
  } catch (error) {
    postMessage({ failed: `the page's module didn't start: ${error}` });
    return;
  }
  import_helper(event.data);
};
