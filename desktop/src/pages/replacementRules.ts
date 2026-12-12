import type { ReplacementKind, ReplacementMatchMode, ReplacementRule } from "../bridge/types";

export function newReplacementRuleId(): string {
  return typeof crypto !== "undefined" && "randomUUID" in crypto
    ? crypto.randomUUID()
    : `rule-${Date.now()}-${Math.random().toString(16).slice(2)}`;
}

export function makeReplacementRule(find = "", replace = "", kind?: ReplacementKind): ReplacementRule {
  return {
    id: newReplacementRuleId(),
    find,
    replace,
    enabled: true,
    match: "word",
    case_sensitive: false,
    preserve_case: false,
    usage_count: 0,
    ...(kind === "template" ? { kind: "template" } : {}),
  };
}

export function isTemplateRule(rule: Pick<ReplacementRule, "kind" | "replace">): boolean {
  return rule.kind === "template" || rule.replace.includes("\n");
}

export function supportsVariants(mode: ReplacementMatchMode): boolean {
  return mode === "word" || mode === "phrase";
}

export function splitReplacementVariants(find: string, mode: ReplacementMatchMode): string[] {
  if (!supportsVariants(mode)) return [find];
  return find.split("|").map((part) => part.trim());
}

/** Keep the editor's existing collision semantics for search text and mode. */
export function replacementRuleKey(rule: ReplacementRule): string {
  return `${rule.match}:${rule.find.trim().toLowerCase()}`;
}
