// One short message at the bottom of the window ("Copied", "Settings saved"), replaced by the next.

import { create } from "zustand";

interface ToastState {
  text: string | null;
  id: number;
  show: (text: string, ms?: number) => void;
  hide: () => void;
}

let timer: ReturnType<typeof setTimeout> | undefined;

export const useToast = create<ToastState>((set, get) => ({
  text: null,
  id: 0,
  show: (text, ms = 4000) => {
    clearTimeout(timer);
    set({ text, id: get().id + 1 });
    timer = setTimeout(() => set({ text: null }), ms);
  },
  hide: () => set({ text: null }),
}));

export const toast = (text: string, ms?: number) => useToast.getState().show(text, ms);
