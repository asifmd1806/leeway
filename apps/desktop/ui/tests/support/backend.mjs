// A stand-in for the desktop app's backend: it keeps every command the window sends and answers each with what a
// test gave for it (`answer`), or with null.
const calls = [];
const answers = new Map();

export const backend = {
  calls,
  // What `cmd` answers from now on: a value, or a function of the command's arguments.
  answer(cmd, value) {
    answers.set(cmd, value);
  },
  // The arguments of each call of `cmd`, in order.
  sent(cmd) {
    return calls.filter((c) => c.cmd === cmd).map((c) => c.args);
  },
  reset() {
    calls.length = 0;
    answers.clear();
  },
  async invoke(cmd, args) {
    calls.push({ cmd, args });
    const a = answers.get(cmd);
    return typeof a === "function" ? a(args) : (a ?? null);
  },
};
