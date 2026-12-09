import { AlertDialog } from "radix-ui";
import { answerConfirm, useApp } from "@/store/app";
import { Button } from "@/components/ui/button";

// The yes-or-no question before something that can't be taken back (delete a chat, remove a project, replace a
// workbench).
export function ConfirmDialog() {
  const c = useApp((s) => s.confirm);
  return (
    <AlertDialog.Root open={!!c} onOpenChange={(o) => !o && answerConfirm(false)}>
      <AlertDialog.Portal>
        <AlertDialog.Overlay className="fixed inset-0 z-40 bg-[var(--backdrop)]" />
        <AlertDialog.Content className="fixed left-1/2 top-1/2 z-40 flex w-[min(420px,90vw)] -translate-x-1/2 -translate-y-1/2 flex-col gap-2.5 rounded-lg border border-border-strong bg-bg px-[22px] pb-4 pt-5 shadow-pop outline-none data-[state=open]:animate-[pop-in_.14s_ease-out]">
          <AlertDialog.Title className="m-0 text-[16px] font-semibold">{c?.title}</AlertDialog.Title>
          <AlertDialog.Description className="m-0 text-[13px] leading-normal text-text-3">{c?.text}</AlertDialog.Description>
          <div className="mt-2 flex justify-end gap-2">
            <AlertDialog.Cancel asChild>
              <Button>Cancel</Button>
            </AlertDialog.Cancel>
            <AlertDialog.Action asChild>
              <Button variant="danger" onClick={() => answerConfirm(true)}>
                {c?.ok}
              </Button>
            </AlertDialog.Action>
          </div>
        </AlertDialog.Content>
      </AlertDialog.Portal>
    </AlertDialog.Root>
  );
}
