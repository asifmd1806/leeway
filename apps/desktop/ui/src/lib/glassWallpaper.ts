/** Two images fit comfortably beside the existing window preferences. Never retain the source file/path. */
export const MAX_GLASS_IMAGE_CHARS = 350_000;
const MAX_SOURCE_BYTES = 8 * 1024 * 1024;
const MAX_SOURCE_PIXELS = 24_000_000;
export const GLASS_IMAGE_TYPES = "image/jpeg,image/png,image/webp";

// Only the bounded JPEG encoding we produce may reach a CSS url() or an img src.
export function cleanGlassImage(value: unknown): string | null {
  if (typeof value !== "string" || value.length > MAX_GLASS_IMAGE_CHARS) return null;
  return /^data:image\/jpeg;base64,\/9j\/[A-Za-z0-9+/]*={0,2}$/.test(value) ? value : null;
}

export function cleanGlassColor(value: unknown, fallback: string): string {
  return typeof value === "string" && /^#[0-9a-f]{6}$/i.test(value) ? value.toLowerCase() : fallback;
}

/** Decode locally, flatten transparency, downsample and re-encode without source metadata. */
export async function prepareGlassWallpaper(file: File, fill: string): Promise<string> {
  if (!GLASS_IMAGE_TYPES.split(",").includes(file.type)) throw new Error("Choose a JPEG, PNG or WebP image.");
  if (!file.size || file.size > MAX_SOURCE_BYTES) throw new Error("Choose an image smaller than 8 MB.");
  const header = new Uint8Array(await file.slice(0, 12).arrayBuffer());
  const jpeg = header[0] === 0xff && header[1] === 0xd8 && header[2] === 0xff;
  const png = [137, 80, 78, 71, 13, 10, 26, 10].every((n, i) => header[i] === n);
  const webp =
    String.fromCharCode(...header.slice(0, 4)) === "RIFF" && String.fromCharCode(...header.slice(8, 12)) === "WEBP";
  if (
    !(
      (file.type === "image/jpeg" && jpeg) ||
      (file.type === "image/png" && png) ||
      (file.type === "image/webp" && webp)
    )
  )
    throw new Error("The file does not match a supported image format.");
  const data = await new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () =>
      typeof reader.result === "string" ? resolve(reader.result) : reject(new Error("Could not read the image."));
    reader.onerror = () => reject(new Error("Could not read the image."));
    reader.readAsDataURL(file);
  });
  const image = new Image();
  await new Promise<void>((resolve, reject) => {
    image.onload = () => resolve();
    image.onerror = () => reject(new Error("This image could not be decoded."));
    image.src = data;
  });
  const w = image.naturalWidth,
    h = image.naturalHeight;
  if (!w || !h || w > 8192 || h > 8192 || w * h > MAX_SOURCE_PIXELS)
    throw new Error("Choose an image below 24 megapixels and 8192 pixels per side.");
  const canvas = document.createElement("canvas");
  const ctx = canvas.getContext("2d");
  if (!ctx) throw new Error("Image conversion is unavailable in this window.");
  for (const edge of [1600, 1200, 900]) {
    const scale = Math.min(1, edge / Math.max(w, h));
    canvas.width = Math.max(1, Math.round(w * scale));
    canvas.height = Math.max(1, Math.round(h * scale));
    ctx.fillStyle = cleanGlassColor(fill, "#181820");
    ctx.fillRect(0, 0, canvas.width, canvas.height);
    ctx.drawImage(image, 0, 0, canvas.width, canvas.height);
    for (const quality of [0.84, 0.72, 0.6, 0.48]) {
      const jpeg = cleanGlassImage(canvas.toDataURL("image/jpeg", quality));
      if (jpeg) return jpeg;
    }
  }
  throw new Error("The image could not be compressed enough. Choose a smaller image.");
}
