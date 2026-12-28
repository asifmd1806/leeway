// Studio sound replies carry WAV bytes inline, not a resource URL. Fetching a data: URL is blocked by the desktop
// window's connect-src CSP; decode its base64 payload directly instead of making any network request.
const WAV_PREFIX = "data:audio/wav;base64,";

export async function decodeStudioWav(ac: AudioContext, wav: string): Promise<AudioBuffer> {
  if (!wav.startsWith(WAV_PREFIX) || wav.length === WAV_PREFIX.length) {
    throw new Error("Studio returned an invalid WAV audio response");
  }
  const binary = atob(wav.slice(WAV_PREFIX.length));
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
  return ac.decodeAudioData(bytes.buffer);
}
