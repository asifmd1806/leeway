import type { BotPictureValue } from "@/lib/types";

// Stable bundled names match AVATAR_ICONS in leeway-core. Never derive paths from user input.
export const BOT_AVATARS = [
  "Atlas",
  "Lumen",
  "Ember",
  "Sprout",
  "Orbit",
  "Echo",
  "Prism",
  "Bolt",
  "Architect",
  "Engineer",
  "Scientist",
  "Medic",
  "Gardener",
  "Chef",
  "Musician",
  "Artist",
  "Teacher",
  "Librarian",
  "Accountant",
  "Analyst",
  "Detective",
  "Journalist",
  "Photographer",
  "Astronomer",
  "Diver",
  "Aviator",
  "Sailor",
  "Mountaineer",
  "Cyclist",
  "Runner",
  "Yogi",
  "Explorer",
  "Mechanic",
  "Carpenter",
  "Blacksmith",
  "Potter",
  "Tailor",
  "Electrician",
  "Farmer",
  "Beekeeper",
  "Navigator",
  "Translator",
  "Diplomat",
  "Judge",
  "Historian",
  "Cartographer",
  "Curator",
  "Designer",
  "Game Master",
  "Animator",
  "Producer",
  "Director",
  "Sound Engineer",
  "Magician",
  "Puppeteer",
  "Dancer",
  "Ranger",
  "Meteorologist",
  "Geologist",
  "Roboticist",
  "Chemist",
  "Mathematician",
  "Archaeologist",
  "Botanist",
].map((label) => ({
  id: `avatar-${label.toLowerCase().replaceAll(" ", "-")}`,
  label,
  path: `/bot-avatars/${label.toLowerCase().replaceAll(" ", "-")}.png`,
}));

export function avatarSource(picture?: BotPictureValue): string | undefined {
  return picture?.kind === "icon" ? BOT_AVATARS.find(({ id }) => id === picture.name)?.path : undefined;
}

const INDIVIDUAL_TAGS: Record<string, string> = {
  atlas: "coordinator assistant black orange",
  lumen: "research explorer magnifier sage",
  ember: "video film camera media",
  sprout: "plants garden green",
  orbit: "space astronaut cosmic purple",
  echo: "developer programmer coding laptop software purple",
  prism: "writer author books paper quill blue",
  bolt: "planner task checklist productivity yellow",
};

// Search the names and a few natural aliases, without introducing categories or grouping.
export function filterAvatars(query: string) {
  return BOT_AVATARS.filter((avatar) =>
    matchesPictureStyle(query, avatar.label, INDIVIDUAL_TAGS[avatar.id.slice(7)] || ""),
  );
}

export function matchesPictureStyle(query: string, label: string, tags = "") {
  return query
    .trim()
    .toLowerCase()
    .split(/\s+/)
    .filter(Boolean)
    .every((term) => (label + " " + tags).toLowerCase().includes(term));
}
