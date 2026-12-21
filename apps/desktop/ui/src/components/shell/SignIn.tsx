// What the web app shows a browser that hasn't signed in to `leeway serve` yet: the key, typed once. After that the
// browser keeps a cookie and opens straight into the app.

import { LoaderCircle } from "lucide-react";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import { webSignIn } from "@/lib/transport";
import { Mark } from "./Mark";

export function SignIn() {
  const [key, setKey] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const submit = async () => {
    setBusy(true);
    const err = await webSignIn(key.trim());
    if (err === null) {
      location.reload();
      return;
    }
    setError(err);
    setBusy(false);
  };
  return (
    <div className="flex h-screen items-center justify-center bg-bg px-6 font-ui text-text">
      <form
        className="flex w-full max-w-[340px] flex-col gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          if (key.trim() && !busy) void submit();
        }}
      >
        <div className="flex items-center gap-3">
          <Mark big />
          <h1 className="m-0 text-[20px] font-semibold tracking-[-.01em]">Leeway</h1>
        </div>
        <label htmlFor="web-key" className="font-semibold">
          Key
        </label>
        <input
          id="web-key"
          type="password"
          autoComplete="current-password"
          className="field -mt-2 w-full font-code text-[12.5px] [font-variant-ligatures:none]"
          value={key}
          autoFocus
          onChange={(e) => {
            setKey(e.target.value);
            setError(null);
          }}
        />
        {error && (
          <p role="alert" className="m-0 text-[12.5px] text-text">
            {error}
          </p>
        )}
        <Button variant="primary" type="submit" disabled={!key.trim() || busy}>
          {busy && <LoaderCircle className="animate-spin" />}
          Sign in
        </Button>
      </form>
    </div>
  );
}
