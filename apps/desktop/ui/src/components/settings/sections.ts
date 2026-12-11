// The sections of Settings, in the order the list on its left shows them, and which provider the Providers section
// has open (so Default model can send you to a provider's page).
import { Cpu, Layers, LayoutPanelLeft, MessageSquare, Network, Palette, Plug, Puzzle, Server, Shield, type LucideIcon } from "lucide-react";
import { create } from "zustand";
import type { SettingsPane } from "@/store/app";

export interface SectionInfo {
  id: SettingsPane;
  title: string;
  help: string;
  icon: LucideIcon;
}

export const SECTIONS: { group: string; items: SectionInfo[] }[] = [
  {
    group: "General",
    items: [
      { id: "model", title: "Default model", help: "The provider and model new sessions start with.", icon: Cpu },
      { id: "session", title: "Session", help: "How the chat shows a session, and whether tools ask before they run.", icon: MessageSquare },
      { id: "sandbox", title: "Sandbox", help: "Which files and network the model's commands can reach.", icon: Shield },
      { id: "appearance", title: "Appearance", help: "Theme, fonts and sizes, code colours and accessibility.", icon: Palette },
      { id: "hosts", title: "SSH hosts", help: "Other computers that projects can live on, and Leeway's relay on each.", icon: Network },
    ],
  },
  {
    group: "Models",
    items: [
      { id: "providers", title: "Providers", help: "The services Leeway can call, how each signs in, and its models.", icon: Server },
      { id: "tiers", title: "Subagent models", help: "The models subagents run on, by how hard the job is.", icon: Layers },
    ],
  },
  {
    group: "Extensions",
    items: [
      { id: "plugins", title: "Plugins", help: "Marketplaces, the plugins installed from them, and Leeway's own plugins.", icon: Puzzle },
      { id: "mcp", title: "MCP servers", help: "The MCP servers sessions connect to, and signing in to those that need it.", icon: Plug },
      { id: "workbenches", title: "Workbenches", help: "Tools, skills and side panels for one kind of work.", icon: LayoutPanelLeft },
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
