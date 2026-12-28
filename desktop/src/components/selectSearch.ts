/**
 * Filtering dropdown items by what was typed.
 *
 * A separate module rather than living inside the component: a search rule is
 * the kind of thing that breaks silently (the wrong item matched, the right one
 * missed), and it has to be testable without React.
 */
export type SearchableOption = { label: string; meta?: string; searchTerms?: readonly string[] };

/**
 * Whether an item matches what was typed.
 *
 * We search both the label and the code: people know languages differently —
 * one types «нем», another «de». Case is folded with the locale-aware call,
 * otherwise the Turkish «i» does not match the way it looks.
 */
export function optionMatches(option: SearchableOption, query: string): boolean {
  const needle = query.trim().toLocaleLowerCase();
  if (!needle) return true;
  const details = option.searchTerms?.join(" ") ?? option.meta ?? "";
  const haystack = `${option.label} ${details}`.toLocaleLowerCase();
  return haystack.includes(needle);
}

export function matchingOptions<T extends SearchableOption>(options: T[], query: string): T[] {
  const needle = query.trim().toLowerCase();
  if (!needle) return options;
  const exact: T[] = [];
  const partial: T[] = [];
  for (const option of options) {
    if (option.searchTerms?.some(term => term.toLowerCase() === needle)) exact.push(option);
    else if (optionMatches(option, query)) partial.push(option);
  }
  return exact.concat(partial);
}
