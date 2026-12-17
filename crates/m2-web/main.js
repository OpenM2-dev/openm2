// The page's start (index.html): the page's module, its errors said in the
// corner. A file of its own, not a script in the page, so that the page
// runs under a content security policy that allows only its own scripts
// (docs/server.md, "The page").
import init from "./pkg/m2_web.js";

init().catch((error) => {
  document.getElementById("status").textContent = String(error);
});
