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

export function splitReplacementVariants(rule: Pick<ReplacementRule, "find" | "match" | "split_variants">): string[] {
  if (!rule.split_variants || !supportsVariants(rule.match)) return [rule.find.trim()];
  return rule.find.split("|").map((part) => part.trim());
}

/** An array key keeps a literal "a|b" distinct from two alternative searches. */
export function replacementRuleKey(rule: ReplacementRule, exactCase = false): string {
  const parts = splitReplacementVariants(rule);
  const variants = exactCase ? parts : parts.map((part) => part.toLowerCase());
  return JSON.stringify([rule.match, ...variants.sort()]);
}
