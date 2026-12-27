// The shared visual shell for chat-like message inputs. Each surface owns its
// capabilities and keyboard behavior; only the presentational classes are shared.
export const composerShell =
  "relative flex items-end gap-1.5 rounded-[22px] border border-border-strong bg-bg p-1.5 shadow-pop transition-colors focus-within:border-text-3";

export const composerInput =
  "relative max-h-[40vh] min-h-8 w-full resize-none overflow-y-auto border-0 bg-transparent py-[5px] font-chat text-chat leading-[1.55] outline-none disabled:cursor-not-allowed";
