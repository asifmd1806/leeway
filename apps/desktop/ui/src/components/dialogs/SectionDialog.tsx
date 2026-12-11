import { useEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { createSection, useApp } from "@/store/app";

// Naming a new section: from the sidebar's + menu, or from a project's menu (the project then moves into it).
export function SectionDialog() {
  const open = useApp((s) => s.sectionDialog);
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const field = useRef<HTMLInputElement>(null);
  useEffect(() => {
    if (open) setName("");
  }, [open]);
  const close = () => useApp.setState({ sectionDialog: null });
  const save = async () => {
    if (!open || !name.trim() || busy) return;
    setBusy(true);
    const ok = await createSection(name, open.project);
    setBusy(false);
    if (ok) close();
  };
  return (
    <Dialog
      open={!!open}
      onClose={close}
      title="New section"
      initialFocus={field}
      className="w-[min(400px,calc(100vw-32px))]"
      footer={
        <>
          <Button onClick={close}>Cancel</Button>
          <Button variant="primary" disabled={!name.trim() || busy} onClick={() => void save()}>
            Create
          </Button>
        </>
      }
    >
      <input
        ref={field}
        aria-label="Section name"
        placeholder="Name"
        value={name}
        maxLength={80}
        spellCheck={false}
        className="field w-full px-2.5 py-[7px] text-[13px]"
        onChange={(e) => setName(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter") {
            e.preventDefault();
            void save();
          }
        }}
      />
    </Dialog>
  );
}
