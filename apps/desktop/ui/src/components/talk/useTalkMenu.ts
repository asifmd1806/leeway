// Keeps the menu bar's (or the tray's) Talk menu and the talk shortcut in step with the bots and the voice settings:
// each bot with its picture, the primary one first with the shortcut, and how the island looks and where it opens.
// Where voice mode can't run, the menu goes away and the shortcut does nothing.

import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { useEffect } from "react";
import { avatarSource } from "@/lib/botAvatars";
import { BOT_ICONS } from "@/components/bots/BotPicture";
import { TALK_SHORTCUT } from "@/lib/talkKeys";
import { invoke, WEB } from "@/lib/transport";
import type { Bot } from "@/lib/types";
import { useApp } from "@/store/app";
import { useVoiceReady } from "@/store/talk";

const SIZE = 36;
// The three letter tones, as the bot pictures draw them: [fill, letter, ring].
const TONES: [string, string, string | null][] = [
  ["#1a1a1a", "#ffffff", null],
  ["#e8e8e8", "#1a1a1a", "#bdbdbd"],
  ["#ffffff", "#555555", "#bdbdbd"],
];

async function picture(bot: Bot): Promise<number[] | null> {
  const c = document.createElement("canvas");
  c.width = c.height = SIZE;
  const g = c.getContext("2d");
  if (!g) return null;
  const r = SIZE / 2;
  g.save();
  g.beginPath();
  g.arc(r, r, r - 1, 0, Math.PI * 2);
  g.clip();
  const pic = bot.picture;
  const avatar = avatarSource(pic);
  if (avatar || pic?.kind === "image") {
    const img = new Image();
    img.src = avatar ?? (pic?.kind === "image" ? pic.data : "");
    await img.decode().catch(() => undefined);
    g.drawImage(img, 0, 0, SIZE, SIZE);
    g.restore();
  } else {
    const [fill, ink, ring] = TONES[pic?.kind === "icon" ? 1 : pic?.kind === "letter" ? pic.tone : 0] ?? TONES[0];
    g.fillStyle = fill;
    g.fillRect(0, 0, SIZE, SIZE);
    g.restore();
    if (ring) {
      g.strokeStyle = ring;
      g.lineWidth = 1.5;
      g.beginPath();
      g.arc(r, r, r - 1.5, 0, Math.PI * 2);
      g.stroke();
    }
    if (pic?.kind === "icon") {
      const Icon = BOT_ICONS.find(([n]) => n === pic.name)?.[1];
      if (Icon) {
        const svg = renderToStaticMarkup(createElement(Icon, { size: 20, color: ink, strokeWidth: 2 }));
        const img = new Image();
        img.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
        await img.decode().catch(() => undefined);
        g.drawImage(img, (SIZE - 20) / 2, (SIZE - 20) / 2, 20, 20);
      }
    } else {
      g.fillStyle = ink;
      g.font = `600 ${Math.round(SIZE * 0.46)}px -apple-system, system-ui, sans-serif`;
      g.textAlign = "center";
      g.textBaseline = "middle";
      g.fillText((bot.name.trim()[0] || "?").toUpperCase(), r, r + 1);
    }
  }
  const blob = await new Promise<Blob | null>((ok) => c.toBlob(ok, "image/png"));
  return blob ? Array.from(new Uint8Array(await blob.arrayBuffer())) : null;
}

export function useTalkMenu() {
  const ready = useVoiceReady();
  const bots = useApp((s) => s.bots);
  const shortcut = useApp((s) => s.info?.settings.voice?.talk_shortcut) || TALK_SHORTCUT;
  const style = useApp((s) => s.info?.settings.voice?.panel_style) || null;
  const place = useApp((s) => s.info?.settings.voice?.panel_place) || null;
  useEffect(() => {
    if (WEB) return;
    let live = true;
    void (async () => {
      const list = ready
        ? await Promise.all(
            bots.map(async (b) => ({
              id: b.id,
              name: b.name,
              primary: !!b.primary,
              picture: await picture(b).catch(() => null),
            })),
          )
        : [];
      if (live)
        await invoke("talk_setup", { bots: list, shortcut: ready ? shortcut : null, style, place }).catch(
          () => undefined,
        );
    })();
    return () => {
      live = false;
    };
  }, [ready, bots, shortcut, style, place]);
}
