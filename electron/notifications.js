// Shows notifications, and keeps what Electron needs kept: a Notification
// that nothing holds is collected, and on macOS it goes from Notification
// Center with its click. One the system wouldn't show says so in its
// "failed" event (macOS takes them only from a signed app you've allowed),
// which goes to the log, the same reason once.
const KEEP = 32;

export function createRaise({ failed }) {
  const held = new Set();
  let last = null;
  return function raise(note) {
    held.add(note);
    // Not every system says when one is closed, so the oldest go.
    if (held.size > KEEP) held.delete(held.values().next().value);
    note.on("click", () => held.delete(note));
    note.on("close", () => held.delete(note));
    note.on("failed", (_event, error) => {
      held.delete(note);
      if (error !== last) failed((last = error));
    });
    note.show();
  };
}
