// The sections of Settings, in the order the list on its left shows them, and which provider the Providers section
// has open (so Default model can send you to a provider's page).
import {
  AudioLines,
  Bell,
  Cpu,
  LayoutPanelLeft,
  MessageSquare,
  MonitorSmartphone,
  Network,
  Palette,
  Puzzle,
  Server,
  Shield,
  Sparkles,
  type LucideIcon,
} from "lucide-react";
import { create } from "zustand";
import { invoke } from "@/lib/transport";
import type { NavigationTone } from "@/lib/navigationIcons";
import type { Catalog } from "@/lib/types";
import type { SettingsPane } from "@/store/app";

export interface SectionInfo {
  id: SettingsPane;
  title: string;
  help?: string;
  icon: LucideIcon;
  tone: NavigationTone;
}

export const SECTIONS: { group: string; items: SectionInfo[] }[] = [
  {
    group: "General",
    items: [
      {
        id: "model",
        title: "Default model",
        help: "The model new chats and threads start with.",
        icon: Cpu,
        tone: "violet",
      },
      {
        id: "session",
        title: "Session",
        help: "How the chat shows a session, and whether tools ask before they run.",
        icon: MessageSquare,
        tone: "blue",
      },
      { id: "notifications", title: "Notifications", icon: Bell, tone: "rose" },
      {
        id: "sandbox",
        title: "Sandbox",
        help: "Which files and network the model's commands can reach.",
        icon: Shield,
        tone: "green",
      },
      {
        id: "appearance",
        title: "Appearance",
        help: "Themes, fonts, code colors, terminal and accessibility.",
        icon: Palette,
        tone: "rose",
      },
      { id: "hosts", title: "SSH hosts", icon: Network, tone: "teal" },
      { id: "web", title: "Web app", icon: MonitorSmartphone, tone: "blue" },
    ],
  },
  {
    group: "Models",
    items: [
      {
        id: "providers",
        title: "Providers",
        help: "The services Leeway can call, how each signs in, and its models.",
        icon: Server,
        tone: "orange",
      },
      { id: "voice", title: "Voice", icon: AudioLines, tone: "teal" },
    ],
  },
  {
    group: "Extensions",
    items: [
      { id: "plugins", title: "Plugins", icon: Puzzle, tone: "violet" },
      { id: "skills", title: "Skills", icon: Sparkles, tone: "amber" },
      {
        id: "workbenches",
        title: "Workbenches",
        help: "Tools, skills and side panels for one kind of work.",
        icon: LayoutPanelLeft,
        tone: "slate",
      },
    ],
  },
];

export const ALL_SECTIONS = SECTIONS.flatMap((g) => g.items);

// What the Providers section shows: the list of providers (`provider` null), one provider's page, the services to
// add one from (`adding`), or the form that adds or changes one (`form`; a null name is a new custom endpoint).
export interface ProviderPageState {
  provider: string | null;
  adding: boolean;
  form: { name: string | null } | null;
}

export const useProviderPage = create<ProviderPageState>(() => ({ provider: null, adding: false, form: null }));

// Back to the list of providers.
export const resetProviderPage = () => useProviderPage.setState({ provider: null, adding: false, form: null });

// Every installed workbench that has settings of its own (a choice, or an MCP server to sign in to) gets a section under
// Extensions, below Workbenches. Settings > Workbenches only installs and uninstalls them.
export interface WorkbenchSection {
  name: string;
  title: string;
}

export const useWorkbenchSections = create<{ items: WorkbenchSection[] }>(() => ({ items: [] }));

export async function refreshWorkbenchSections() {
  try {
    const c = await invoke<Catalog>("list_workbenches");
    const items = c.workbenches
      .filter((r) => r.installed && (!!r.mcp_servers?.length || !!r.choices?.length))
      .map((r) => ({ name: r.name, title: r.title || r.name }));
    useWorkbenchSections.setState({ items });
  } catch {
    // keep the sections already listed
  }
}

export const workbenchPane = (name: string): SettingsPane => `wb:${name}`;
export const paneWorkbench = (pane: SettingsPane) => (pane.startsWith("wb:") ? pane.slice(3) : null);
