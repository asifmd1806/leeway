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

// The original collection's group order is stable; these are presentation-only metadata.
export const AVATAR_CATEGORIES = [
  {
    label: "Essentials",
    tags: "assistant coordinator general bot robot researcher developer film writing planning creative",
  },
  {
    label: "Creative & STEM",
    tags: "architecture engineering science medicine health gardening food music art design",
  },
  {
    label: "Knowledge",
    tags: "education teaching library finance data analysis detective journalism photography space research",
  },
  { label: "Adventure", tags: "travel sport fitness ocean aviation outdoors exploration mindfulness" },
  { label: "Craft & trades", tags: "making repair mechanical wood metal pottery fashion electric agriculture" },
  { label: "Strategy", tags: "navigation language diplomacy law history maps museum design" },
  { label: "Entertainment", tags: "gaming animation production film sound audio magic performing dance" },
  { label: "Discovery", tags: "nature weather geology robotics chemistry math archaeology plants research" },
] as const;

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

export const AVATAR_FILTERS = ["All", ...AVATAR_CATEGORIES.map((c) => c.label), "Other styles"] as const;
export function filterAvatars(query: string, category = "All") {
  const terms = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
  return BOT_AVATARS.filter((avatar, index) => {
    const group = AVATAR_CATEGORIES[Math.floor(index / 8)];
    if (category !== "All" && category !== group.label) return false;
    const text = [avatar.label, group.label, group.tags, INDIVIDUAL_TAGS[avatar.id.slice(7)]].join(" ").toLowerCase();
    // Exact role/individual tags rank above broad group terms.
    return terms.every((term) => text.includes(term));
  }).sort((a, b) => {
    const score = (avatar: typeof a) =>
      terms.filter((t) => (avatar.label + " " + (INDIVIDUAL_TAGS[avatar.id.slice(7)] || "")).toLowerCase().includes(t))
        .length;
    return score(b) - score(a);
  });
}
export function matchesPictureStyle(query: string, label: string, tags = "") {
  return query
    .trim()
    .toLowerCase()
    .split(/\s+/)
    .filter(Boolean)
    .every((term) => (label + " " + tags).toLowerCase().includes(term));
}
