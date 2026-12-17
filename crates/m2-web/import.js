// The import's worker (crates/m2-web/src/import_worker.rs): the page's
// module, started without a window; it listens for the launcher page's
// message once it is ready.
import init, { import_worker } from "./pkg/m2_web.js";

await init();
import_worker();
