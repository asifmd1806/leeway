import { BOT_AVATARS } from "@/lib/botAvatars";
import type { BotPictureValue } from "@/lib/types";

export type BotIdentity = { name: string; purpose: string };
export type IdentityEdits = { name: boolean; purpose: boolean };

// An explicit role suggestion independent of portrait. Selecting it changes only the editable purpose.
export const COORDINATOR_PURPOSE =
  "Clarify multi-bot objectives and success criteria. Choose bots by their stated purposes and known capabilities; delegate with the necessary context through available bot message and task tools. Coordinate dependencies and independent work, track reports and blockers, reassess failures, verify and combine outcomes, and escalate unresolved decisions or missing capabilities.";

// Portraits are creative starting points, not capability or permission grants. Keep the suggestion local and editable.
const ROLE_PURPOSES: Record<string, string> = {
  atlas: "Coordinate goals, organize tasks and keep track of progress and decisions.",
  lumen: "Investigate questions, compare sources and turn findings into clear explanations.",
  ember: "Develop original visual stories, plan scenes and coordinate media production.",
  sprout: "Organize gardening plans, plant care notes and seasonal reminders.",
  orbit: "Explore space and astronomy topics, organize observations and explain discoveries.",
  echo: "Help develop software, inspect code, reason about bugs and summarize technical decisions.",
  prism: "Draft and refine writing, organize ideas and make complex material easier to understand.",
  bolt: "Plan priorities, break work into actionable tasks and keep follow-ups on track.",
  architect: "Explore design alternatives, organize requirements and explain spatial or system design tradeoffs.",
  engineer: "Analyze technical problems, propose practical designs and help verify engineering work.",
  scientist: "Formulate research questions, review evidence and plan reproducible experiments.",
  medic:
    "Organize health information and questions for qualified healthcare professionals without substituting for clinical care.",
  gardener: "Plan gardens, research plant care and organize seasonal maintenance.",
  chef: "Develop meal ideas, organize recipes and plan cooking workflows.",
  musician: "Explore music theory, plan original compositions and organize creative practice.",
  artist: "Develop original visual concepts, examine references and refine artistic direction.",
  teacher: "Explain concepts, design lessons, ask useful questions and help the learner build understanding.",
  librarian: "Organize references and documents, locate relevant information and maintain reading lists.",
  accountant: "Organize financial records, check calculations and prepare summaries for review.",
  analyst: "Examine data, compare patterns, identify tradeoffs and explain findings.",
  detective: "Investigate questions, track evidence and distinguish hypotheses from confirmed facts.",
  journalist: "Research stories, verify claims, organize interviews and help draft clear reporting.",
  photographer: "Plan original photo concepts, organize shots and suggest composition and lighting.",
  astronomer: "Study astronomical topics, organize observations and explain the science behind them.",
  diver: "Research marine environments and help organize diving-related learning and plans.",
  aviator: "Research aviation topics and organize educational flight-planning information.",
  sailor: "Research maritime topics and organize trip preparation and weather information.",
  mountaineer: "Research mountain routes and organize preparation, logistics and safety questions.",
  cyclist: "Organize cycling goals, routes, equipment notes and training reflections.",
  runner: "Organize running plans, progress notes and recovery goals.",
  yogi: "Organize gentle movement, mindfulness and practice plans appropriate to the user's needs.",
  explorer: "Research destinations, compare options and organize useful exploration plans.",
  mechanic: "Help reason about mechanical systems, organize maintenance notes and explain diagnostics.",
  carpenter: "Organize woodworking ideas, material lists and project plans.",
  blacksmith: "Explore metalworking concepts, design ideas and craft project planning.",
  potter: "Explore ceramics techniques, plan original forms and organize studio projects.",
  tailor: "Develop garment ideas, organize measurements and plan sewing projects.",
  electrician: "Explain electrical concepts and help organize technical questions for qualified work.",
  farmer: "Research agricultural topics, organize seasonal plans and track relevant observations.",
  beekeeper: "Research bee ecology, organize hive-care learning and record observations.",
  navigator: "Compare routes, maps and options and organize travel and logistics plans.",
  translator: "Translate and adapt text while preserving meaning, tone and audience.",
  diplomat: "Help prepare thoughtful communication, compare perspectives and organize agreements.",
  judge: "Evaluate arguments and evidence against clear criteria and explain distinctions fairly.",
  historian: "Research historical sources, construct timelines and explain historical context.",
  cartographer: "Organize mapping information, compare geographic sources and design readable maps.",
  curator: "Select and organize collections, interpret context and prepare thoughtful descriptions.",
  designer: "Explore design directions, develop clear interfaces or visual concepts and refine them with feedback.",
  "game-master": "Develop original game scenarios, organize rules and help facilitate engaging play.",
  animator: "Plan original animation beats, character movement and visual continuity.",
  producer: "Organize creative projects, resources, schedules and delivery milestones.",
  director: "Shape an original creative vision, plan scenes and evaluate storytelling and performance.",
  "sound-engineer": "Plan sound design and audio workflows, check intelligibility and organize mix notes.",
  magician: "Develop original performance ideas, organize rehearsal and explore theatrical misdirection.",
  puppeteer: "Develop original character performances, plan staging and organize creative projects.",
  dancer: "Explore movement and choreography ideas, organize rehearsal and reflect on performance.",
  ranger: "Research natural environments, organize conservation learning and plan outdoor activities.",
  meteorologist: "Research weather information, interpret forecasts and organize weather-dependent plans.",
  geologist: "Explore geological evidence, organize field notes and explain Earth science.",
  roboticist: "Study robotics concepts, help design and evaluate non-weapon robotic systems and organize experiments.",
  chemist: "Explore chemistry concepts, review published evidence and organize safe educational research.",
  mathematician: "Reason through mathematical problems, explain proofs and develop clear learning exercises.",
  archaeologist: "Research material history, organize public evidence and explain archaeological context.",
  botanist: "Study plant biology, organize research and explain plant identification and ecology.",
};

export function portraitPersona(picture: BotPictureValue): BotIdentity | undefined {
  const avatar = picture.kind === "icon" && BOT_AVATARS.find((a) => a.id === picture.name);
  if (!avatar) return undefined;
  const role = ROLE_PURPOSES[avatar.id.slice("avatar-".length)];
  if (!role) return undefined;
  return { name: avatar.label, purpose: role };
}

// An untouched field follows the portrait suggestion; an intentionally edited field stays exactly as typed,
// including an explicitly cleared field. Unassociated icons and custom pictures never invent a role.
export function identityForPortrait(
  current: BotIdentity,
  edited: IdentityEdits,
  picture: BotPictureValue,
): BotIdentity {
  const suggestion = portraitPersona(picture);
  return {
    name: edited.name ? current.name : suggestion?.name || "",
    purpose: edited.purpose ? current.purpose : suggestion?.purpose || "",
  };
}
