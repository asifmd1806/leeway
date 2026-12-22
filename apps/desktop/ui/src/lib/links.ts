// Opening a link from a chat or a terminal in the computer's own browser (in the web app, a new tab).

import { invoke, WEB } from "./transport";
import { toast } from "../store/toast";

export async function openLink(url: string) {
  if (WEB) {
    window.open(url, "_blank", "noopener,noreferrer");
  } else {
    await invoke("open_link", { url }).catch((e) => toast(String(e), 6000));
  }
}
