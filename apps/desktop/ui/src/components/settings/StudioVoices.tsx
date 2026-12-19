import { KindRow, StudioMedia, VoiceRow, type MediaBlock, type Run } from "./StudioMedia";

// Settings > Studio's speech to text, text to speech and video to text, then generation, as the backend's `studio` block
// gives them (see `leeway_workbench_studio::voices::view`).

export interface StudioBlock {
  media: MediaBlock;
}

export function StudioVoices({ data, busy, run }: { data: StudioBlock; busy: boolean; run: Run }) {
  const { media } = data;
  const kind = (id: string) => media.kinds.find((k) => k.id === id);
  const stt = kind("speech_to_text");
  const tts = kind("text_to_speech");
  const watch = kind("video_to_text");
  return (
    <>
      <section className="flex flex-col">
        {stt && stt.providers.length > 0 && <KindRow k={stt} busy={busy} run={run} />}
        {tts && tts.providers.length > 0 && (
          <>
            <KindRow k={tts} busy={busy} run={run} />
            <VoiceRow k={tts} busy={busy} run={run} />
          </>
        )}
        {watch && watch.providers.length > 0 && <KindRow k={watch} busy={busy} run={run} />}
      </section>
      <StudioMedia data={media} busy={busy} run={run} />
    </>
  );
}
