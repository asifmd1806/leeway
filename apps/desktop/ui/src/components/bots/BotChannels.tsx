import { useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { invoke } from "@/lib/transport";
import type { Bot } from "@/lib/types";
import { openBot } from "@/store/app";

interface ChannelMessage {
  id: string;
  author: "person";
  target?: string | null;
  text: string;
  t: number;
  delivery?: "pending" | "submitted" | "uncertain" | null;
  task_id?: string | null;
}
interface Channel {
  id: string;
  name: string;
  participants: string[];
  messages: ChannelMessage[];
}

export function BotChannels({ bots }: { bots: Bot[] }) {
  const [channels, setChannels] = useState<Channel[]>([]);
  const [selected, setSelected] = useState("");
  const [name, setName] = useState("");
  const [members, setMembers] = useState<string[]>([]);
  const [note, setNote] = useState("");
  const [target, setTarget] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const room = channels.find((c) => c.id === selected);
  const locals = bots.filter((b) => b.workdir.kind !== "ssh");
  const botName = (id: string) => bots.find((b) => b.id === id)?.name ?? "Removed bot";
  const refresh = async () => {
    try {
      setChannels(await invoke<Channel[]>("list_bot_channels"));
      setError("");
    } catch (e) {
      setError(String(e));
    }
  };
  useEffect(() => {
    void refresh();
  }, []);
  const run = async (operation: () => Promise<void>) => {
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      await operation();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };
  const store = (c: Channel) => {
    setChannels((previous) => [...previous.filter((old) => old.id !== c.id), c]);
    setSelected(c.id);
  };
  const create = () =>
    run(async () => {
      store(await invoke<Channel>("create_bot_channel", { name, participants: members }));
      setName("");
      setMembers([]);
      setTarget("");
    });
  const post = (send_as_task: boolean) =>
    run(async () => {
      if (!room) return;
      store(
        await invoke<Channel>("post_bot_channel_note", {
          id: room.id,
          text: note,
          target: target || null,
          send_as_task,
        }),
      );
      setNote("");
    });
  return (
    <section className="flex flex-col gap-3 rounded-md border border-border p-4">
      <div className="flex items-center justify-between">
        <h2 className="m-0 text-sm font-semibold">Local bot channels</h2>
        <Button variant="ghost" onClick={() => void refresh()} disabled={busy}>
          Refresh
        </Button>
      </div>
      <p className="m-0 text-xs text-text-3">
        A shared coordination log for you. Notes do not notify bots. Sending a task explicitly starts only the selected
        bot; results stay in its own task and chat.
      </p>
      {!!error && (
        <p role="alert" className="m-0 text-sm text-text">
          {error}
        </p>
      )}
      <div className="flex flex-wrap items-center gap-2">
        <input
          aria-label="Channel name"
          placeholder="New channel name"
          maxLength={80}
          value={name}
          onChange={(e) => setName(e.target.value)}
          className="rounded border border-border bg-bg p-2 text-sm"
        />
        {locals.map((b) => (
          <label key={b.id} className="flex items-center gap-1 text-xs">
            <input
              type="checkbox"
              checked={members.includes(b.id)}
              onChange={(e) =>
                setMembers((old) => (e.target.checked ? [...old, b.id] : old.filter((id) => id !== b.id)))
              }
            />
            {b.name}
          </label>
        ))}
        <Button disabled={busy || !name.trim() || !members.length} onClick={() => void create()}>
          Create channel
        </Button>
      </div>
      {channels.length > 0 && (
        <select
          aria-label="Channel"
          value={selected}
          disabled={busy}
          onChange={(e) => {
            setSelected(e.target.value);
            setTarget("");
            setNote("");
          }}
          className="rounded border border-border bg-bg p-2 text-sm"
        >
          <option value="">Choose a channel</option>
          {channels.map((c) => (
            <option key={c.id} value={c.id}>
              #{c.name}
            </option>
          ))}
        </select>
      )}
      {room && (
        <>
          <div className="flex flex-wrap items-center gap-2 text-xs text-text-3">
            Participants:
            {room.participants.map((id) => (
              <Button
                key={id}
                variant="ghost"
                disabled={!locals.some((b) => b.id === id)}
                onClick={() => void openBot(id)}
              >
                {botName(id)}
              </Button>
            ))}
          </div>
          <div className="max-h-72 overflow-y-auto rounded border border-border p-2">
            {!room.messages.length && <p className="m-0 text-xs text-text-3">No notes yet.</p>}
            {room.messages.map((m) => (
              <article key={m.id} className="border-b border-border py-2 last:border-0">
                <div className="text-xs font-medium">You {m.target ? `→ @${botName(m.target)}` : ""}</div>
                <p className="my-1 whitespace-pre-wrap break-words text-sm">{m.text}</p>
                <p className="m-0 text-xs text-text-3">
                  {m.delivery === "submitted"
                    ? `Task submitted: ${m.task_id}`
                    : m.delivery
                      ? "Delivery uncertain or pending. Check the bot task list before sending again."
                      : "Saved note; not sent."}
                </p>
              </article>
            ))}
          </div>
          <select
            aria-label="Target bot"
            value={target}
            disabled={busy}
            onChange={(e) => setTarget(e.target.value)}
            className="rounded border border-border bg-bg p-2 text-sm"
          >
            <option value="">No target (note only)</option>
            {room.participants
              .filter((id) => locals.some((b) => b.id === id))
              .map((id) => (
                <option key={id} value={id}>
                  @{botName(id)}
                </option>
              ))}
          </select>
          <textarea
            aria-label="Channel note or task"
            value={note}
            disabled={busy}
            onChange={(e) => setNote(e.target.value)}
            rows={3}
            className="rounded border border-border bg-bg p-2 text-sm"
          />
          <div className="flex flex-wrap gap-2">
            <Button disabled={busy || !note.trim()} onClick={() => void post(false)}>
              Save note
            </Button>
            <Button variant="primary" disabled={busy || !target || !note.trim()} onClick={() => void post(true)}>
              Send to selected bot as task
            </Button>
          </div>
        </>
      )}
    </section>
  );
}
