// What the plugins view reads from the backend's `plugin_market` command, and the call itself.
import { invoke } from "@/lib/transport";

export type MarketRow = { name: string; source: string; description: string; plugins: number; installed: number; error?: string | null };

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
};

// What a plugin holds.
export type Summary = {
  name?: string;
  version?: string | null;
  description?: string;
  format_label?: string;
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
  format: string;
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
  default_marketplace?: string;
  default_error?: string | null;
  error?: string;
};

export type Report = { id: string; hooks_waiting?: boolean; changed?: boolean };

export const pmCall = <T,>(action: string, args: Record<string, unknown> = {}) => invoke<T>("plugin_market", { action, args });

export const idOf = (name: string, marketplace: string) => `${name}@${marketplace}`;
