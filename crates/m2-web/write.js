// The import's writer (crates/m2-web/src/import_worker.rs starts it): a
// worker of the import's worker, so the files the import makes go into the
// browser's storage while it goes on converting. The first message is the
// import's folder; then each is a file to keep there, `{name, bytes}`,
// the bytes handed over: a bundle of the import's files, or last their
// index. It writes several at once, the browser's storage being quicker
// so, and answers `{written}` (the file's size) for each, or
// `{failed, name}` with why, and then writes no more.
// It stays this short script, not the page's module, to cost the player's
// memory nothing more.
"use strict";

// The files written at once.
const AT_ONCE = 8;
// How long the browser may take to answer for a file, in milliseconds.
const PATIENCE = 60000;

let top = null;
const waiting = [];
// The files being written, by name: when each began, and its handle once
// there is one. The handles are held here until written: Chrome left a few
// writes of an import unanswered (7 of 28,146) when only their pending
// promises held them.
const writing = new Map();
let failed = false;

// Tells the import why the file `name` isn't written; then writes no more.
function fail(why, name) {
  if (!failed) postMessage({ failed: why, name });
  failed = true;
}

// Writes the file, flushed: the index, written last, then never names a
// bundle the disk lost.
async function write({ name, bytes }, held) {
  held.file = await top.getFileHandle(name, { create: true });
  const access = await held.file.createSyncAccessHandle();
  try {
    const written = access.write(bytes);
    if (written !== bytes.byteLength) {
      throw new Error(`${written} of ${bytes.byteLength} bytes written`);
    }
    access.flush();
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
    writing.set(file.name, held);
    write(file, held).then(
      (size) => {
        writing.delete(file.name);
        if (!failed) postMessage({ written: size });
        next();
      },
      (error) => {
        writing.delete(file.name);
        fail(String(error), file.name);
      },
    );
  }
}

// A write the browser never answers fails the import, which would
// otherwise wait for it forever.
setInterval(() => {
  const now = performance.now();
  for (const [name, held] of writing) {
    if (now - held.began > PATIENCE) {
      fail("the browser's storage didn't answer for a minute", name);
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
