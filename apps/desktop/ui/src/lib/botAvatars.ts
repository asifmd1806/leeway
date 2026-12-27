import type { BotPictureValue } from "@/lib/types";

// Stable bundled names match AVATAR_ICONS in leeway-core. Never derive paths from user input.
export const BOT_AVATARS = ["Atlas", "Lumen", "Ember", "Sprout", "Orbit", "Echo", "Prism", "Bolt"].map((label) => ({
  id: `avatar-${label.toLowerCase()}`,
  label,
  path: `/bot-avatars/${label.toLowerCase()}.png`,
}));

export function avatarSource(picture?: BotPictureValue): string | undefined {
  return picture?.kind === "icon" ? BOT_AVATARS.find(({ id }) => id === picture.name)?.path : undefined;
}
