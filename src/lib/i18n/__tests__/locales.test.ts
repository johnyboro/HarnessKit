import { describe, expect, it } from "vitest";

const modules = import.meta.glob<Record<string, unknown>>(
  "../locales/*/*.json",
  { eager: true, import: "default" },
);

const files: Record<string, Record<string, Record<string, unknown>>> = {};
for (const [path, content] of Object.entries(modules)) {
  const match = path.match(/locales\/([^/]+)\/([^/]+)\.json$/);
  if (!match) continue;
  files[match[1]] ??= {};
  files[match[1]][match[2]] = content;
}

function flatten(value: unknown, prefix = ""): Map<string, string> {
  const out = new Map<string, string>();
  if (value && typeof value === "object") {
    for (const [key, child] of Object.entries(value)) {
      const path = prefix ? `${prefix}.${key}` : key;
      if (typeof child === "string") out.set(path, child);
      else for (const [k, v] of flatten(child, path)) out.set(k, v);
    }
  }
  return out;
}

const placeholders = (text: string) =>
  [...text.matchAll(/{{\s*([^}\s]+)\s*}}/g)].map((m) => m[1]).sort();

// Chinese has a single plural form, so `_one` has no counterpart there.
const hasCounterpart = (key: string) => !/_one$/.test(key);

describe("locale files", () => {
  const namespaces = Object.keys(files.en);
  for (const lang of ["zh", "zh-TW"]) {
    describe(lang, () => {
      it.each(namespaces)("%s has every key of English", (namespace) => {
        const english = flatten(files.en[namespace]);
        const other = flatten(files[lang]?.[namespace]);
        const missing = [...english.keys()].filter(
          (key) => hasCounterpart(key) && !other.has(key),
        );
        expect(missing).toEqual([]);
      });

      it.each(namespaces)("%s keeps the placeholders", (namespace) => {
        const english = flatten(files.en[namespace]);
        const other = flatten(files[lang]?.[namespace]);
        const differ = [...other]
          .filter(([key]) => english.has(key) && hasCounterpart(key))
          .filter(
            ([key, text]) =>
              placeholders(text).join() !==
              placeholders(english.get(key) ?? "").join(),
          )
          .map(([key]) => key);
        expect(differ).toEqual([]);
      });
    });
  }
});
