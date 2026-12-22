import { AlertDialog } from "radix-ui";
import { useKept } from "@/lib/kept";
import { answerConfirm, useApp } from "@/store/app";
import { Button } from "@/components/ui/button";

// The yes-or-no question before something that can't be taken back (delete a chat, remove a project, replace a
// workbench).
export function ConfirmDialog() {
  const live = useApp((s) => s.confirm);
  const c = useKept(live);
  return (
    <AlertDialog.Root open={!!live} onOpenChange={(o) => !o && answerConfirm(false)}>
      <AlertDialog.Portal>
        <AlertDialog.Overlay className="backdrop fixed inset-0 z-40 bg-[var(--backdrop)]" />
        <AlertDialog.Content className="fixed left-1/2 top-1/2 z-40 flex w-[min(420px,90vw)] -translate-x-1/2 -translate-y-1/2 flex-col gap-2.5 rounded-lg border border-border-strong bg-bg px-[22px] pb-4 pt-5 shadow-pop modal outline-none">
          <AlertDialog.Title className="m-0 text-[16px] font-semibold">{c?.title}</AlertDialog.Title>
          <AlertDialog.Description className="m-0 text-[13px] leading-normal text-text-3">
            {c?.text}
          </AlertDialog.Description>
          <div className="mt-2 flex justify-end gap-2">
            <AlertDialog.Cancel asChild>
              <Button>{c?.cancel || "Cancel"}</Button>
            </AlertDialog.Cancel>
            <AlertDialog.Action asChild>
              <Button variant={c?.plain ? "primary" : "danger"} onClick={() => answerConfirm(true)}>
                {c?.ok}
              </Button>
            </AlertDialog.Action>
          </div>
        </AlertDialog.Content>
      </AlertDialog.Portal>
    </AlertDialog.Root>
  );
}
