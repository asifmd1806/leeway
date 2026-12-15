import { KindRow, StudioMedia, VoiceRow, type MediaBlock, type Run } from "./StudioMedia";

// Settings > Studio's speech to text and text to speech, then the media providers, as the backend's `studio` block
// gives them (see `leeway_workbench_studio::voices::view`).

export interface StudioBlock {
  media: MediaBlock;
}

export function StudioVoices({ data, busy, run }: { data: StudioBlock; busy: boolean; run: Run }) {
  const { media } = data;
  const kind = (id: string) => media.kinds.find((k) => k.id === id);
  const stt = kind("speech_to_text");
  const tts = kind("text_to_speech");
  return (
    <>
      <section className="flex flex-col">
        {stt && <KindRow k={stt} busy={busy} run={run} />}
        {tts && (
          <>
            <KindRow k={tts} busy={busy} run={run} />
            <VoiceRow k={tts} busy={busy} run={run} />
          </>
        )}
      </section>
      <StudioMedia data={media} busy={busy} run={run} />
    </>
  );
}
