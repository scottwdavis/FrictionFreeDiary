// Same rules as HashtagParser.kt in the app, so both sides agree on an entry's tags.
const HASHTAG = /(?<!\w)#([a-zA-Z0-9_\p{L}]+)/gu;
const HEADING = /^\s*#{1,4} /;

export function extractHashtags(text: string): string[] {
  const body = text
    .split(/\r\n|\r|\n/)
    .filter((line) => !HEADING.test(line))
    .join("\n");
  const tags = [...body.matchAll(HASHTAG)].map((m) => m[1]!.toLowerCase());
  return [...new Set(tags.filter((tag) => !/^\p{Nd}+$/u.test(tag)))];
}
