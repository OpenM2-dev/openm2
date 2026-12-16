// The import's writer (crates/m2-web/src/import_worker.rs starts it): a
// worker of the import's worker, so the files the import makes go into the
// browser's storage while it goes on converting. The first message is the
// import's folder; then each is a file, `{path, bytes}`, the bytes handed
// over, its path checked by the import. It writes several at once, the
// browser's storage being quicker so, and answers `{written}` (the file's
// size) for each, or `{failed, path}` with why, and then writes no more.
// It stays this short script, not the page's module, to cost the player's
// memory nothing more.
"use strict";

// The files written at once.
const AT_ONCE = 8;
// How long the browser may take to answer for a file, in milliseconds.
const PATIENCE = 60000;

let top = null;
const folders = new Map();
const waiting = [];
// The files being written, by path: when each began, and its handle once
// there is one. The handles are held here until written: Chrome left a few
// writes of an import unanswered (7 of 28,146) when only their pending
// promises held them.
const writing = new Map();
let failed = false;

// Tells the import why the file at `path` isn't written; then writes no more.
function fail(why, path) {
  if (!failed) postMessage({ failed: why, path });
  failed = true;
}

// The folder at `path` (`a/b`), made with the folders on the way, each once.
function folder(path) {
  if (path === "") return Promise.resolve(top);
  let made = folders.get(path);
  if (!made) {
    const slash = path.lastIndexOf("/");
    const parent = slash < 0 ? "" : path.slice(0, slash);
    made = folder(parent).then((handle) =>
      handle.getDirectoryHandle(path.slice(slash + 1), { create: true }),
    );
    folders.set(path, made);
  }
  return made;
}

// Writes the file, unflushed as `openm2 assets import` leaves its own:
// closing it is enough for the browser to read it.
async function write({ path, bytes }, held) {
  const slash = path.lastIndexOf("/");
  const parent = await folder(slash < 0 ? "" : path.slice(0, slash));
  held.file = await parent.getFileHandle(path.slice(slash + 1), { create: true });
  const access = await held.file.createSyncAccessHandle();
  try {
    const written = access.write(bytes);
    if (written !== bytes.byteLength) {
      throw new Error(`${written} of ${bytes.byteLength} bytes written`);
    }
  } finally {
    access.close();
  }
  return bytes.byteLength;
}

// Starts the waiting files, up to AT_ONCE.
function next() {
  while (!failed && writing.size < AT_ONCE && waiting.length > 0) {
    const file = waiting.shift();
    const held = { began: performance.now(), file: null };
    writing.set(file.path, held);
    write(file, held).then(
      (size) => {
        writing.delete(file.path);
        if (!failed) postMessage({ written: size });
        next();
      },
      (error) => {
        writing.delete(file.path);
        fail(String(error), file.path);
      },
    );
  }
}

// A write the browser never answers fails the import, which would
// otherwise wait for it forever.
setInterval(() => {
  const now = performance.now();
  for (const [path, held] of writing) {
    if (now - held.began > PATIENCE) {
      fail("the browser's storage didn't answer for a minute", path);
    }
  }
}, 5000);

onmessage = (event) => {
  if (top === null) {
    top = event.data;
    return;
  }
  waiting.push(event.data);
  next();
};
