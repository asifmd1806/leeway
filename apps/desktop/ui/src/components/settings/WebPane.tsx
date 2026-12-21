// Settings > Web app: the browsers signed in to `leeway serve`, each with when it was last used and Sign out. In the
// web app, this browser is marked, and signing it out goes back to the sign-in.

import { useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { Empty, Tag } from "@/components/ui/misc";
import { agoWords } from "@/lib/format";
import { invoke, WEB, webSignOut } from "@/lib/transport";
import { toast } from "@/store/toast";

interface WebDevice {
  id: string;
  name: string;
  signed_in: number;
  last_used: number;
  current?: boolean;
}

export function WebPane() {
  const [list, setList] = useState<WebDevice[] | null>(null);
  const refresh = () =>
    invoke<WebDevice[]>("web_devices")
      .then(setList)
      .catch((e) => toast(String(e)));
  useEffect(() => {
    void refresh();
  }, []);

  const signOut = async (d: WebDevice | null) => {
    try {
      if (d?.current) return await webSignOut();
      await invoke("web_sign_out", d ? { id: d.id } : {});
      if (!d && WEB) return location.reload();
      await refresh();
    } catch (e) {
      toast(String(e));
    }
  };

  if (!list) return null;
  if (!list.length) return <Empty className="py-3.5">No browsers signed in</Empty>;
  return (
    <div>
      {list.map((d) => (
        <div key={d.id} className="flex items-center gap-2.5 border-b border-border py-2.5">
          <span className="min-w-0 truncate text-[13.5px] font-medium">{d.name}</span>
          {d.current && <Tag>This browser</Tag>}
          <span className="min-w-0 flex-1 truncate text-right text-[12.5px] text-text-3">{agoWords(d.last_used)}</span>
          <Button size="sm" onClick={() => void signOut(d)}>
            Sign out
          </Button>
        </div>
      ))}
      {list.length > 1 && (
        <div className="flex justify-end pt-3.5">
          <Button size="sm" variant="danger" onClick={() => void signOut(null)}>
            Sign out all
          </Button>
        </div>
      )}
    </div>
  );
}
