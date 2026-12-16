export type ChatCommand = {
  name: string;
  description: string;
  hint?: string;
  example: string;
  kind: "Native" | "Prompt";
  unavailable?: string;
};

const later = "Not available yet — this command's implementation has not shipped.";

export const chatCommands: readonly ChatCommand[] = [
  { name: "help", description: "Show command descriptions, availability and examples.", example: "/help", kind: "Native" },
  { name: "agent", description: "Open the agent picker or select an agent for this tab.", hint: "[name]", example: "/agent Network Architect", kind: "Native" },
  { name: "history", description: "Browse saved conversations (read-only; no resume or fork).", example: "/history", kind: "Native" },
  { name: "builder", description: "Open Settings at Custom Integrations. Navigation only; nothing generated or executed.", example: "/builder", kind: "Native" },
  { name: "terminal", description: "Explicitly attach the focused terminal to a Network Architect request; validation and approvals still apply.", hint: "<request>", example: "/terminal Check interface status", kind: "Native" },
  ...[
    ["clear", "Begin a fresh conversation, retaining history.", ""],
    ["stop", "Cancel this conversation's active run, not completed actions.", ""],
    ["compact", "Replace older working context with a summary and recent exchanges.", "[focus]"],
    ["summarize", "Add a readable summary without replacing working context.", "[focus]"],
    ["model", "Inspect or select this conversation's provider/model.", ""],
    ["context", "Inspect context actually supplied to the agent.", ""],
    ["commands", "Manage reusable prompt commands.", ""],
  ].map(([name, description, hint]): ChatCommand => ({ name, description, hint, example: `/${name}`, kind: "Native", unavailable: later })),
  ...[
    ["health-check", "Assess a target's health using evidence.", "<target>"],
    ["troubleshoot", "Structure diagnosis around symptoms and checks.", "<problem>"],
    ["change-review", "Review impact, verification and rollback.", "<change>"],
    ["handoff", "Summarize findings, actions and unresolved work.", "[focus]"],
    ["explain", "Explain supplied material or a technical concept.", "<subject>"],
  ].map(([name, description, hint]): ChatCommand => ({ name, description, hint, example: `/${name} ${hint}`, kind: "Prompt", unavailable: later })),
];

// A single token can be a command or an ambiguous root path. Multi-segment
// filesystem/API paths are ordinary text; ambiguous tokens get an explicit bypass.
export function parseChatCommand(input: string): { name: string; arguments: string } | null {
  const match = input.trim().match(/^\/([a-z][a-z0-9-]*)(?:\s+([\s\S]*))?$/i);
  return match ? { name: match[1].toLowerCase(), arguments: match[2] ?? "" } : null;
}

export function commandRestriction(command: ChatCommand, canvasMode: boolean, agentId: string): string | undefined {
  return command.unavailable
    ?? (command.name === "agent" && canvasMode ? "Canvas is locked to Network Architect." : undefined)
    ?? (command.name === "terminal" && agentId !== "network-architect" ? "Terminal attachment is available only to Network Architect." : undefined);
}
