// The same evidence is returned to both Studio's settings and the project's model override.
type Support = "documented" | "unsupported" | "unknown";

export interface VideoCapabilities {
  registry_error?: string;
  model: string;
  source: string | null;
  checked_on: string | null;
  start_frame: Support;
  end_frame: Support;
  reference_images: Support;
  frames_with_reference_images: Support;
  max_reference_images: number | null;
  max_total_images: number | null;
  duration_seconds: { min: number; max: number } | null;
  interpolation_max_seconds: number | null;
  native_audio: Support;
  continuity_quality: Support;
  constraints: string[];
}

const label = (s: Support) =>
  s === "documented" ? "Documented" : s === "unsupported" ? "Unsupported" : "Unknown";

export function VideoCapabilitySummary({ value }: { value?: VideoCapabilities | null }) {
  if (!value) return null;
  if (value.registry_error) return (
    <p role="alert" className="mb-2 rounded-md border border-border px-2.5 py-1.5 text-[12px] text-text-2">
      Video registry unavailable: {value.registry_error}
    </p>
  );
  const limit = value.max_total_images !== null
    ? `${value.max_total_images} images total, including anchors`
    : value.max_reference_images !== null
      ? `${value.max_reference_images} appearance images`
      : "Image limit unknown";
  return (
    <details className="mb-2 rounded-md border border-border px-2.5 py-1.5 text-[12px] text-text-3">
      <summary className="cursor-pointer text-text-2">
        {value.source ? "Video capabilities · " + limit : "Video capabilities · Unknown"}
      </summary>
      <dl className="mt-2 grid grid-cols-[1fr_auto] gap-x-3 gap-y-1">
        {([
          ["Start frame", value.start_frame], ["End frame", value.end_frame],
          ["Appearance references", value.reference_images],
          ["Frames + references", value.frames_with_reference_images], ["Native audio", value.native_audio],
          ["Continuity quality", value.continuity_quality],
        ] as const).map(([name, status]) => (
          <div key={name} className="contents">
            <dt>{name}</dt><dd className="m-0 text-text-2">{label(status)}</dd>
          </div>
        ))}
        {value.duration_seconds && <>
          <dt>Duration</dt><dd className="m-0">{value.duration_seconds.min}–{value.duration_seconds.max}s</dd>
        </>}
        {value.interpolation_max_seconds != null && <>
          <dt>End-frame duration limit</dt><dd className="m-0">{value.interpolation_max_seconds}s</dd>
        </>}
      </dl>
      {value.constraints?.map((note) => <p key={note} className="mt-2">{note}</p>)}
      <p className="mt-2">Documented inputs do not guarantee continuity or account access. No live quality test implied.</p>
      {value.source && <p className="mt-1 break-all select-text">Source: {value.source} · Checked {value.checked_on}</p>}
    </details>
  );
}
