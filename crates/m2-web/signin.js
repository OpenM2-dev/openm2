// The page's sign-in window (`m2_net::web`, `SIGN_IN_CHANNEL`): the game's
// page opens it here, then sends it to the provider, which sends it back
// here with `?code=…&state=…` (or `?error=…`). This page passes that query
// to the game's page on a BroadcastChannel, which only pages of this origin
// hear, and closes. The game's page checks the state; this page reads
// nothing of the query and shows none of it.
"use strict";

const query = location.search.slice(1);
const status = document.getElementById("status");
if (query) {
  // The code leaves the address bar and the history at once.
  history.replaceState(null, "", location.pathname);
  const channel = new BroadcastChannel("openm2-sign-in");
  channel.postMessage(query);
  channel.close();
  status.textContent = "Back to the game. You can close this window.";
  window.close();
}
