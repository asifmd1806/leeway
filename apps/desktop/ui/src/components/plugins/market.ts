// What the plugins view reads from the backend's `plugin_market` command, and the call itself.
import { invoke } from "@/lib/transport";

export type MarketRow = {
  name: string;
  source: string;
  description: string;
  plugins: number;
  installed: number;
  error?: string | null;
  // Entries of its file that are left out, each with why.
  skipped?: string[];
};

// One plugin a marketplace offers.
export type Listing = {
  name: string;
  marketplace: string;
  description: string;
  version?: string | null;
  category?: string | null;
  installable: boolean;
  why_not?: string | null;
  installed_version?: string | null;
  enabled?: boolean | null;
  project_only?: boolean | null;
  // Its skills, commands and agents, when its files are here to read.
  contents?: string[];
};

// What a plugin holds.
export type Summary = {
  name?: string;
  version?: string | null;
  description?: string;
  skills?: string[];
  commands?: string[];
  agents?: string[];
  tools?: string[];
  mcp_servers?: string[];
  hooks?: string[];
  instructions?: string[];
  notes?: { part?: string; detail: string }[];
};

export type InstalledRow = {
  id: string;
  name: string;
  marketplace: string;
  version?: string | null;
  enabled: boolean;
  project_only?: boolean;
  has_hooks: boolean;
  hooks_allowed: boolean;
  summary?: Summary | null;
  error?: string | null;
};

export type MarketData = {
  marketplaces: MarketRow[];
  installed: InstalledRow[];
  available: Listing[];
  error?: string;
};

export type Report = { id: string; changed?: boolean };

export const pmCall = <T>(action: string, args: Record<string, unknown> = {}) =>
  invoke<T>("plugin_market", { action, args });

export const idOf = (name: string, marketplace: string) => `${name}@${marketplace}`;
