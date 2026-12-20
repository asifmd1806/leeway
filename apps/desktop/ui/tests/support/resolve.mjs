// Lets the tests import the window's code as Vite does: `@/` is src/, and an import may leave out `.ts`, `.tsx`
// or `/index.ts`.
import { existsSync, statSync } from "node:fs";
import { fileURLToPath, pathToFileURL } from "node:url";

const src = new URL("../../src/", import.meta.url);
const endings = [".ts", ".tsx", "/index.ts", "/index.tsx"];

export async function resolve(specifier, context, next) {
  let url;
  if (specifier.startsWith("@/")) url = new URL(specifier.slice(2), src);
  else if ((specifier.startsWith("./") || specifier.startsWith("../")) && context.parentURL?.startsWith("file:"))
    url = new URL(specifier, context.parentURL);
  if (url) {
    const path = fileURLToPath(url);
    if (!(existsSync(path) && statSync(path).isFile())) {
      const found = endings.map((e) => path + e).find((p) => existsSync(p));
      if (found) return next(pathToFileURL(found).href, context);
    }
  }
  return next(specifier, context);
}
